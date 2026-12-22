//! Worktree management: creation and validation (this module), lifecycle
//! status (`lifecycle`, the one reader/writer of `.board/worktrees/status.json`)
//! and inventory/cleanup (`cleanup`).

pub mod cleanup;
pub mod lifecycle;

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use once_cell::sync::Lazy;

pub const MAX_CONCURRENT_WORKTREES: usize = 8;

/// Process-local mutex per canonicalized repository root so parallel worker
/// threads serialize git worktree mutations before acquiring the cross-process
/// advisory file lock.
static REPO_WORKTREE_LOCKS: Lazy<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

static SLUG_COUNTER: AtomicU64 = AtomicU64::new(1);

fn repo_mutex_for(root: &Path) -> Arc<Mutex<()>> {
    let key = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut locks = REPO_WORKTREE_LOCKS.lock().unwrap_or_else(|e| e.into_inner());
    locks
        .entry(key)
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

/// Serialize all worktree setup, teardown, and pruning mutations for `root`
/// across both threads in this process and concurrent processes.
pub(crate) fn with_worktree_lock<F, R>(root: &Path, f: F) -> Result<R>
where
    F: FnOnce() -> Result<R>,
{
    let repo_lock = repo_mutex_for(root);
    let _in_proc = repo_lock.lock().unwrap_or_else(|e| e.into_inner());
    let board_dir = root.join(".board");
    std::fs::create_dir_all(&board_dir).ok();
    let lock_target = board_dir.join(".worktree");
    crate::util::lock::with_lock(&lock_target, f)
}

/// Validate a worktree slug. Rejects path traversal (`..`, `/`, `\`),
/// leading/trailing dots, empty strings, and non-alphanumeric chars.
pub fn sanitize_slug(slug: &str) -> Result<String> {
    let slug = slug.trim();
    if slug.is_empty() {
        anyhow::bail!("worktree slug cannot be empty");
    }
    if slug.len() > 64 {
        anyhow::bail!("worktree slug is too long (max 64 chars): '{}'", slug);
    }
    if slug.contains("..") || slug.contains('/') || slug.contains('\\') || slug.starts_with('.') || slug.ends_with('.') {
        anyhow::bail!("path traversal or invalid dots in worktree slug: '{}'", slug);
    }
    if !slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        anyhow::bail!("slug contains invalid characters (only letters, numbers, '_' and '-' allowed): '{}'", slug);
    }
    Ok(slug.to_string())
}

/// Generate a collision-free, sanitized worktree slug derived from `base`.
/// Guarantees valid characters, <= 64 chars, and uniqueness across concurrent
/// callers via an atomic sequence counter + UUIDv4 entropy.
pub fn unique_slug(base: &str) -> String {
    let raw = crate::util::slug::to_slug(base);
    let prefix_src = if raw.is_empty() { "run".to_string() } else { raw };
    let seq = SLUG_COUNTER.fetch_add(1, Ordering::Relaxed);
    let uuid_short = &uuid::Uuid::new_v4().simple().to_string()[..8];
    let suffix = format!("{seq:x}-{uuid_short}");
    let max_prefix = 64usize.saturating_sub(suffix.len() + 1);
    let prefix: String = prefix_src.chars().take(max_prefix).collect();
    let prefix = prefix.trim_matches('-');
    if prefix.is_empty() {
        format!("run-{suffix}")
    } else {
        format!("{prefix}-{suffix}")
    }
}

/// Root for agent worktrees under an explicit project root:
/// `<root>/.board/worktrees/`.
pub fn worktrees_root_at(root: &Path) -> Result<PathBuf> {
    let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let wt_root = canonical_root.join(".board").join("worktrees");
    std::fs::create_dir_all(&wt_root).ok();
    Ok(wt_root)
}

/// Root for agent worktrees: `<repo>/.board/worktrees/` (gitignored).
pub fn worktrees_root() -> Result<PathBuf> {
    let board_dir = crate::storage::board_dir::find_board_dir()?;
    let root = board_dir
        .parent()
        .context("fatal: .board is at filesystem root")?
        .join(".board")
        .join("worktrees");
    std::fs::create_dir_all(&root).ok();
    Ok(root)
}

