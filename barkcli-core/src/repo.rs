//! Scoped repository access used by the review and ship surfaces.
//!
//! Every path that reaches the filesystem goes through [`safe_join`]. That
//! function rejects absolute paths, `..`, and symlink escapes so an API caller
//! cannot read outside the project root. Git operations use argv arrays, never
//! a shell, so branch names and commit messages cannot become commands.

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};

use crate::storage::board_dir::find_project_root;

const TREE_SKIP: &[&str] = &[
    ".git",
    ".board",
    ".agents",
    "target",
    "node_modules",
    "dist",
    "desktop/target",
    ".next",
    ".turbo",
    "vendor",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoEntry {
    pub path: String,
    pub name: String,
    /// file | dir
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoFile {
    pub path: String,
    pub content: String,
    pub bytes: u64,
    pub truncated: bool,
    pub binary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitChange {
    pub status: String,
    pub path: String,
}

/// Working-tree diff (uncommitted changes vs HEAD, including untracked files).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitWorkingDiff {
    pub branch: String,
    pub head: String,
    pub clean: bool,
    pub diff: String,
    pub files: Vec<String>,
    pub additions: u32,
    pub deletions: u32,
    /// True when the patch exceeded [`MAX_WORKING_DIFF_BYTES`] and was cut.
    pub truncated: bool,
    pub changes: Vec<GitChange>,
}

const MAX_WORKING_DIFF_BYTES: usize = 2 * 1024 * 1024;
const MAX_UNTRACKED_FILES: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitStatus {
    pub branch: String,
    pub head: String,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub clean: bool,
    pub changes: Vec<GitChange>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitCommitResult {
    pub sha: String,
    pub message: String,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorktreeInfo {
    pub path: String,
    pub head: String,
    pub branch: Option<String>,
    pub bare: bool,
    pub detached: bool,
    pub locked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct PullRequestAuthor {
    pub login: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PullRequestInfo {
    pub number: u64,
    pub title: String,
    pub head_ref: String,
    pub base_ref: String,
    pub state: String,
    pub is_draft: bool,
    pub url: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    pub author: PullRequestAuthor,
    pub additions: u64,
    pub deletions: u64,
    pub changed_files: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_decision: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PullRequestFileChange {
    pub path: String,
    pub additions: u64,
    pub deletions: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PullRequestCommit {
    pub oid: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PullRequestComment {
    pub author: String,
    pub body: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PullRequestDetail {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub head_ref: String,
    pub base_ref: String,
    pub state: String,
    pub is_draft: bool,
    pub url: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    pub author: PullRequestAuthor,
    pub additions: u64,
    pub deletions: u64,
    pub changed_files: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mergeable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_decision: Option<String>,
    #[serde(default)]
    pub files: Vec<PullRequestFileChange>,
    #[serde(default)]
    pub commits: Vec<PullRequestCommit>,
    #[serde(default)]
    pub comments: Vec<PullRequestComment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
}

/// A command Bark can offer in the project command runner. These are
/// discovered from real project files, never invented.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RunCommand {
    pub id: String,
    pub label: String,
    pub command: String,
}

pub fn detect_commands(root: &Path) -> Vec<RunCommand> {
    let mut commands: Vec<RunCommand> = Vec::new();
    let mut push = |id: &str, label: &str, command: &str| {
        let command = command.trim();
        if command.is_empty() || commands.iter().any(|item| item.command == command) {
            return;
        }
        commands.push(RunCommand {
            id: id.to_string(),
            label: label.to_string(),
            command: command.to_string(),
        });
    };

    if root.join("Cargo.toml").exists() {
        push("cargo-test", "Run Rust tests", "cargo test");
        push("cargo-check", "Check Rust workspace", "cargo check --workspace");
    }
    if let Ok(package) = fs::read_to_string(root.join("package.json")) {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&package) {
            if let Some(scripts) = value.get("scripts").and_then(|scripts| scripts.as_object()) {
                let manager = if root.join("pnpm-lock.yaml").exists() {
                    "pnpm"
                } else if root.join("yarn.lock").exists() {
                    "yarn"
                } else {
                    "npm"
                };
                for key in ["test", "build", "lint", "typecheck", "check", "format"] {
                    if scripts.contains_key(key) {
                        let command = match manager {
                            "pnpm" => format!("pnpm {key}"),
                            "yarn" => format!("yarn {key}"),
                            _ => format!("npm run {key}"),
                        };
                        push(
                            &format!("{manager}-{key}"),
                            &format!("Run {}", key),
                            &command,
                        );
                    }
                }
            }
        }
    }
    if root.join("Makefile").exists() {
        push("make-test", "Run make test", "make test");
    }
    if root.join("go.mod").exists() {
        push("go-test", "Run Go tests", "go test ./...");
        push("go-build", "Build Go packages", "go build ./...");
    }
    if root.join("pyproject.toml").exists() {
        push("pytest", "Run Python tests", "pytest");
        push("ruff", "Lint Python", "ruff check .");
    }
    if root.join(".git").exists() {
        push("git-status", "Show working tree", "git status --short");
    }
    commands
}

/// Normalize a relative path without touching the filesystem.
pub fn normalize_relative(relative: &str) -> Result<String> {
    let relative = relative.trim().replace('\\', "/");
    if relative.is_empty() || relative == "." {
        return Ok(".".to_string());
    }
    let path = Path::new(&relative);
    if path.is_absolute() {
        return Err(anyhow!("path must be relative to the project root"));
    }
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(value) => {
                let value = value.to_string_lossy();
                if value.is_empty() {
                    continue;
                }
                parts.push(value.to_string());
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(anyhow!("path escapes the project root"));
            }
        }
    }
    if parts.is_empty() {
        Ok(".".to_string())
    } else {
        Ok(parts.join("/"))
    }
}

fn has_parent_dir_component(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::ParentDir))
}

fn canonicalize_with_nearest_ancestor(path: &Path) -> Result<PathBuf> {
    if path.exists() {
        return fs::canonicalize(path)
            .map_err(|_| anyhow!("path is outside the allowed workspace"));
    }
    let mut existing = path;
    let mut tail = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            return Err(anyhow!("path is outside the allowed workspace"));
        };
        tail.push(name.to_os_string());
        let Some(parent) = existing.parent() else {
            return Err(anyhow!("path is outside the allowed workspace"));
        };
        existing = parent;
    }
    let mut resolved = fs::canonicalize(existing)
        .map_err(|_| anyhow!("path is outside the allowed workspace"))?;
    for part in tail.into_iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

/// Resolve a relative path inside `root`. Existing paths are canonicalized so
/// symlinks cannot escape; new paths are checked through their nearest existing
/// ancestor.
pub fn safe_join(root: &Path, relative: &str, must_exist: bool) -> Result<PathBuf> {
    let normalized = normalize_relative(relative)?;
    let root = fs::canonicalize(root).context("project root is not accessible")?;
    let candidate = if normalized == "." {
        root.clone()
    } else {
        root.join(&normalized)
    };
    let resolved = if candidate.exists() || must_exist {
        fs::canonicalize(&candidate)
            .with_context(|| format!("path '{}' does not exist", normalized))?
    } else {
        canonicalize_with_nearest_ancestor(&candidate)?
    };
    if !resolved.starts_with(&root) {
        return Err(anyhow!("path is outside the allowed workspace"));
    }
    Ok(resolved)
}

/// Resolve either a relative or absolute path strictly within `root`.
///
/// Relative paths are resolved via [`safe_join`]. Absolute paths are rejected
/// if they contain `..` segments or if their canonical path (or nearest
/// existing ancestor) does not start with the canonical `root`.
pub fn confine_path_in_root(root: &Path, candidate: &str, must_exist: bool) -> Result<PathBuf> {
    let trimmed = candidate.trim();
    let canon_root = fs::canonicalize(root).context("project root is not accessible")?;
    if trimmed.is_empty() || trimmed == "." {
        return Ok(canon_root);
    }
    let path = Path::new(trimmed);
    if !path.is_absolute() {
        return safe_join(&canon_root, trimmed, must_exist);
    }
    if has_parent_dir_component(path) {
        return Err(anyhow!("path is outside the allowed workspace"));
    }
    let resolved = canonicalize_with_nearest_ancestor(path)?;
    if !resolved.starts_with(&canon_root) {
        return Err(anyhow!("path is outside the allowed workspace"));
    }
    if must_exist && !resolved.exists() {
        return Err(anyhow!("path does not exist"));
    }
    Ok(resolved)
}

/// Validate a candidate directory against the canonical `root` and active git
/// worktrees owned by `root`.
///
/// Relative paths are resolved via [`safe_join`] under `root`. Absolute paths
/// must not contain `..` segments and must canonicalize inside `root` or inside
/// one of the active worktrees returned by [`git_worktrees`].
pub fn validate_workspace_dir(root: &Path, candidate: &str) -> Result<PathBuf> {
    let trimmed = candidate.trim();
    let canon_root = fs::canonicalize(root).context("project root is not accessible")?;
    if trimmed.is_empty() || trimmed == "." {
        return Ok(canon_root);
    }
    let path = Path::new(trimmed);
    if has_parent_dir_component(path) {
        return Err(anyhow!("path is outside the allowed workspace"));
    }
    let resolved = if !path.is_absolute() {
        safe_join(&canon_root, trimmed, true)?
    } else {
        let resolved = canonicalize_with_nearest_ancestor(path)?;
        let allowed_worktrees: Vec<PathBuf> = git_worktrees(&canon_root)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|wt| fs::canonicalize(Path::new(&wt.path)).ok())
            .collect();
        let in_root = resolved.starts_with(&canon_root);
        let in_worktree = allowed_worktrees.iter().any(|wt| resolved.starts_with(wt));
        if !in_root && !in_worktree {
            return Err(anyhow!("path is outside the allowed workspace"));
        }
        if !resolved.exists() {
            return Err(anyhow!("path does not exist"));
        }
        resolved
    };
    if !resolved.is_dir() {
        return Err(anyhow!("path is not a directory"));
    }
    Ok(resolved)
}

/// Validate that `candidate` is an existing directory whose canonical path
/// exactly matches one of `allowed_roots`.
pub fn validate_registered_root(candidate: &str, allowed_roots: &[PathBuf]) -> Result<PathBuf> {
    let trimmed = candidate.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("project_root is outside the allowed workspace"));
    }
    let path = Path::new(trimmed);
    if has_parent_dir_component(path) {
        return Err(anyhow!("project_root is outside the allowed workspace"));
    }
    let resolved = fs::canonicalize(path)
        .map_err(|_| anyhow!("project_root is outside the allowed workspace"))?;
    if !resolved.is_dir() {
        return Err(anyhow!("project_root is outside the allowed workspace"));
    }
    let allowed = allowed_roots
        .iter()
        .filter_map(|r| fs::canonicalize(r).ok())
        .any(|canon| canon == resolved);
    if !allowed {
        return Err(anyhow!("project_root is outside the allowed workspace"));
    }
    Ok(resolved)
}