/// Strictly resolve `<wt_root>/<slug>`, guaranteeing:
/// 1. `slug` passes [`sanitize_slug`].
/// 2. The resolved path is a direct child of the canonicalized `wt_root` inside `root`.
/// 3. If the target already exists, it is NOT a symlink (preventing symlink escapes).
pub(crate) fn resolve_managed_worktree_path(
    root: &Path,
    slug: &str,
    create_root: bool,
) -> Result<(PathBuf, PathBuf)> {
    let clean_slug = sanitize_slug(slug)?;
    let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let wt_root = canonical_root.join(".board").join("worktrees");
    if create_root {
        std::fs::create_dir_all(&wt_root).with_context(|| {
            format!("creating worktrees root at {}", wt_root.display())
        })?;
    }
    let canonical_wt_root = if wt_root.exists() {
        let meta = std::fs::symlink_metadata(&wt_root).with_context(|| {
            format!("inspecting worktrees root {}", wt_root.display())
        })?;
        if meta.file_type().is_symlink() {
            anyhow::bail!(
                "refusing to operate on symlinked worktrees root: {}",
                wt_root.display()
            );
        }
        let resolved = std::fs::canonicalize(&wt_root).unwrap_or_else(|_| wt_root.clone());
        if !resolved.starts_with(&canonical_root) {
            anyhow::bail!(
                "worktrees root escapes repository root: {}",
                resolved.display()
            );
        }
        resolved
    } else {
        wt_root
    };

    let candidate = canonical_wt_root.join(&clean_slug);
    if candidate
        .components()
        .any(|c| matches!(c, Component::ParentDir))
        || candidate.parent() != Some(canonical_wt_root.as_path())
    {
        anyhow::bail!("worktree path escapes root: {}", candidate.display());
    }

    if let Ok(meta) = std::fs::symlink_metadata(&candidate) {
        if meta.file_type().is_symlink() {
            anyhow::bail!(
                "refusing to operate on symlink inside managed worktree root: {}",
                candidate.display()
            );
        }
        if meta.is_dir() {
            let canonical_candidate =
                std::fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
            if !canonical_candidate.starts_with(&canonical_wt_root)
                || canonical_candidate == canonical_wt_root
            {
                anyhow::bail!(
                    "worktree path escapes managed root: {}",
                    canonical_candidate.display()
                );
            }
        }
    }

    Ok((canonical_wt_root, candidate))
}

fn project_root() -> Result<PathBuf> {
    crate::storage::board_dir::find_project_root()
}

/// True when the main checkout has uncommitted *tracked* changes.
/// Agents must never inherit a dirty tree — refuse acquisition instead.
/// Untracked files (e.g. fresh `.board/` output) are ignored: git worktrees
/// are created at HEAD and do not inherit them.
pub fn main_is_dirty() -> Result<bool> {
    let root = project_root()?;
    let out = crate::util::git::git_command()
        .args(["status", "--porcelain"])
        .current_dir(&root)
        .output()
        .context("git status failed — is this a git repo?")?;
    if !out.status.success() {
        return Ok(true);
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.starts_with("??"))
        .any(|l| {
            let path = if l.len() >= 3 { l[3..].trim() } else { "" };
            !path.ends_with(".board")
                && path != "project_context.md"
                && !path.ends_with(".board.lock")
        }))
}

fn git_in(root: &PathBuf, args: &[&str]) -> Result<String> {
    let out = crate::util::git::git_command()
        .args(args)
        .current_dir(root)
        .output()
        .context(format!("git {} failed to run", args.join(" ")))?;
    if !out.status.success() {
        anyhow::bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Create a worktree for `branch`, reusing the branch when it already exists.
///
/// A failed run releases its worktree but intentionally keeps the branch so the
/// work can be inspected. A manual cleanup can also remove a worktree without
/// deleting its branch. In both cases the branch is an orphan: no worktree
/// checks it out, so a new attempt can safely reuse it instead of failing.
/// Reusing preserves any commits the abandoned attempt made.
fn add_worktree(root: &PathBuf, path: &PathBuf, branch: &str, branch_exists: bool) -> Result<()> {
    let path_arg = path.to_str().context("non-utf8 worktree path")?;
    let args: Vec<&str> = if branch_exists {
        vec!["worktree", "add", path_arg, branch]
    } else {
        vec!["worktree", "add", path_arg, "-b", branch]
    };
    match git_in(root, &args) {
        Ok(_) => Ok(()),
        Err(first) => {
            // A transient index lock or metadata left by a killed process must
            // not stop the prompt. Prune and retry once before surfacing.
            let _ = git_in(root, &["worktree", "prune"]);
            if path.exists() {
                let registered = list_worktrees_in(root)
                    .unwrap_or_default()
                    .iter()
                    .any(|(other, _, _)| Path::new(other) == path);
                if !registered {
                    let _ = std::fs::remove_dir_all(path);
                }
            }
            git_in(root, &args)
                .map(|_| ())
                .with_context(|| format!("{first}; retried after worktree prune and still failed"))
        }
    }
}

fn create_worktree_from_branch(root: &PathBuf, path: &PathBuf, branch: &str) -> Result<()> {
    let branch_exists = !git_in(root, &["branch", "--list", branch])?.is_empty();

    if branch_exists {
        let checked_out = list_worktrees_in(root)?
            .iter()
            .any(|(_, other_branch, _)| other_branch == branch);
        if checked_out {
            anyhow::bail!(
                "branch '{}' is already checked out in another worktree; release that worktree before starting a new attempt",
                branch
            );
        }
        // Reuse the existing branch, keeping any work committed on it.
        add_worktree(root, path, branch, true)?;
    } else {
        add_worktree(root, path, branch, false)?;
    }
    Ok(())
}

/// Acquire an isolated worktree for a task in the current project.
///
/// Creates `.board/worktrees/<slug>` on branch `bark/<slug>` from HEAD.
/// Safe even when the main checkout has uncommitted changes (worktrees are
/// isolated and do not inherit the working tree). An orphan branch left by a
/// previous attempt is reused rather than blocking the new worktree.
/// Enforces `MAX_CONCURRENT_WORKTREES` and serializes git worktree mutations.
pub fn acquire_worktree(slug: &str) -> Result<PathBuf> {
    let root = project_root()?;
    acquire_worktree_at(&root, slug)
}

/// Acquire an isolated worktree under an explicit repository `root`.
pub fn acquire_worktree_at(root: &Path, slug: &str) -> Result<PathBuf> {
    let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    with_worktree_lock(&canonical_root, || {
        acquire_worktree_locked(&canonical_root, slug)
    })
}

/// Acquire an isolated worktree with a guaranteed collision-free slug derived
/// from `base_slug` under an explicit repository `root`.
///
/// Returns `(slug, worktree_path)` with branch `bark/<slug>`.
pub fn acquire_unique_worktree_at(root: &Path, base_slug: &str) -> Result<(String, PathBuf)> {
    let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    with_worktree_lock(&canonical_root, || {
        let mut last_err = None;
        for _ in 0..8 {
            let candidate_slug = unique_slug(base_slug);
            let (_, candidate_path) =
                resolve_managed_worktree_path(&canonical_root, &candidate_slug, true)?;
            let branch = format!("bark/{candidate_slug}");
            let branch_exists = !git_in(&canonical_root, &["branch", "--list", &branch])?
                .is_empty();
            if candidate_path.exists() || branch_exists {
                continue;
            }
            match acquire_worktree_locked(&canonical_root, &candidate_slug) {
                Ok(path) => return Ok((candidate_slug, path)),
                Err(err) => {
                    // Quota or git errors should not be retried with a different slug.
                    if err.to_string().contains("maximum concurrent worktrees") {
                        return Err(err);
                    }
                    last_err = Some(err);
                }
            }
        }
        Err(last_err.unwrap_or_else(|| {
            anyhow::anyhow!("failed to allocate a unique worktree slug for '{}'", base_slug)
        }))
    })
}

fn acquire_worktree_locked(root: &PathBuf, slug: &str) -> Result<PathBuf> {
    let clean_slug = sanitize_slug(slug)?;
    let (wt_root, path) = resolve_managed_worktree_path(root, &clean_slug, true)?;

    if path.exists() {
        // A crashed setup or a manual cleanup can leave a directory behind
        // that git no longer knows about. It is safe to remove an unregistered
        // orphan; a live worktree must never be silently discarded.
        let canonical_path = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        let registered = list_worktrees_in(root)?
            .iter()
            .any(|(registered, _, _)| {
                let reg_path = Path::new(registered);
                let canonical_reg = std::fs::canonicalize(reg_path)
                    .unwrap_or_else(|_| reg_path.to_path_buf());
                canonical_reg == canonical_path || reg_path == path.as_path()
            });
        if registered {
            anyhow::bail!(
                "worktree '{}' already acquired at {}",
                clean_slug,
                path.display()
            );
        }
        std::fs::remove_dir_all(&path).with_context(|| {
            format!(
                "removing orphaned worktree directory at {}",
                path.display()
            )
        })?;
    }

    // Check active managed worktrees against quota
    let count_managed = || -> usize {
        list_worktrees_in(root)
            .unwrap_or_default()
            .iter()
            .filter(|(p, _, _)| is_managed_worktree_in(root, Path::new(p)))
            .count()
    };
    if count_managed() >= MAX_CONCURRENT_WORKTREES {
        // Try auto-pruning stale worktrees under the already-held lock.
        let _ = prune_stale_worktrees_locked(root, &wt_root);
        if count_managed() >= MAX_CONCURRENT_WORKTREES {
            anyhow::bail!(
                "maximum concurrent worktrees ({}) reached; release or clean inactive worktrees before starting new ones",
                MAX_CONCURRENT_WORKTREES
            );
        }
    }

    let branch = format!("bark/{}", clean_slug);
    create_worktree_from_branch(root, &path, &branch)?;

    // Configure shared build cache (e.g. symlinking target) to conserve disk and memory
    let _ = setup_shared_build_cache_in(root, &path);

    Ok(path)
}

/// Release a worktree: remove it and prune git metadata.
/// `delete_branch` also deletes `bark/<slug>` (use after successful merge).
pub fn release_worktree(slug: &str, delete_branch: bool) -> Result<()> {
    let root = project_root()?;
    release_worktree_at(&root, slug, delete_branch)
}

/// Release a worktree under an explicit repository `root`.
pub fn release_worktree_at(root: &Path, slug: &str, delete_branch: bool) -> Result<()> {
    let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    with_worktree_lock(&canonical_root, || {
        release_worktree_locked(&canonical_root, slug, delete_branch)
    })
}

fn release_worktree_locked(root: &PathBuf, slug: &str, delete_branch: bool) -> Result<()> {
    let clean_slug = sanitize_slug(slug)?;
    let (_, path) = resolve_managed_worktree_path(root, &clean_slug, false)?;

    if path.exists() {
        git_in(
            root,
            &[
                "worktree",
                "remove",
                "--force",
                path.to_str().context("non-utf8 worktree path")?,
            ],
        )
        .ok();
        // Belt and suspenders: remove dir if git left it behind.
        if path.exists() {
            std::fs::remove_dir_all(&path).ok();
        }
    }
    git_in(root, &["worktree", "prune"])?;

    if delete_branch {
        let branch = format!("bark/{}", clean_slug);
        git_in(root, &["branch", "-D", &branch]).ok();
    }
    let _ = lifecycle::record_status_at(&root.join(".board"), &clean_slug, lifecycle::WorktreeStatus::Removed);
    Ok(())
}

/// Parse `git worktree list --porcelain` into (path, branch, commit) rows.
pub fn list_worktrees() -> Result<Vec<(String, String, String)>> {
    list_worktrees_in(&project_root()?)
}

/// Same as [`list_worktrees`] for an explicit repository root, so callers that
/// already resolved the project (the server, cleanup tests) do not depend on
/// the process working directory.
pub fn list_worktrees_in(root: &Path) -> Result<Vec<(String, String, String)>> {
    let root = root.to_path_buf();
    let out = git_in(&root, &["worktree", "list", "--porcelain"])?;
    let mut rows = Vec::new();
    let (mut path, mut branch, mut commit) = (String::new(), String::new(), String::new());
    let flush = |path: &mut String, branch: &mut String, commit: &mut String, rows: &mut Vec<(String, String, String)>| {
        if !path.is_empty() {
            rows.push((
                std::mem::take(path),
                std::mem::take(branch),
                std::mem::take(commit),
            ));
        }
    };
    for line in out.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            flush(&mut path, &mut branch, &mut commit, &mut rows);
            path = p.to_string();
        } else if let Some(b) = line.strip_prefix("branch refs/heads/") {
            branch = b.to_string();
        } else if let Some(h) = line.strip_prefix("HEAD ") {
            commit = h.to_string();
        } else if line == "bare" || line == "detached" {
            branch = line.to_string();
        }
    }
    flush(&mut path, &mut branch, &mut commit, &mut rows);
    Ok(rows)
}