pub fn list_tree(root: &Path, relative: &str, max_depth: usize) -> Result<Vec<RepoEntry>> {
    let root = fs::canonicalize(root)?;
    let base = safe_join(&root, relative, true)?;
    if !base.is_dir() {
        return Err(anyhow!("'{}' is not a directory", relative));
    }
    let base_relative = normalize_relative(relative)?;
    let max_depth = max_depth.clamp(1, 12);
    let mut out = Vec::new();
    let mut stack = vec![(base, base_relative, 0usize)];
    while let Some((dir, rel, depth)) = stack.pop() {
        if depth >= max_depth {
            continue;
        }
        let mut entries = fs::read_dir(&dir)?
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                !TREE_SKIP.iter().any(|skip| {
                    name == *skip || rel == *skip || rel.starts_with(&format!("{skip}/"))
                })
            })
            .collect::<Vec<_>>();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = if rel == "." {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                continue;
            }
            let metadata = entry.metadata().ok();
            if file_type.is_dir() {
                out.push(RepoEntry {
                    path: path.clone(),
                    name,
                    kind: "dir".into(),
                    size: None,
                });
                stack.push((entry.path(), path, depth + 1));
            } else if file_type.is_file() {
                out.push(RepoEntry {
                    path,
                    name,
                    kind: "file".into(),
                    size: metadata.map(|meta| meta.len()),
                });
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

pub fn read_file(root: &Path, relative: &str, max_bytes: usize) -> Result<RepoFile> {
    let path = safe_join(root, relative, true)?;
    let metadata = fs::metadata(&path)?;
    if !metadata.is_file() {
        return Err(anyhow!("'{}' is not a file", relative));
    }
    let bytes = fs::read(&path)?;
    let binary = bytes.iter().take(8192).any(|byte| *byte == 0);
    let truncated = bytes.len() > max_bytes;
    let slice = &bytes[..bytes.len().min(max_bytes)];
    Ok(RepoFile {
        path: normalize_relative(relative)?,
        content: String::from_utf8_lossy(slice).to_string(),
        bytes: metadata.len(),
        truncated,
        binary,
    })
}

pub fn git_status(root: &Path) -> Result<GitStatus> {
    let output = run_git_raw(root, &["status", "--porcelain=v2", "--branch"])?;
    Ok(parse_porcelain_v2_status(&output))
}

fn parse_porcelain_v2_status(output: &str) -> GitStatus {
    let mut branch = "HEAD".to_string();
    let mut head = String::new();
    let mut upstream = None;
    let mut ahead = 0u32;
    let mut behind = 0u32;
    let mut changes = Vec::new();

    for line in output.lines() {
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("# branch.oid ") {
            let oid = rest.trim();
            if oid != "(initial)" && !oid.is_empty() {
                head = oid.chars().take(7).collect();
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("# branch.head ") {
            let name = rest.trim();
            if name == "(detached)" || name.is_empty() {
                branch = "HEAD".to_string();
            } else {
                branch = name.to_string();
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("# branch.upstream ") {
            let up = rest.trim();
            if !up.is_empty() {
                upstream = Some(up.to_string());
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("# branch.ab ") {
            let mut parts = rest.split_whitespace();
            if let (Some(a), Some(b)) = (parts.next(), parts.next()) {
                ahead = a.strip_prefix('+').and_then(|s| s.parse().ok()).unwrap_or(0);
                behind = b.strip_prefix('-').and_then(|s| s.parse().ok()).unwrap_or(0);
            }
            continue;
        }
        if line.starts_with("# ") || line.starts_with("! ") {
            continue;
        }

        if let Some(rest) = line.strip_prefix("? ") {
            let path = unquote_git_path(rest.trim());
            if !path.is_empty() && !is_generated_path(&path) {
                changes.push(GitChange {
                    status: "??".to_string(),
                    path,
                });
            }
        } else if line.starts_with("1 ") {
            if let (Some(xy), Some(raw_path)) =
                (nth_space_field(line, 1), after_n_spaces(line, 8))
            {
                let path = unquote_git_path(raw_path);
                if !path.is_empty() && !is_generated_path(&path) {
                    changes.push(GitChange {
                        status: normalize_v2_xy(xy),
                        path,
                    });
                }
            }
        } else if line.starts_with("2 ") {
            if let (Some(xy), Some(raw_paths)) =
                (nth_space_field(line, 1), after_n_spaces(line, 9))
            {
                let (new_path, orig_path) = match raw_paths.split_once('\t') {
                    Some((new_p, orig_p)) => {
                        (unquote_git_path(new_p), Some(unquote_git_path(orig_p)))
                    }
                    None => (unquote_git_path(raw_paths), None),
                };
                let generated = is_generated_path(&new_path)
                    || orig_path.as_deref().is_some_and(is_generated_path);
                if !new_path.is_empty() && !generated {
                    let path = match orig_path {
                        Some(orig) if !orig.is_empty() => format!("{orig} -> {new_path}"),
                        _ => new_path,
                    };
                    changes.push(GitChange {
                        status: normalize_v2_xy(xy),
                        path,
                    });
                }
            }
        } else if line.starts_with("u ") {
            if let (Some(xy), Some(raw_path)) =
                (nth_space_field(line, 1), after_n_spaces(line, 10))
            {
                let path = unquote_git_path(raw_path);
                if !path.is_empty() && !is_generated_path(&path) {
                    changes.push(GitChange {
                        status: normalize_v2_xy(xy),
                        path,
                    });
                }
            }
        }
    }

    GitStatus {
        branch,
        head,
        upstream,
        ahead,
        behind,
        clean: changes.is_empty(),
        changes,
    }
}

fn nth_space_field(line: &str, index: usize) -> Option<&str> {
    line.split(' ').nth(index)
}

fn after_n_spaces(line: &str, n: usize) -> Option<&str> {
    let mut count = 0usize;
    for (idx, byte) in line.bytes().enumerate() {
        if byte == b' ' {
            count += 1;
            if count == n {
                return line.get(idx + 1..);
            }
        }
    }
    None
}

fn normalize_v2_xy(xy: &str) -> String {
    let normalized = xy.replace('.', " ");
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        "??".to_string()
    } else {
        trimmed.to_string()
    }
}

fn unquote_git_path(raw: &str) -> String {
    if !(raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2) {
        return raw.to_string();
    }
    let inner = &raw[1..raw.len() - 1];
    let bytes = inner.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 1;
            match bytes[i] {
                b'a' => {
                    out.push(0x07);
                    i += 1;
                }
                b'b' => {
                    out.push(0x08);
                    i += 1;
                }
                b'f' => {
                    out.push(0x0c);
                    i += 1;
                }
                b'n' => {
                    out.push(b'\n');
                    i += 1;
                }
                b'r' => {
                    out.push(b'\r');
                    i += 1;
                }
                b't' => {
                    out.push(b'\t');
                    i += 1;
                }
                b'v' => {
                    out.push(0x0b);
                    i += 1;
                }
                b'\\' => {
                    out.push(b'\\');
                    i += 1;
                }
                b'"' => {
                    out.push(b'"');
                    i += 1;
                }
                b'0'..=b'7' => {
                    let mut val = (bytes[i] - b'0') as u32;
                    i += 1;
                    for _ in 0..2 {
                        if i < bytes.len() && (b'0'..=b'7').contains(&bytes[i]) {
                            val = (val << 3) | ((bytes[i] - b'0') as u32);
                            i += 1;
                        } else {
                            break;
                        }
                    }
                    out.push((val & 0xff) as u8);
                }
                other => {
                    out.push(other);
                    i += 1;
                }
            }
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Files barkcli maintains and rewrites for its own context. They should stay
/// out of the ship status so a background digest never looks like user work or
/// blocks a merge. A full `git add -A` commit still includes them.
fn is_generated_path(path: &str) -> bool {
    let path = path.trim();
    path == "project_context.md" || path.ends_with(".board.lock")
}

/// Format an untracked file as a unified new-file diff in process, avoiding
/// per-file `git diff --no-index` subprocesses. Binary detection matches
/// [`read_file`].
fn append_untracked_file_diff(root: &Path, path: &str, diff: &mut String) {
    use std::io::Read;

    let Ok(full_path) = safe_join(root, path, true) else {
        return;
    };
    let Ok(metadata) = fs::metadata(&full_path) else {
        return;
    };
    if !metadata.is_file() {
        return;
    }

    // Cap the read so a single oversized untracked file cannot exhaust memory
    // before truncation at MAX_WORKING_DIFF_BYTES.
    let remaining_budget = MAX_WORKING_DIFF_BYTES.saturating_sub(diff.len());
    let read_cap = (remaining_budget + 4096).max(8192) as u64;
    let Ok(file) = fs::File::open(&full_path) else {
        return;
    };
    let mut bytes = Vec::new();
    if file.take(read_cap).read_to_end(&mut bytes).is_err() {
        return;
    }

    if !diff.is_empty() && !diff.ends_with('\n') {
        diff.push('\n');
    }

    let binary = bytes.iter().take(8192).any(|byte| *byte == 0);
    if binary {
        diff.push_str(&format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\nBinary files /dev/null and b/{path} differ\n"
        ));
        return;
    }

    if bytes.is_empty() {
        return;
    }

    let text = String::from_utf8_lossy(&bytes);
    let has_trailing_newline = text.ends_with('\n');
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return;
    }

    let hunk_header = if lines.len() == 1 {
        "@@ -0,0 +1 @@\n".to_string()
    } else {
        format!("@@ -0,0 +1,{} @@\n", lines.len())
    };
    diff.push_str(&format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n{hunk_header}"
    ));
    for line in lines {
        diff.push('+');
        diff.push_str(line);
        diff.push('\n');
        if diff.len() > MAX_WORKING_DIFF_BYTES {
            return;
        }
    }
    if !has_trailing_newline {
        diff.push_str("\\ No newline at end of file\n");
    }
}

/// Unified diff of the working tree against HEAD. Untracked (not ignored)
/// files are rendered as new-file diffs so nothing a user typed is invisible
/// in the Review surface.
pub fn git_working_diff(root: &Path) -> Result<GitWorkingDiff> {
    let status = git_status(root)?;

    // `diff HEAD` covers staged + unstaged edits. It fails on a repo with no
    // commits yet, which is fine: untracked files still get rendered below.
    let mut diff = run_git_raw(root, &["diff", "--no-color", "HEAD"]).unwrap_or_default();

    let untracked = run_git_raw(root, &["ls-files", "--others", "--exclude-standard", "-z"])
        .unwrap_or_default();
    let mut included = 0usize;
    for path in untracked
        .split('\0')
        .filter(|path| !path.is_empty() && !is_generated_path(path))
    {
        if diff.len() > MAX_WORKING_DIFF_BYTES || included >= MAX_UNTRACKED_FILES {
            break;
        }
        included += 1;
        append_untracked_file_diff(root, path, &mut diff);
    }

    let mut files: Vec<String> = Vec::new();
    let mut additions = 0u32;
    let mut deletions = 0u32;
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(path) = rest.rsplit_once(" b/").map(|(_, path)| path.trim()) {
                if !is_generated_path(path) && !files.iter().any(|known| known == path) {
                    files.push(path.to_string());
                }
            }
            continue;
        }
        if line.starts_with("+++") || line.starts_with("---") {
            continue;
        }
        if line.starts_with('+') {
            additions += 1;
        } else if line.starts_with('-') {
            deletions += 1;
        }
    }

    let truncated = diff.len() > MAX_WORKING_DIFF_BYTES;
    if truncated {
        let mut end = MAX_WORKING_DIFF_BYTES;
        while end > 0 && !diff.is_char_boundary(end) {
            end -= 1;
        }
        let cut = diff[..end].rfind('\n').map(|index| index + 1).unwrap_or(0);
        diff.truncate(cut);
    }

    Ok(GitWorkingDiff {
        branch: status.branch,
        head: status.head,
        clean: status.clean,
        diff,
        files,
        additions,
        deletions,
        truncated,
        changes: status.changes,
    })
}

pub fn git_commit(root: &Path, message: &str, paths: &[String]) -> Result<GitCommitResult> {
    let message = message.trim();
    if message.is_empty() {
        return Err(anyhow!("commit message is required"));
    }
    if paths.is_empty() {
        run_git(root, &["add", "-A"])?;
    } else {
        for path in paths {
            let normalized = normalize_relative(path)?;
            run_git(root, &["add", "-A", "--", &normalized])?;
        }
    }
    run_git(root, &["commit", "-m", message])?;
    let sha = run_git(root, &["rev-parse", "--short", "HEAD"])?;
    let files = run_git(root, &["show", "--pretty=", "--name-only", "HEAD"])?
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.to_string())
        .collect();
    Ok(GitCommitResult {
        sha,
        message: message.to_string(),
        files,
    })
}

pub fn git_push(root: &Path, remote: &str, branch: &str, dry_run: bool) -> Result<String> {
    let remote = remote.trim();
    let branch = branch.trim();
    crate::util::git::validate_git_ref(remote)
        .map_err(|_| anyhow!("remote and branch must be valid git refs and cannot start with '-'"))?;
    crate::util::git::validate_git_ref(branch)
        .map_err(|_| anyhow!("remote and branch must be valid git refs and cannot start with '-'"))?;
    let mut args = vec!["push"];
    if dry_run {
        args.push("--dry-run");
    }
    args.push(remote);
    args.push(branch);
    run_git(root, &args)
}

pub fn git_merge(root: &Path, branch: &str, message: Option<&str>) -> Result<String> {
    let branch = branch.trim();
    crate::util::git::validate_git_ref(branch)
        .map_err(|_| anyhow!("a valid branch is required"))?;
    let mut args = vec!["merge", "--no-ff", "--no-edit"];
    if let Some(message) = message.filter(|message| !message.trim().is_empty()) {
        args.push("-m");
        args.push(message);
    }
    args.push(branch);
    run_git(root, &args)
}

pub fn git_pr_args(
    title: &str,
    body: &str,
    base: Option<&str>,
    draft: bool,
    dry_run: bool,
) -> Vec<String> {
    let mut args = vec!["pr".into(), "create".into(), "--title".into(), title.into()];
    args.push("--body".into());
    args.push(body.into());
    if let Some(base) = base.filter(|base| !base.trim().is_empty()) {
        args.push("--base".into());
        args.push(base.into());
    }
    if draft {
        args.push("--draft".into());
    }
    if dry_run {
        args.push("--dry-run".into());
    }
    args
}

pub fn git_pr(
    root: &Path,
    title: &str,
    body: &str,
    base: Option<&str>,
    draft: bool,
    dry_run: bool,
) -> Result<String> {
    if title.trim().is_empty() {
        return Err(anyhow!("pull request title is required"));
    }
    if dry_run {
        return Ok(format!(
            "gh {}",
            git_pr_args(title, body, base, draft, true).join(" ")
        ));
    }
    let output = Command::new("gh")
        .args(git_pr_args(title, body, base, draft, false))
        .current_dir(root)
        .output()
        .map_err(|error| anyhow!("gh is not available: {error}"))?;
    if !output.status.success() {
        return Err(anyhow!(
            "gh pr create failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub fn git_list_prs(
    root: &Path,
    state: Option<&str>,
    limit: Option<usize>,
) -> Result<Vec<PullRequestInfo>> {
    let state_filter = match state.unwrap_or("open").to_lowercase().as_str() {
        "all" => "all",
        "closed" => "closed",
        "merged" => "merged",
        _ => "open",
    };
    let limit_str = limit.unwrap_or(30).clamp(1, 100).to_string();

    let output = Command::new("gh")
        .args([
            "pr",
            "list",
            "--state",
            state_filter,
            "--limit",
            &limit_str,
            "--json",
            "number,title,headRefName,baseRefName,state,url,updatedAt,createdAt,author,reviewDecision,isDraft,additions,deletions,changedFiles",
        ])
        .current_dir(root)
        .output();

    let output = match output {
        Ok(out) => out,
        Err(_) => return Ok(Vec::new()),
    };

    if !output.status.success() {
        return Ok(Vec::new());
    }

    #[derive(Debug, Deserialize)]
    struct RawAuthor {
        login: Option<String>,
        name: Option<String>,
    }

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct RawPr {
        number: u64,
        title: String,
        head_ref_name: Option<String>,
        base_ref_name: Option<String>,
        state: Option<String>,
        is_draft: Option<bool>,
        url: Option<String>,
        updated_at: Option<String>,
        created_at: Option<String>,
        author: Option<RawAuthor>,
        additions: Option<u64>,
        deletions: Option<u64>,
        changed_files: Option<u64>,
        review_decision: Option<String>,
    }

    let parsed: Vec<RawPr> = match serde_json::from_slice(&output.stdout) {
        Ok(items) => items,
        Err(_) => return Ok(Vec::new()),
    };

    let prs = parsed
        .into_iter()
        .map(|pr| PullRequestInfo {
            number: pr.number,
            title: pr.title,
            head_ref: pr.head_ref_name.unwrap_or_default(),
            base_ref: pr.base_ref_name.unwrap_or_else(|| "main".to_string()),
            state: pr.state.unwrap_or_else(|| "OPEN".to_string()),
            is_draft: pr.is_draft.unwrap_or(false),
            url: pr.url.unwrap_or_default(),
            updated_at: pr.updated_at.unwrap_or_default(),
            created_at: pr.created_at,
            author: PullRequestAuthor {
                login: pr
                    .author
                    .as_ref()
                    .and_then(|a| a.login.clone())
                    .unwrap_or_else(|| "unknown".to_string()),
                name: pr.author.and_then(|a| a.name),
            },
            additions: pr.additions.unwrap_or(0),
            deletions: pr.deletions.unwrap_or(0),
            changed_files: pr.changed_files.unwrap_or(0),
            review_decision: pr.review_decision.filter(|s| !s.is_empty()),
        })
        .collect();

    Ok(prs)
}

pub fn git_pr_detail(root: &Path, number: u64) -> Result<PullRequestDetail> {
    let num_str = number.to_string();
    let (view_res, diff_res) = std::thread::scope(|s| {
        let view_handle = s.spawn(|| {
            Command::new("gh")
                .args([
                    "pr",
                    "view",
                    &num_str,
                    "--json",
                    "number,title,body,state,isDraft,url,headRefName,baseRefName,author,createdAt,updatedAt,comments,files,commits,additions,deletions,mergeable,reviewDecision",
                ])
                .current_dir(root)
                .output()
        });
        let diff_handle = s.spawn(|| {
            Command::new("gh")
                .args(["pr", "diff", &num_str])
                .current_dir(root)
                .output()
        });
        let view = view_handle.join().unwrap_or_else(|_| {
            Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                "gh pr view thread panicked",
            ))
        });
        let diff = diff_handle.join().unwrap_or_else(|_| {
            Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                "gh pr diff thread panicked",
            ))
        });
        (view, diff)
    });

    let view_output = view_res.map_err(|e| anyhow!("gh is not available: {e}"))?;

    if !view_output.status.success() {
        return Err(anyhow!(
            "failed to view pull request #{}: {}",
            number,
            String::from_utf8_lossy(&view_output.stderr).trim()
        ));
    }

    #[derive(Debug, Deserialize)]
    struct RawAuthor {
        login: Option<String>,
        name: Option<String>,
    }

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct RawFile {
        path: String,
        additions: Option<u64>,
        deletions: Option<u64>,
        change_type: Option<String>,
    }

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct RawCommitAuthor {
        login: Option<String>,
        name: Option<String>,
    }

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct RawCommit {
        oid: String,
        message_headline: Option<String>,
        committed_date: Option<String>,
        authors: Option<Vec<RawCommitAuthor>>,
    }

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct RawComment {
        author: Option<RawAuthor>,
        body: Option<String>,
        created_at: Option<String>,
    }

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct RawDetail {
        number: u64,
        title: String,
        body: Option<String>,
        state: Option<String>,
        is_draft: Option<bool>,
        url: Option<String>,
        head_ref_name: Option<String>,
        base_ref_name: Option<String>,
        author: Option<RawAuthor>,
        created_at: Option<String>,
        updated_at: Option<String>,
        mergeable: Option<String>,
        review_decision: Option<String>,
        additions: Option<u64>,
        deletions: Option<u64>,
        files: Option<Vec<RawFile>>,
        commits: Option<Vec<RawCommit>>,
        comments: Option<Vec<RawComment>>,
    }

    let parsed: RawDetail = serde_json::from_slice(&view_output.stdout)
        .map_err(|e| anyhow!("failed to parse pull request detail JSON: {e}"))?;

    let diff = diff_res
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string());

    let files = parsed
        .files
        .unwrap_or_default()
        .into_iter()
        .map(|f| PullRequestFileChange {
            path: f.path,
            additions: f.additions.unwrap_or(0),
            deletions: f.deletions.unwrap_or(0),
            change_type: f.change_type,
        })
        .collect::<Vec<_>>();

    let changed_files = files.len() as u64;

    let commits = parsed
        .commits
        .unwrap_or_default()
        .into_iter()
        .map(|c| {
            let author_name = c
                .authors
                .and_then(|mut a| a.pop())
                .and_then(|a| a.name.or(a.login));
            PullRequestCommit {
                oid: c.oid,
                message: c.message_headline.unwrap_or_default(),
                author: author_name,
                date: c.committed_date,
            }
        })
        .collect();

    let comments = parsed
        .comments
        .unwrap_or_default()
        .into_iter()
        .map(|c| PullRequestComment {
            author: c
                .author
                .and_then(|a| a.login)
                .unwrap_or_else(|| "unknown".to_string()),
            body: c.body.unwrap_or_default(),
            created_at: c.created_at.unwrap_or_default(),
        })
        .collect();

    Ok(PullRequestDetail {
        number: parsed.number,
        title: parsed.title,
        body: parsed.body.unwrap_or_default(),
        head_ref: parsed.head_ref_name.unwrap_or_default(),
        base_ref: parsed.base_ref_name.unwrap_or_else(|| "main".to_string()),
        state: parsed.state.unwrap_or_else(|| "OPEN".to_string()),
        is_draft: parsed.is_draft.unwrap_or(false),
        url: parsed.url.unwrap_or_default(),
        updated_at: parsed.updated_at.unwrap_or_default(),
        created_at: parsed.created_at,
        author: PullRequestAuthor {
            login: parsed
                .author
                .as_ref()
                .and_then(|a| a.login.clone())
                .unwrap_or_else(|| "unknown".to_string()),
            name: parsed.author.and_then(|a| a.name),
        },
        additions: parsed.additions.unwrap_or(0),
        deletions: parsed.deletions.unwrap_or(0),
        changed_files,
        mergeable: parsed.mergeable.filter(|s| !s.is_empty()),
        review_decision: parsed.review_decision.filter(|s| !s.is_empty()),
        files,
        commits,
        comments,
        diff,
    })
}