/// Structural check: `path` has no `..` components and contains consecutive
/// normal components `[".board", "worktrees", <valid-slug>]` (or deeper).
fn has_managed_worktree_components(path: &Path) -> bool {
    let mut normals = Vec::new();
    for component in path.components() {
        match component {
            Component::ParentDir => return false,
            Component::Normal(seg) => normals.push(seg.to_string_lossy()),
            _ => {}
        }
    }
    for window in normals.windows(3) {
        if window[0] == ".board" && window[1] == "worktrees" && sanitize_slug(&window[2]).is_ok() {
            return true;
        }
    }
    false
}

/// True if `path` is strictly inside `<root>/.board/worktrees/` (with no
/// parent-dir traversal or symlink escape).
pub fn is_managed_worktree_in(root: &Path, path: &Path) -> bool {
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return false;
    }
    let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let wt_root = canonical_root.join(".board").join("worktrees");
    let canonical_wt_root = std::fs::canonicalize(&wt_root).unwrap_or_else(|_| wt_root.clone());

    let candidate = if path.exists() {
        if std::fs::symlink_metadata(path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            return false;
        }
        std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };

    (candidate.starts_with(&canonical_wt_root) && candidate != canonical_wt_root)
        || (path.starts_with(&wt_root) && path != wt_root)
}