pub fn git_worktrees(root: &Path) -> Result<Vec<WorktreeInfo>> {
    let output = run_git_raw(root, &["worktree", "list", "--porcelain"])?;
    let mut worktrees = Vec::new();
    let mut current = WorktreeInfo {
        path: String::new(),
        head: String::new(),
        branch: None,
        bare: false,
        detached: false,
        locked: false,
    };
    let mut flush = |worktree: &mut WorktreeInfo| {
        if !worktree.path.is_empty() {
            worktrees.push(worktree.clone());
        }
        *worktree = WorktreeInfo {
            path: String::new(),
            head: String::new(),
            branch: None,
            bare: false,
            detached: false,
            locked: false,
        };
    };
    for line in output.lines() {
        if line.trim().is_empty() {
            flush(&mut current);
            continue;
        }
        if let Some(value) = line.strip_prefix("worktree ") {
            current.path = value.to_string();
        } else if let Some(value) = line.strip_prefix("HEAD ") {
            current.head = value.to_string();
        } else if let Some(value) = line.strip_prefix("branch ") {
            current.branch = Some(
                value
                    .strip_prefix("refs/heads/")
                    .unwrap_or(value)
                    .to_string(),
            );
        } else if line == "bare" {
            current.bare = true;
        } else if line == "detached" {
            current.detached = true;
        } else if line.starts_with("locked") {
            current.locked = true;
        }
    }
    flush(&mut current);
    Ok(worktrees)
}