/// True if `path` is inside a bark-managed worktree.
/// Rejects path traversal (`..`) and symlinks escaping the managed root.
pub fn is_managed_worktree(path: &str) -> bool {
    let p = Path::new(path);
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return false;
    }
    if let Ok(root) = project_root() {
        if is_managed_worktree_in(&root, p) {
            return true;
        }
    }
    has_managed_worktree_components(p)
}

/// RAII guard for an acquired worktree.
/// If dropped before being marked successful or explicitly kept,
/// it automatically releases the worktree and prunes git metadata,
/// ensuring zero orphaned directories or leaked disk space.
pub struct WorktreeGuard {
    pub root: PathBuf,
    pub slug: String,
    pub path: PathBuf,
    preserved: bool,
    delete_branch_on_drop: bool,
}

impl WorktreeGuard {
    pub fn acquire(slug: &str) -> Result<Self> {
        let root = project_root()?;
        Self::acquire_at(&root, slug)
    }

    pub fn acquire_at(root: &Path, slug: &str) -> Result<Self> {
        let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let path = acquire_worktree_at(&canonical_root, slug)?;
        Ok(Self {
            root: canonical_root,
            slug: slug.to_string(),
            path,
            preserved: false,
            delete_branch_on_drop: false,
        })
    }

    pub fn acquire_unique_at(root: &Path, base_slug: &str) -> Result<Self> {
        let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let (slug, path) = acquire_unique_worktree_at(&canonical_root, base_slug)?;
        Ok(Self {
            root: canonical_root,
            slug,
            path,
            preserved: false,
            delete_branch_on_drop: false,
        })
    }

    /// Control whether dropping an unpreserved guard also deletes `bark/<slug>`.
    pub fn with_delete_branch_on_drop(mut self, delete_branch: bool) -> Self {
        self.delete_branch_on_drop = delete_branch;
        self
    }

    /// Mark the worktree as preserved (e.g. when successfully merged or handed off),
    /// so the Drop implementation will not release or delete it.
    pub fn preserve(&mut self) {
        self.preserved = true;
    }

    /// Explicitly release the worktree immediately.
    pub fn release(mut self, delete_branch: bool) -> Result<()> {
        self.preserved = true;
        release_worktree_at(&self.root, &self.slug, delete_branch)
    }
}

impl Drop for WorktreeGuard {
    fn drop(&mut self) {
        if !self.preserved {
            let _ = release_worktree_at(&self.root, &self.slug, self.delete_branch_on_drop);
        }
    }
}

/// Configure a shared compilation cache for a worktree to conserve disk space.
/// Directs `target` or package caches to a centralized repository location.
pub fn setup_shared_build_cache(worktree_path: &Path) -> Result<()> {
    let root = project_root()?;
    setup_shared_build_cache_in(&root, worktree_path)
}