pub fn project_root() -> Result<PathBuf> {
    find_project_root()
}

fn run_git(root: &Path, args: &[&str]) -> Result<String> {
    Ok(run_git_raw(root, args)?.trim().to_string())
}

fn run_git_raw(root: &Path, args: &[&str]) -> Result<String> {
    let output = crate::util::git::git_command()
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| anyhow!("git is not available: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!(
            "git {} failed: {}",
            args.first().copied().unwrap_or(""),
            stderr.trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "bark_repo_{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        fs::write(root.join("README.md"), "hello\n").unwrap();
        root
    }

    #[test]
    fn path_escape_is_rejected() {
        let root = temp_root();
        assert!(normalize_relative("../secret").is_err());
        assert!(normalize_relative("/etc/passwd").is_err());
        assert!(safe_join(&root, "../secret", false).is_err());
        assert!(normalize_relative("./src/../src/main.rs").is_err());
        assert_eq!(normalize_relative("./src/main.rs").unwrap(), "src/main.rs");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn symlink_escape_is_rejected() {
        let root = temp_root();
        let outside = std::env::temp_dir().join(format!(
            "bark_outside_{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::write(&outside, "secret").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join("leak")).unwrap();
        assert!(safe_join(&root, "leak", true).is_err());
        let _ = fs::remove_file(outside);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn tree_and_file_read_are_scoped() {
        let root = temp_root();
        let entries = list_tree(&root, ".", 3).unwrap();
        assert!(entries.iter().any(|entry| entry.path == "src/main.rs"));
        let file = read_file(&root, "src/main.rs", 1024).unwrap();
        assert!(file.content.contains("fn main"));
        assert!(!file.truncated);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn pr_arguments_are_argv_safe() {
        let args = git_pr_args("title; rm -rf /", "body $(whoami)", Some("main"), true, true);
        assert!(args.contains(&"title; rm -rf /".to_string()));
        assert!(args.contains(&"body $(whoami)".to_string()));
        assert!(args.contains(&"--draft".to_string()));
    }

    #[test]
    fn git_status_and_commit_include_untracked_files_without_shell_injection() {
        let root = temp_root();
        let git = |args: &[&str]| {
            let output = crate::util::git::git_command()
                .args(args)
                .current_dir(&root)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git {:?}: {}",
                args,
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        };
        git(&["init"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        git(&["add", "-A"]);
        git(&["commit", "-m", "base"]);

        fs::write(root.join("brand-new.txt"), "new\n").unwrap();
        fs::write(root.join("project_context.md"), "generated\n").unwrap();
        let status = git_status(&root).unwrap();
        assert!(status.changes.iter().any(|change| change.path.contains("brand-new.txt")));
        assert!(!status.changes.iter().any(|change| change.path.contains("project_context.md")));
        let message = "fix: $(touch SHOULD_NOT_EXIST); `whoami`";
        let commit = git_commit(&root, message, &[]).unwrap();
        assert_eq!(commit.sha.len(), 7);
        assert_eq!(git(&["log", "-1", "--pretty=%s"]), message);
        assert!(!root.join("SHOULD_NOT_EXIST").exists());
        assert!(git_status(&root).unwrap().clean);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn working_diff_includes_edits_and_untracked_files() {
        let root = temp_root();
        let git = |args: &[&str]| {
            let output = crate::util::git::git_command()
                .args(args)
                .current_dir(&root)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git {:?}: {}",
                args,
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        };
        git(&["init"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        git(&["add", "-A"]);
        git(&["commit", "-m", "base"]);

        fs::write(root.join("README.md"), "hello\nworld\n").unwrap();
        fs::write(root.join("fresh.txt"), "one\ntwo\n").unwrap();
        fs::write(root.join("project_context.md"), "generated\n").unwrap();

        let diff = git_working_diff(&root).unwrap();
        assert!(diff.diff.contains("+world"));
        assert!(diff.diff.contains("+one"));
        assert!(diff.files.contains(&"README.md".to_string()));
        assert!(diff.files.contains(&"fresh.txt".to_string()));
        assert!(!diff.files.contains(&"project_context.md".to_string()));
        assert!(diff.additions >= 3);
        assert!(!diff.clean);
        assert!(!diff.truncated);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn command_detection_uses_real_project_files() {
        let root = temp_root();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"scripts":{"test":"vitest","build":"vite build","dev":"vite"}}"#,
        )
        .unwrap();
        let commands = detect_commands(&root);
        assert!(commands.iter().any(|item| item.command == "cargo test"));
        assert!(commands.iter().any(|item| item.command == "npm run build"));
        assert!(!commands.iter().any(|item| item.command.contains("dev")));
        assert!(commands.iter().any(|item| item.command == "git status --short"));
        let _ = fs::remove_dir_all(root);
    }

    /// B6.1 / N12: repo path access must not escape the project root.
    #[test]
    fn repo_paths_reject_traversal() {
        let root = temp_root();
        fs::write(root.join("ok.txt"), "ok\n").unwrap();
        assert!(normalize_relative("../etc/passwd").is_err());
        assert!(normalize_relative("/etc/passwd").is_err());
        assert!(normalize_relative("sub/../../etc/passwd").is_err());
        assert!(safe_join(&root, "../etc/passwd", false).is_err());
        assert!(read_file(&root, "../etc/passwd", 1024).is_err());
        let ok = read_file(&root, "ok.txt", 1024).unwrap();
        assert!(ok.content.contains("ok"));
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn repo_paths_reject_symlink_escape() {
        use std::os::unix::fs::symlink;
        let root = temp_root();
        let outside = std::env::temp_dir().join(format!("bark-outside-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.txt"), "secret\n").unwrap();
        symlink(&outside, root.join("escape")).unwrap();
        let err = read_file(&root, "escape/secret.txt", 1024);
        assert!(err.is_err(), "symlink escape must be rejected: {:?}", err);
        let nested_nonexistent = safe_join(&root, "escape/nested/newfile.txt", false);
        assert!(
            nested_nonexistent.is_err(),
            "nonexistent path through symlink must be rejected: {:?}",
            nested_nonexistent
        );
        let _ = fs::remove_dir_all(root);
        let _ = fs::remove_dir_all(outside);
    }

    #[test]
    fn confine_path_in_root_allows_inside_and_rejects_outside() {
        let root = temp_root();
        let outside = std::env::temp_dir().join(format!("bark-confine-out-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&outside).unwrap();
        let outside_file = outside.join("secret.txt");
        fs::write(&outside_file, "secret\n").unwrap();

        let inside_abs = root.join("src/main.rs");
        assert!(confine_path_in_root(&root, inside_abs.to_str().unwrap(), true).is_ok());
        assert!(confine_path_in_root(&root, "src/main.rs", true).is_ok());
        assert!(confine_path_in_root(&root, ".", true).is_ok());
        assert!(confine_path_in_root(&root, outside_file.to_str().unwrap(), true).is_err());
        assert!(confine_path_in_root(&root, "../secret", false).is_err());
        let traversal_abs = format!("{}/../{}", root.display(), outside.file_name().unwrap().to_string_lossy());
        assert!(confine_path_in_root(&root, &traversal_abs, false).is_err());

        let _ = fs::remove_dir_all(root);
        let _ = fs::remove_dir_all(outside);
    }

    #[test]
    fn validate_workspace_dir_allows_root_subdir_and_worktree_and_rejects_outside() {
        let root = temp_root();
        let outside = std::env::temp_dir().join(format!("bark-ws-out-{}", uuid::Uuid::new_v4()));
        let wt = std::env::temp_dir().join(format!("bark-ws-wt-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&outside).unwrap();

        let git = |args: &[&str]| {
            let output = crate::util::git::git_command()
                .args(args)
                .current_dir(&root)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git {:?}: {}",
                args,
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        git(&["add", "-A"]);
        git(&["commit", "-m", "base"]);
        git(&["worktree", "add", wt.to_str().unwrap(), "-b", "wt-test"]);

        assert!(validate_workspace_dir(&root, ".").is_ok());
        assert!(validate_workspace_dir(&root, "src").is_ok());
        assert!(validate_workspace_dir(&root, root.join("src").to_str().unwrap()).is_ok());
        assert!(validate_workspace_dir(&root, wt.to_str().unwrap()).is_ok());
        assert!(validate_workspace_dir(&root, outside.to_str().unwrap()).is_err());
        assert!(validate_workspace_dir(&root, "..").is_err());

        let _ = crate::util::git::git_command()
            .args(["worktree", "remove", "--force", wt.to_str().unwrap()])
            .current_dir(&root)
            .output();
        let _ = fs::remove_dir_all(root);
        let _ = fs::remove_dir_all(outside);
        let _ = fs::remove_dir_all(wt);
    }

    #[test]
    fn validate_registered_root_matches_canonical_allowlist_only() {
        let root = temp_root();
        let registered = std::env::temp_dir().join(format!("bark-reg-{}", uuid::Uuid::new_v4()));
        let outside = std::env::temp_dir().join(format!("bark-unreg-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&registered).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let allowed = vec![root.clone(), registered.clone()];
        assert!(validate_registered_root(root.to_str().unwrap(), &allowed).is_ok());
        assert!(validate_registered_root(registered.to_str().unwrap(), &allowed).is_ok());
        assert!(validate_registered_root(outside.to_str().unwrap(), &allowed).is_err());
        assert!(validate_registered_root(root.join("src").to_str().unwrap(), &allowed).is_err());

        let _ = fs::remove_dir_all(root);
        let _ = fs::remove_dir_all(registered);
        let _ = fs::remove_dir_all(outside);
    }

    #[test]
    fn git_status_porcelain_v2_parses_all_edge_cases() {
        // Normal branch with upstream, ahead/behind, ordinary edit, rename, quoted UTF-8, untracked, and generated paths
        let sample = "\
# branch.oid 0123456789abcdef0123456789abcdef01234567
# branch.head feature/perf
# branch.upstream origin/feature/perf
# branch.ab +3 -2
1 .M N... 100644 100644 100644 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa src/lib.rs
1 M. N... 100644 100644 100644 bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb project_context.md
2 R. N... 100644 100644 100644 cccccccccccccccccccccccccccccccccccccccc cccccccccccccccccccccccccccccccccccccccc R100 new name.txt\told name.txt
? \"caf\\303\\251.txt\"
? dev.board.lock
";
        let status = parse_porcelain_v2_status(sample);
        assert_eq!(status.branch, "feature/perf");
        assert_eq!(status.head, "0123456");
        assert_eq!(status.upstream.as_deref(), Some("origin/feature/perf"));
        assert_eq!(status.ahead, 3);
        assert_eq!(status.behind, 2);
        assert!(!status.clean);
        assert_eq!(status.changes.len(), 3);
        assert_eq!(status.changes[0].status, "M");
        assert_eq!(status.changes[0].path, "src/lib.rs");
        assert_eq!(status.changes[1].status, "R");
        assert_eq!(status.changes[1].path, "old name.txt -> new name.txt");
        assert_eq!(status.changes[2].status, "??");
        assert_eq!(status.changes[2].path, "café.txt");

        // Detached HEAD without upstream
        let detached = "\
# branch.oid deadbeefcafebabe000000000000000000000000
# branch.head (detached)
";
        let status = parse_porcelain_v2_status(detached);
        assert_eq!(status.branch, "HEAD");
        assert_eq!(status.head, "deadbee");
        assert_eq!(status.upstream, None);
        assert_eq!(status.ahead, 0);
        assert_eq!(status.behind, 0);
        assert!(status.clean);

        // Unborn repo with no commits yet
        let unborn = "\
# branch.oid (initial)
# branch.head main
? hello.txt
";
        let status = parse_porcelain_v2_status(unborn);
        assert_eq!(status.branch, "main");
        assert_eq!(status.head, "");
        assert_eq!(status.upstream, None);
        assert_eq!(status.ahead, 0);
        assert_eq!(status.behind, 0);
        assert!(!status.clean);
        assert_eq!(status.changes.len(), 1);
        assert_eq!(status.changes[0].status, "??");
        assert_eq!(status.changes[0].path, "hello.txt");
    }

    #[test]
    fn git_status_runs_single_subprocess_and_handles_real_repo_states() {
        let root = temp_root();
        let git = |args: &[&str]| {
            let output = crate::util::git::git_command()
                .args(args)
                .current_dir(&root)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git {:?}: {}",
                args,
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        };

        // 1. Unborn repo
        git(&["init", "-b", "main"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        crate::util::git::reset_git_spawn_count();
        let unborn = git_status(&root).unwrap();
        assert_eq!(crate::util::git::git_spawn_count(), 1);
        assert_eq!(unborn.branch, "main");
        assert_eq!(unborn.head, "");
        assert!(unborn.upstream.is_none());
        assert!(!unborn.clean);

        // 2. Normal commit + renamed file + generated files ignored
        git(&["add", "-A"]);
        git(&["commit", "-m", "initial"]);
        git(&["mv", "README.md", "DOCS.md"]);
        fs::write(root.join("project_context.md"), "auto\n").unwrap();
        fs::write(root.join("dev.board.lock"), "lock\n").unwrap();

        crate::util::git::reset_git_spawn_count();
        let renamed = git_status(&root).unwrap();
        assert_eq!(crate::util::git::git_spawn_count(), 1);
        assert_eq!(renamed.branch, "main");
        assert_eq!(renamed.head.len(), 7);
        assert!(renamed
            .changes
            .iter()
            .any(|c| c.status == "R" && c.path == "README.md -> DOCS.md"));
        assert!(!renamed
            .changes
            .iter()
            .any(|c| c.path.contains("project_context.md") || c.path.ends_with(".board.lock")));

        // 3. Detached HEAD
        git(&["add", "-A"]);
        git(&["commit", "-m", "rename"]);
        git(&["checkout", "--detach", "HEAD"]);
        crate::util::git::reset_git_spawn_count();
        let detached = git_status(&root).unwrap();
        assert_eq!(crate::util::git::git_spawn_count(), 1);
        assert_eq!(detached.branch, "HEAD");
        assert_eq!(detached.head.len(), 7);
        assert!(detached.clean);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn working_diff_handles_binary_truncation_and_avoids_per_file_git_spawns() {
        let root = temp_root();
        let git = |args: &[&str]| {
            let output = crate::util::git::git_command()
                .args(args)
                .current_dir(&root)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git {:?}: {}",
                args,
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        git(&["add", "-A"]);
        git(&["commit", "-m", "base"]);

        // Tracked edit + multiple untracked text files + untracked binary file
        fs::write(root.join("README.md"), "hello\nedited\n").unwrap();
        for i in 0..5 {
            fs::write(
                root.join(format!("note_{i}.txt")),
                format!("line {i}a\nline {i}b"),
            )
            .unwrap();
        }
        fs::write(root.join("image.bin"), [0x89, 0x50, 0x4e, 0x47, 0x00, 0x01, 0x02]).unwrap();

        crate::util::git::reset_git_spawn_count();
        let diff = git_working_diff(&root).unwrap();
        // Exactly 3 git calls: git_status (1) + git diff HEAD (1) + git ls-files (1).
        // Zero per-file `git diff --no-index` spawns!
        assert_eq!(crate::util::git::git_spawn_count(), 3);
        assert!(diff.diff.contains("+edited"));
        assert!(diff.diff.contains("+line 0a"));
        assert!(diff.diff.contains("\\ No newline at end of file"));
        assert!(diff
            .diff
            .contains("Binary files /dev/null and b/image.bin differ"));
        assert!(diff.files.contains(&"README.md".to_string()));
        assert!(diff.files.contains(&"note_0.txt".to_string()));
        assert!(diff.files.contains(&"image.bin".to_string()));
        assert!(!diff.truncated);

        // Truncation at MAX_WORKING_DIFF_BYTES
        let big_line = "x".repeat(1024);
        let mut big_content = String::with_capacity(MAX_WORKING_DIFF_BYTES + 8192);
        while big_content.len() < MAX_WORKING_DIFF_BYTES + 4096 {
            big_content.push_str(&big_line);
            big_content.push('\n');
        }
        fs::write(root.join("huge.txt"), &big_content).unwrap();

        crate::util::git::reset_git_spawn_count();
        let truncated_diff = git_working_diff(&root).unwrap();
        assert_eq!(crate::util::git::git_spawn_count(), 3);
        assert!(truncated_diff.truncated);
        assert!(truncated_diff.diff.len() <= MAX_WORKING_DIFF_BYTES);

        let _ = fs::remove_dir_all(root);
    }
}