fn setup_shared_build_cache_in(root: &Path, worktree_path: &Path) -> Result<()> {
    let shared_target = root.join("target");
    let wt_target = worktree_path.join("target");

    // If the main project has a target directory and the worktree does not yet have one
    if shared_target.exists() && !wt_target.exists() {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&shared_target, &wt_target).ok();
        }
    }
    Ok(())
}

/// Configure sparse checkout inside a worktree to only populate necessary directories.
pub fn configure_sparse_checkout(worktree_path: &Path, paths: &[&str]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut args = vec!["sparse-checkout", "set", "--no-cone"];
    args.extend_from_slice(paths);
    let out = crate::util::git::git_command()
        .args(&args)
        .current_dir(worktree_path)
        .output()
        .context("git sparse-checkout set failed")?;
    if !out.status.success() {
        anyhow::bail!(
            "git sparse-checkout failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

/// Prune stale or orphaned worktree directories under `.board/worktrees/`.
/// Returns the count of cleaned up worktrees.
pub fn prune_stale_worktrees() -> Result<usize> {
    let root = project_root()?;
    prune_stale_worktrees_at(&root)
}

/// Prune stale or orphaned worktree directories under an explicit repository `root`.
/// Serialized under the repository worktree lock so it never races with active
/// parallel worktree provisioning or teardown.
pub fn prune_stale_worktrees_at(root: &Path) -> Result<usize> {
    let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    with_worktree_lock(&canonical_root, || {
        let wt_root = canonical_root.join(".board").join("worktrees");
        if !wt_root.exists() {
            let _ = git_in(&canonical_root, &["worktree", "prune"]);
            return Ok(0);
        }
        let canonical_wt_root =
            std::fs::canonicalize(&wt_root).unwrap_or_else(|_| wt_root.clone());
        prune_stale_worktrees_locked(&canonical_root, &canonical_wt_root)
    })
}

fn prune_stale_worktrees_locked(root: &PathBuf, wt_root: &Path) -> Result<usize> {
    if !wt_root.exists() {
        return Ok(0);
    }

    // First clear any dead git worktree administrative metadata.
    let _ = git_in(root, &["worktree", "prune"]);

    let active_worktrees = list_worktrees_in(root).unwrap_or_default();
    let active_paths: HashSet<PathBuf> = active_worktrees
        .iter()
        .map(|(p, _, _)| {
            let pb = PathBuf::from(p);
            std::fs::canonicalize(&pb).unwrap_or(pb)
        })
        .collect();
    let active_branches: HashSet<&str> = active_worktrees
        .iter()
        .map(|(_, b, _)| b.as_str())
        .collect();

    let mut pruned_count = 0;

    // 1. Remove physical directories not registered in git's worktree list.
    // Use `file_type()` (does NOT follow symlinks) so symlinks are never followed.
    if let Ok(entries) = std::fs::read_dir(wt_root) {
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if !ft.is_dir() || ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            let Some(slug) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if sanitize_slug(slug).is_err() {
                continue;
            }
            // Double-check containment before any deletion.
            let canonical_path = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if !canonical_path.starts_with(wt_root) || canonical_path == wt_root {
                continue;
            }
            if !active_paths.contains(&canonical_path) {
                if std::fs::remove_dir_all(&canonical_path).is_ok() {
                    pruned_count += 1;
                    // Removing an unregistered worktree directory can leave
                    // its branch orphaned. Delete it if not checked out elsewhere.
                    let branch = format!("bark/{}", slug);
                    if !active_branches.contains(branch.as_str()) {
                        let _ = git_in(root, &["branch", "-D", &branch]);
                    }
                    let _ = lifecycle::record_status_at(
                        &root.join(".board"),
                        slug,
                        lifecycle::WorktreeStatus::Removed,
                    );
                }
            }
        }
    }

    // 2. Identify active worktrees that belong to completed/terminal runs or dead PIDs
    let runs = crate::runtime::RuntimeStore::from_project_root(root)
        .ok()
        .and_then(|s| s.list_runs(None).ok())
        .unwrap_or_default();

    for (p, b, _) in &active_worktrees {
        let p_buf = PathBuf::from(p);
        if !is_managed_worktree_in(root, &p_buf) {
            continue;
        }
        let slug = match p_buf.file_name().and_then(|n| n.to_str()) {
            Some(s) => s,
            None => continue,
        };
        let canonical_p = std::fs::canonicalize(&p_buf).unwrap_or_else(|_| p_buf.clone());

        let matching_run = runs.iter().find(|r| {
            r.worktree
                .as_deref()
                .map(|wt| {
                    let wt_path = Path::new(wt);
                    wt_path == p_buf.as_path()
                        || std::fs::canonicalize(wt_path)
                            .map(|c| c == canonical_p)
                            .unwrap_or(false)
                })
                .unwrap_or(false)
                || r.branch.as_deref() == Some(b)
        });

        if let Some(run) = matching_run {
            let is_dead = run.pid.map(|pid| !crate::agent::pid_alive(pid)).unwrap_or(true);
            let is_stale_terminal = match run.status {
                crate::runtime::RunStatus::Merged => true,
                crate::runtime::RunStatus::Cancelled if is_dead => true,
                crate::runtime::RunStatus::Failed if is_dead && run.diff_stats.files == 0 => true,
                _ => false,
            };

            if is_stale_terminal {
                if release_worktree_locked(root, slug, true).is_ok() {
                    pruned_count += 1;
                }
            }
        }
    }

    let _ = git_in(root, &["worktree", "prune"]);

    Ok(pruned_count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_managed_worktree() {
        assert!(is_managed_worktree("/foo/bar/.board/worktrees/task-1"));
        assert!(!is_managed_worktree("/foo/bar/src/main.rs"));
    }

    #[test]
    fn test_sanitize_slug_valid() {
        assert_eq!(sanitize_slug("task-123").unwrap(), "task-123");
        assert_eq!(sanitize_slug("fix_auth_bug").unwrap(), "fix_auth_bug");
        assert_eq!(sanitize_slug("run_5ab22505").unwrap(), "run_5ab22505");
    }

    #[test]
    fn test_sanitize_slug_rejects_traversal() {
        assert!(sanitize_slug("../../evil").is_err());
        assert!(sanitize_slug("..").is_err());
        assert!(sanitize_slug("/etc/passwd").is_err());
        assert!(sanitize_slug("foo/bar").is_err());
        assert!(sanitize_slug("foo\\bar").is_err());
        assert!(sanitize_slug(".hidden").is_err());
        assert!(sanitize_slug("trailing.").is_err());
        assert!(sanitize_slug("   ").is_err());
    }

    fn temp_repo() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "bark-worktree-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        git_in(&root, &["init", "-q"]).unwrap();
        std::fs::write(root.join("README"), "init\n").unwrap();
        git_in(&root, &["add", "README"]).unwrap();
        git_in(
            &root,
            &[
                "-c",
                "user.email=test@example.com",
                "-c",
                "user.name=Test",
                "commit",
                "-qm",
                "init",
            ],
        )
        .unwrap();
        root
    }

    fn worktree_path(root: &PathBuf, slug: &str) -> PathBuf {
        let path = root.join(".board").join("worktrees").join(slug);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        path
    }

    #[test]
    fn test_create_worktree_from_branch_creates_new_branch() {
        let root = temp_repo();
        let path = worktree_path(&root, "fresh");
        create_worktree_from_branch(&root, &path, "bark/fresh").unwrap();
        assert!(path.join("README").exists());
        assert_eq!(git_in(&path, &["branch", "--show-current"]).unwrap(), "bark/fresh");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn test_create_worktree_from_branch_reuses_orphan_branch() {
        let root = temp_repo();
        // Simulate a failed run whose worktree was removed but branch survived.
        git_in(&root, &["branch", "bark/orphan"]).unwrap();
        let path = worktree_path(&root, "orphan");
        create_worktree_from_branch(&root, &path, "bark/orphan").unwrap();
        assert!(path.join("README").exists());
        assert_eq!(git_in(&path, &["branch", "--show-current"]).unwrap(), "bark/orphan");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn test_create_worktree_from_branch_rejects_checked_out_branch() {
        let root = temp_repo();
        let first = worktree_path(&root, "first");
        create_worktree_from_branch(&root, &first, "bark/taken").unwrap();
        let second = worktree_path(&root, "second");
        let error = create_worktree_from_branch(&root, &second, "bark/taken").unwrap_err();
        assert!(error.to_string().contains("already checked out"));
        std::fs::remove_dir_all(&root).ok();
    }
}
