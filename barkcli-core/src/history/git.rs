//! Git history reading utilities.
//!
//! All operations are **read-only** against the git repository. This module
//! NEVER writes, amends, rebases, or force-pushes. It only reads commit
//! metadata, diffs, and patch-ids to feed the heuristic grouping engine.
//!
//! Handles: merge commits, octopus merges, empty commits, renames, shallow
//! clones, detached HEAD, multiple branches, and very large repos (stream +
//! cap).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Stdio;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Maximum commits to read per scan (safety cap for very large repos).
pub const DEFAULT_MAX_COMMITS: usize = 500;

/// Raw commit data extracted from git log.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawCommit {
    pub sha: String,
    pub parents: Vec<String>,
    pub subject: String,
    pub body: String,
    pub author: String,
    pub author_email: String,
    pub date: DateTime<Utc>,
    /// Git trailers (key: value lines at end of message).
    pub trailers: Vec<(String, String)>,
    /// Whether this is a merge commit (2+ parents).
    pub is_merge: bool,
    /// Whether this is an empty commit (no file changes).
    pub is_empty: bool,
    /// Files changed in this commit (relative paths).
    pub files_changed: Vec<String>,
    /// Additions count from diff --shortstat.
    pub additions: u64,
    /// Deletions count from diff --shortstat.
    pub deletions: u64,
    /// Patch-id for rebase resilience.
    pub patch_id: Option<String>,
}

/// Options controlling which commit metadata `read_commits_with_options` fetches.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ReadCommitsOptions {
    pub include_patch_id: bool,
}

impl Default for ReadCommitsOptions {
    fn default() -> Self {
        Self {
            include_patch_id: true,
        }
    }
}

/// Read commits from a branch, newest first.
///
/// # Arguments
/// * `root` — path to the git repo root
/// * `branch` — branch name (or "HEAD")
/// * `since` — optional SHA to start from (exclusive); if None, reads all
/// * `max` — maximum commits to read (safety cap)
///
/// Returns commits newest-first (git log order).
pub fn read_commits(
    root: &Path,
    branch: &str,
    since: Option<&str>,
    max: usize,
) -> Result<Vec<RawCommit>> {
    read_commits_with_options(root, branch, since, max, ReadCommitsOptions::default())
}

/// Internal helper for reading commits with configurable options (e.g. skipping patch-id).
pub(crate) fn read_commits_with_options(
    root: &Path,
    branch: &str,
    since: Option<&str>,
    max: usize,
    options: ReadCommitsOptions,
) -> Result<Vec<RawCommit>> {
    crate::util::git::validate_git_ref(branch)?;
    if let Some(sha) = since {
        crate::util::git::validate_git_sha(sha)?;
    }
    if max == 0 {
        return Ok(Vec::new());
    }

    let rev_spec = match since {
        Some(sha) => format!("{sha}..{branch}"),
        None => branch.to_string(),
    };
    let max_arg = max.to_string();

    // Pass 1: single bounded git log with record/unit separators, full message (%B), and --numstat.
    let output = crate::util::git::git_command()
        .arg("-C")
        .arg(root)
        .args([
            "log",
            "-n",
            &max_arg,
            "--numstat",
            "--no-renames",
            "--format=%x1e%H%x1f%P%x1f%s%x1f%an%x1f%ae%x1f%aI%x1f%B%x1f",
            "--end-of-options",
            &rev_spec,
        ])
        .output()
        .context("failed to run git log")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("does not have any commits") || stderr.contains("unknown revision") {
            return Ok(Vec::new());
        }
        anyhow::bail!(
            "git log failed (exit {}): {}",
            output.status.code().unwrap_or(-1),
            stderr.trim()
        );
    }

    let text = String::from_utf8_lossy(&output.stdout);
    let mut commits = Vec::new();

    for record in text.split('\x1e') {
        if record.is_empty() {
            continue;
        }

        let mut parts = record.splitn(8, '\x1f');
        let (
            Some(sha_raw),
            Some(parents_raw),
            Some(subject_raw),
            Some(author_raw),
            Some(author_email_raw),
            Some(date_raw),
            Some(body_raw),
            Some(numstat_raw),
        ) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        )
        else {
            continue;
        };

        let sha = sha_raw.trim().to_string();
        if sha.is_empty() {
            continue;
        }
        let parents: Vec<String> = parents_raw
            .split_whitespace()
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let subject = subject_raw.trim().to_string();
        let author = author_raw.trim().to_string();
        let author_email = author_email_raw.trim().to_string();
        let date = parse_git_date(date_raw.trim()).unwrap_or_else(|_| Utc::now());
        let is_merge = parents.len() > 1;

        let (body, trailers) = parse_body_trailers(body_raw);
        let (files_changed, additions, deletions) = parse_numstat(numstat_raw);
        let is_empty = files_changed.is_empty();

        commits.push(RawCommit {
            sha,
            parents,
            subject,
            body,
            author,
            author_email,
            date,
            trailers,
            is_merge,
            is_empty,
            files_changed,
            additions,
            deletions,
            patch_id: None,
        });

        if commits.len() >= max {
            break;
        }
    }

    // Pass 2 (optional): batch patch-id computation via one piped `git log -p | git patch-id`.
    if options.include_patch_id && commits.iter().any(|c| !c.is_merge && !c.is_empty) {
        let patch_ids = compute_patch_ids_batch(root, &rev_spec, max);
        for commit in &mut commits {
            if !commit.is_merge {
                commit.patch_id = patch_ids.get(&commit.sha).cloned();
            }
        }
    }

    Ok(commits)
}

/// Compute git patch-ids in batch by piping a bounded `git log -p --no-merges` into `git patch-id`.
///
/// Best-effort: returns an empty map on spawn or command failure.
fn compute_patch_ids_batch(root: &Path, rev_spec: &str, max: usize) -> HashMap<String, String> {
    let max_arg = max.to_string();
    let mut log_child = match crate::util::git::git_command()
        .arg("-C")
        .arg(root)
        .args([
            "log",
            "-p",
            "-n",
            &max_arg,
            "--no-merges",
            "--end-of-options",
            rev_spec,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return HashMap::new(),
    };

    let Some(log_stdout) = log_child.stdout.take() else {
        let _ = log_child.wait();
        return HashMap::new();
    };

    let patch_child = match crate::util::git::git_command()
        .arg("patch-id")
        .stdin(Stdio::from(log_stdout))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => {
            let _ = log_child.wait();
            return HashMap::new();
        }
    };

    let patch_output = patch_child.wait_with_output();
    let _ = log_child.wait();

    let Ok(output) = patch_output else {
        return HashMap::new();
    };
    if !output.status.success() {
        return HashMap::new();
    }

    let mut map = HashMap::new();
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        if let (Some(patch_id), Some(commit_sha)) = (parts.next(), parts.next()) {
            if !patch_id.is_empty() && !commit_sha.is_empty() {
                map.insert(commit_sha.to_string(), patch_id.to_string());
            }
        }
    }
    map
}

/// Parse `git log --numstat --no-renames` output into `(files_changed, additions, deletions)`.
///
/// Binary files emit `-\t-\t<path>`; non-numeric counts are treated as 0 while
/// still recording the changed file path.
fn parse_numstat(text: &str) -> (Vec<String>, u64, u64) {
    let mut files_changed = Vec::new();
    let mut additions = 0u64;
    let mut deletions = 0u64;

    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(3, '\t');
        let (Some(add_str), Some(del_str), Some(path)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let path = path.trim();
        if path.is_empty() {
            continue;
        }
        if let Ok(n) = add_str.trim().parse::<u64>() {
            additions += n;
        }
        if let Ok(n) = del_str.trim().parse::<u64>() {
            deletions += n;
        }
        files_changed.push(path.to_string());
    }

    (files_changed, additions, deletions)
}

/// Parse git shortstat output into (additions, deletions).
#[cfg(test)]
fn parse_shortstat(text: &str) -> (u64, u64) {
    let mut additions = 0u64;
    let mut deletions = 0u64;
    for part in text.split(',') {
        let part = part.trim();
        // Match "N insertion(s)(+)" or "N deletion(s)(-)")
        if part.contains("insertion") {
            additions = part
                .split_whitespace()
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
        } else if part.contains("deletion") {
            deletions = part
                .split_whitespace()
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
        }
    }
    (additions, deletions)
}

/// Parse body and trailers from the raw body text.
fn parse_body_trailers(raw: &str) -> (String, Vec<(String, String)>) {
    let mut trailers = Vec::new();
    let mut body_lines = Vec::new();
    let mut in_trailer_section = false;

    for line in raw.lines() {
        // Trailers are "Key: value" lines at the end of the commit message.
        // A trailer line matches "Key: value" or "Key: value" (with continuation).
        if let Some((key, value)) = parse_trailer_line(line) {
            trailers.push((key, value));
            in_trailer_section = true;
        } else if in_trailer_section && line.starts_with(' ') {
            // Continuation of previous trailer value
            if let Some(last) = trailers.last_mut() {
                last.1.push(' ');
                last.1.push_str(line.trim());
            }
        } else {
            body_lines.push(line.to_string());
            // Once we hit non-trailer content after trailers, stop trailer section
            if !in_trailer_section || !line.trim().is_empty() {
                in_trailer_section = false;
            }
        }
    }

    let body = body_lines.join("\n").trim().to_string();
    (body, trailers)
}

/// Parse a single line as a git trailer "Key: value".
fn parse_trailer_line(line: &str) -> Option<(String, String)> {
    // Match "Key: value" — key is alphanumeric + hyphens, followed by colon + space
    let line = line.trim_end();
    if let Some(colon_pos) = line.find(':') {
        let key = line[..colon_pos].trim();
        let value = line[colon_pos + 1..].trim();
        // Key should be a reasonable trailer key (alphanumeric, hyphens)
        if !key.is_empty()
            && key.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')
            && !value.is_empty()
        {
            return Some((key.to_string(), value.to_string()));
        }
    }
    None
}

/// Parse git date string to DateTime<Utc>.
fn parse_git_date(s: &str) -> Result<DateTime<Utc>> {
    // Git dates are like "2024-01-15T10:30:00+00:00" or "2024-01-15T10:30:00-05:00"
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc))
        .context(format!("failed to parse git date: {}", s))
}

/// Parse command output lines into a Vec<String>.
fn parse_lines(output: std::io::Result<std::process::Output>) -> Vec<String> {
    match output {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

/// Check if a SHA exists in the repository.
pub fn commit_exists(root: &Path, sha: &str) -> bool {
    if crate::util::git::validate_git_sha(sha).is_err() {
        return false;
    }
    crate::util::git::git_command()
        .arg("-C")
        .arg(root.to_str().unwrap_or("."))
        .args(["cat-file", "-e", "--end-of-options", &format!("{}^{{commit}}", sha)])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// True when `root` points at a git repository (work tree with a .git dir).
pub fn is_git_repo(root: &Path) -> bool {
    crate::util::git::git_command()
        .arg("-C")
        .arg(root.to_str().unwrap_or("."))
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "true")
        .unwrap_or(false)
}

/// Get the current branch name, or empty string if detached HEAD.
/// Falls back to reading .git/HEAD directly for repos with no commits.
pub fn current_branch(root: &Path) -> String {
    // Try rev-parse first
    let output = crate::util::git::git_command()
        .arg("-C")
            .arg(root.to_str().unwrap_or("."))
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output();
    if let Ok(o) = output {
        if o.status.success() {
            let name = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if !name.is_empty() && name != "HEAD" {
                return name;
            }
        }
    }

    // Fallback: read .git/HEAD directly (handles no-commits case)
    let head_path = root.join(".git").join("HEAD");
    if let Ok(content) = std::fs::read_to_string(&head_path) {
        let content = content.trim();
        if let Some(rest) = content.strip_prefix("ref: refs/heads/") {
            return rest.trim().to_string();
        }
    }

    String::new()
}

/// Find all branch names in the repo.
pub fn list_branches(root: &Path) -> Vec<String> {
    let output = crate::util::git::git_command()
        .arg("-C")
            .arg(root.to_str().unwrap_or("."))
            .args(["branch", "--format=%(refname:short)"])
        .output();
    parse_lines(output)
}

/// Remap a missing SHA to a new SHA using patch-id matching.
///
/// Given an old commit's patch-id, search recent commits for one with the
/// same patch-id. Returns the new SHA if found.
pub fn remap_sha_by_patch_id(root: &Path, old_patch_id: &str, branch: &str) -> Option<String> {
    // Read recent commits and their patch-ids, looking for a match.
    let commits = read_commits(root, branch, None, DEFAULT_MAX_COMMITS).ok()?;
    for commit in commits {
        if commit.patch_id.as_deref() == Some(old_patch_id) {
            return Some(commit.sha);
        }
    }
    None
}

/// Remap a missing SHA using subject + author + date fallback.
pub fn remap_sha_by_metadata(
    root: &Path,
    subject: &str,
    author: &str,
    date: DateTime<Utc>,
    branch: &str,
) -> Option<String> {
    let commits = read_commits_with_options(
        root,
        branch,
        None,
        DEFAULT_MAX_COMMITS,
        ReadCommitsOptions {
            include_patch_id: false,
        },
    )
    .ok()?;
    // Allow 5-minute date tolerance for rebased commits.
    let tolerance = chrono::Duration::minutes(5);

    for commit in commits {
        if commit.subject == subject
            && commit.author == author
            && (commit.date - date).abs() <= tolerance
        {
            return Some(commit.sha);
        }
    }
    None
}

/// Get the diff for a commit (used for LLM input, with redaction applied
/// by the caller).
pub fn commit_diff(root: &Path, sha: &str) -> Result<String> {
    crate::util::git::validate_git_sha(sha)?;
    let output = crate::util::git::git_command()
        .args([
            "-C",
            root.to_str().unwrap_or("."),
            "diff",
            "--end-of-options",
            &format!("{0}^..{1}", sha, sha),
            "--",
        ])
        .output();
    Ok(match output {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).to_string(),
        _ => String::new(),
    })
}

/// Get the full commit message (subject + body) for a commit.
pub fn commit_message(root: &Path, sha: &str) -> Result<String> {
    crate::util::git::validate_git_sha(sha)?;
    let output = crate::util::git::git_command()
        .arg("-C")
        .arg(root.to_str().unwrap_or("."))
        .args(["log", "-1", "--format=%B", "--end-of-options", sha])
        .output();
    Ok(match output {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).to_string(),
        _ => String::new(),
    })
}

/// Get diff stats `(files_changed, additions, deletions)` for a single commit.
pub fn commit_stats(root: &Path, sha: &str) -> Result<(Vec<String>, u64, u64)> {
    crate::util::git::validate_git_sha(sha)?;
    let output = crate::util::git::git_command()
        .arg("-C")
        .arg(root)
        .args([
            "log",
            "-1",
            "--numstat",
            "--no-renames",
            "--format=",
            "--end-of-options",
            sha,
        ])
        .output()
        .context("failed to run git log --numstat")?;
    if !output.status.success() {
        return Ok((Vec::new(), 0, 0));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(parse_numstat(&text))
}

/// Collect all unique authors across a set of commits.
pub fn unique_authors(commits: &[RawCommit]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut authors = Vec::new();
    for c in commits {
        if seen.insert(c.author.clone()) {
            authors.push(c.author.clone());
        }
    }
    authors
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    fn tmp_repo() -> std::path::PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("bark_hist_git_{}_{}", std::process::id(), n));
        fs::create_dir_all(&dir).unwrap();
        let _ = crate::util::git::git_command()
            .args(["init", "-q", "--initial-branch=main"])
            .current_dir(&dir)
            .output();
        // Fallback for older git without --initial-branch support
        let _ = crate::util::git::git_command()
            .args(["branch", "-m", "main"])
            .current_dir(&dir)
            .output();
        let _ = crate::util::git::git_command()
            .args(["config", "user.email", "test@test.com"])
            .current_dir(&dir)
            .output();
        let _ = crate::util::git::git_command()
            .args(["config", "user.name", "Test"])
            .current_dir(&dir)
            .output();
        dir
    }

    fn commit_file(dir: &std::path::Path, name: &str, content: &str, msg: &str) -> String {
        fs::write(dir.join(name), content).unwrap();
        let _ = crate::util::git::git_command()
            .args(["add", name])
            .current_dir(dir)
            .output();
        let output = crate::util::git::git_command()
            .args(["commit", "-q", "-m", msg])
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(output.status.success());
        let sha_output = crate::util::git::git_command()
            .args(["rev-parse", "HEAD"])
            .current_dir(dir)
            .output()
            .unwrap();
        String::from_utf8_lossy(&sha_output.stdout).trim().to_string()
    }

    #[test]
    fn is_git_repo_detects_repos_and_plain_dirs() {
        let repo = tmp_repo();
        assert!(is_git_repo(&repo), "an initialized git repo is detected");

        // A plain directory is not a git repo.
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let plain = std::env::temp_dir().join(format!("bark_hist_plain_{}_{}", std::process::id(), n));
        fs::create_dir_all(&plain).unwrap();
        assert!(!is_git_repo(&plain), "plain dir is not a git repo");
        assert!(!is_git_repo(&std::env::temp_dir().join("definitely-missing-barkcli-tmp")), "missing dir is not a git repo");

        let _ = fs::remove_dir_all(&plain);
        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn read_commits_basic() {
        let dir = tmp_repo();
        commit_file(&dir, "a.rs", "fn a() {}", "feat: add a");
        commit_file(&dir, "b.rs", "fn b() {}", "feat: add b");
        commit_file(&dir, "c.rs", "fn c() {}", "fix: fix c");

        let commits = read_commits(&dir, "main", None, 100).unwrap();
        assert_eq!(commits.len(), 3);
        // Newest first
        assert_eq!(commits[0].subject, "fix: fix c");
        assert_eq!(commits[2].subject, "feat: add a");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_commits_since() {
        let dir = tmp_repo();
        let sha1 = commit_file(&dir, "a.rs", "fn a() {}", "first");
        commit_file(&dir, "b.rs", "fn b() {}", "second");

        let commits = read_commits(&dir, "main", Some(&sha1), 100).unwrap();
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].subject, "second");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_commits_empty_repo() {
        let dir = tmp_repo();
        let commits = read_commits(&dir, "main", None, 100).unwrap();
        assert!(commits.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_parse_shortstat() {
        let text = " 3 files changed, 10 insertions(+), 5 deletions(-)";
        let (add, del) = parse_shortstat(text);
        assert_eq!(add, 10);
        assert_eq!(del, 5);
    }

    #[test]
    fn test_parse_trailer_line() {
        assert_eq!(
            parse_trailer_line("Bark-Card: my-card"),
            Some(("Bark-Card".to_string(), "my-card".to_string()))
        );
        assert_eq!(
            parse_trailer_line("Signed-off-by: Test <test@test.com>"),
            Some(("Signed-off-by".to_string(), "Test <test@test.com>".to_string()))
        );
        assert_eq!(parse_trailer_line("not a trailer"), None);
        assert_eq!(parse_trailer_line(""), None);
    }

    #[test]
    fn commit_exists_works() {
        let dir = tmp_repo();
        let sha = commit_file(&dir, "a.rs", "fn a() {}", "test");
        assert!(commit_exists(&dir, &sha));
        assert!(!commit_exists(&dir, "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn current_branch_works() {
        let dir = tmp_repo();
        let branch = current_branch(&dir);
        assert_eq!(branch, "main");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn git_history_wrappers_reject_leading_hyphens() {
        let dir = tmp_repo();
        commit_file(&dir, "a.rs", "fn a() {}", "feat: init");

        for bad in ["--help", "--all"] {
            assert!(read_commits(&dir, bad, None, 10).is_err());
            assert!(read_commits(&dir, "main", Some(bad), 10).is_err());
            assert!(!commit_exists(&dir, bad));
            assert!(commit_diff(&dir, bad).is_err());
            assert!(commit_message(&dir, bad).is_err());
        }

        let _ = fs::remove_dir_all(&dir);
    }

    fn single_commit_patch_id(dir: &Path, sha: &str) -> Option<String> {
        use std::io::Write;
        let diff_out = crate::util::git::git_command()
            .arg("-C")
            .arg(dir)
            .args(["diff", &format!("{sha}^..{sha}")])
            .output()
            .ok()?;
        if !diff_out.status.success() {
            return None;
        }
        let mut child = crate::util::git::git_command()
            .arg("patch-id")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        if let Some(ref mut stdin) = child.stdin {
            let _ = stdin.write_all(&diff_out.stdout);
        }
        let out = child.wait_with_output().ok()?;
        if !out.status.success() {
            return None;
        }
        String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .next()
            .filter(|s| !s.is_empty())
            .map(String::from)
    }

    #[test]
    fn read_commits_respects_max_zero_and_caps() {
        let dir = tmp_repo();
        for i in 0..5 {
            commit_file(&dir, &format!("f{i}.rs"), &format!("fn f{i}() {{}}\n"), &format!("feat: c{i}"));
        }

        crate::util::git::reset_git_spawn_count();
        let zero = read_commits(&dir, "main", None, 0).unwrap();
        assert!(zero.is_empty());
        assert_eq!(
            crate::util::git::git_spawn_count(),
            0,
            "max=0 must return immediately without spawning git"
        );

        let capped = read_commits(&dir, "main", None, 2).unwrap();
        assert_eq!(capped.len(), 2);
        assert_eq!(capped[0].subject, "feat: c4");
        assert_eq!(capped[1].subject, "feat: c3");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_commits_parses_multiline_body_and_trailers() {
        let dir = tmp_repo();
        let msg = "Add parser support\n\nFirst paragraph line 1.\nFirst paragraph line 2.\n\nBark-Card: card-42\nSigned-off-by: Test User <test@test.com>";
        commit_file(&dir, "parser.rs", "pub fn parse() {}\n", msg);

        let commits = read_commits(&dir, "main", None, 10).unwrap();
        assert_eq!(commits.len(), 1);
        let c = &commits[0];
        assert_eq!(c.subject, "Add parser support");
        assert!(c.body.contains("First paragraph line 1."));
        assert!(c.body.contains("First paragraph line 2."));
        assert_eq!(
            c.trailers,
            vec![
                ("Bark-Card".to_string(), "card-42".to_string()),
                (
                    "Signed-off-by".to_string(),
                    "Test User <test@test.com>".to_string()
                ),
            ]
        );
        assert_eq!(c.files_changed, vec!["parser.rs".to_string()]);
        assert_eq!(c.additions, 1);
        assert_eq!(c.deletions, 0);
        assert!(!c.is_empty);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_commits_handles_merges_binaries_empty_and_patch_id_parity() {
        let dir = tmp_repo();
        let sha_root = commit_file(&dir, "base.rs", "fn base() {}\nline2\n", "feat: base");

        // Binary + text edit commit
        fs::write(dir.join("base.rs"), "fn base() { 1 }\n").unwrap();
        fs::write(dir.join("blob.bin"), [0u8, 1, 2, 3, 255, 0, 42]).unwrap();
        assert!(crate::util::git::git_command()
            .args(["add", "base.rs", "blob.bin"])
            .current_dir(&dir)
            .output()
            .unwrap()
            .status
            .success());
        assert!(crate::util::git::git_command()
            .args(["commit", "-q", "-m", "feat: binary and edit"])
            .current_dir(&dir)
            .output()
            .unwrap()
            .status
            .success());
        let sha_bin = String::from_utf8_lossy(
            &crate::util::git::git_command()
                .args(["rev-parse", "HEAD"])
                .current_dir(&dir)
                .output()
                .unwrap()
                .stdout,
        )
        .trim()
        .to_string();

        // Empty commit
        assert!(crate::util::git::git_command()
            .args(["commit", "-q", "--allow-empty", "-m", "chore: empty"])
            .current_dir(&dir)
            .output()
            .unwrap()
            .status
            .success());
        let sha_empty = String::from_utf8_lossy(
            &crate::util::git::git_command()
                .args(["rev-parse", "HEAD"])
                .current_dir(&dir)
                .output()
                .unwrap()
                .stdout,
        )
        .trim()
        .to_string();

        // Branch + merge commit
        assert!(crate::util::git::git_command()
            .args(["checkout", "-q", "-b", "feature"])
            .current_dir(&dir)
            .output()
            .unwrap()
            .status
            .success());
        let sha_feat = commit_file(&dir, "feat.rs", "fn feat() {}\n", "feat: branch work");

        assert!(crate::util::git::git_command()
            .args(["checkout", "-q", "main"])
            .current_dir(&dir)
            .output()
            .unwrap()
            .status
            .success());
        let sha_main = commit_file(&dir, "main.rs", "fn main_work() {}\n", "feat: main work");

        assert!(crate::util::git::git_command()
            .args(["merge", "-q", "--no-ff", "feature", "-m", "Merge feature"])
            .current_dir(&dir)
            .output()
            .unwrap()
            .status
            .success());
        let sha_merge = String::from_utf8_lossy(
            &crate::util::git::git_command()
                .args(["rev-parse", "HEAD"])
                .current_dir(&dir)
                .output()
                .unwrap()
                .stdout,
        )
        .trim()
        .to_string();

        let commits = read_commits(&dir, "main", None, 20).unwrap();
        assert_eq!(commits.len(), 6);

        let by_sha: HashMap<&str, &RawCommit> =
            commits.iter().map(|c| (c.sha.as_str(), c)).collect();

        // Merge commit: 2 parents, 0 additions, 0 deletions, no patch_id
        let merge_c = by_sha[sha_merge.as_str()];
        assert!(merge_c.is_merge);
        assert_eq!(merge_c.parents.len(), 2);
        assert_eq!(merge_c.additions, 0);
        assert_eq!(merge_c.deletions, 0);
        assert!(merge_c.patch_id.is_none());

        // Binary + text commit: both files recorded, text stats counted, binary treated as 0/0
        let bin_c = by_sha[sha_bin.as_str()];
        assert!(!bin_c.is_empty);
        assert!(bin_c.files_changed.contains(&"base.rs".to_string()));
        assert!(bin_c.files_changed.contains(&"blob.bin".to_string()));
        assert_eq!(bin_c.additions, 1);
        assert_eq!(bin_c.deletions, 2);
        assert_eq!(bin_c.patch_id, single_commit_patch_id(&dir, &sha_bin));

        // Empty commit
        let empty_c = by_sha[sha_empty.as_str()];
        assert!(empty_c.is_empty);
        assert!(empty_c.files_changed.is_empty());
        assert_eq!(empty_c.additions, 0);
        assert_eq!(empty_c.deletions, 0);
        assert!(empty_c.patch_id.is_none());

        // Patch-id parity on regular commits
        assert_eq!(
            by_sha[sha_feat.as_str()].patch_id,
            single_commit_patch_id(&dir, &sha_feat)
        );
        assert_eq!(
            by_sha[sha_main.as_str()].patch_id,
            single_commit_patch_id(&dir, &sha_main)
        );

        // Single-commit stats query parity
        let (stats_files, stats_add, stats_del) = commit_stats(&dir, &sha_bin).unwrap();
        assert_eq!(stats_files, bin_c.files_changed);
        assert_eq!(stats_add, bin_c.additions);
        assert_eq!(stats_del, bin_c.deletions);

        // Root commit stats
        let (root_files, root_add, root_del) = commit_stats(&dir, &sha_root).unwrap();
        assert_eq!(root_files, vec!["base.rs".to_string()]);
        assert_eq!(root_add, 2);
        assert_eq!(root_del, 0);

        // commit_stats rejects leading hyphens
        assert!(commit_stats(&dir, "--all").is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_commits_60_subprocess_count_and_latency_regression() {
        let dir = tmp_repo();
        for i in 0..75 {
            commit_file(
                &dir,
                &format!("file_{}.rs", i % 10),
                &format!("pub fn f_{i}() -> usize {{ {i} }}\n"),
                &format!("feat: commit {i}\n\nDetails for commit {i}."),
            );
        }

        // Full read_commits (with patch_id): must spawn at most 3 git subprocesses (1 log + 2 piped)
        crate::util::git::reset_git_spawn_count();
        let start = std::time::Instant::now();
        let commits = read_commits(&dir, "main", None, 60).unwrap();
        let elapsed_with_patch = start.elapsed();
        let spawns_with_patch = crate::util::git::git_spawn_count();

        assert_eq!(commits.len(), 60);
        assert_eq!(commits[0].subject, "feat: commit 74");
        assert_eq!(commits[59].subject, "feat: commit 15");
        assert!(
            commits.iter().all(|c| c.patch_id.is_some()),
            "all 60 non-merge commits should have patch_ids"
        );
        assert!(
            spawns_with_patch <= 3,
            "expected <= 3 git subprocesses for read_commits(60), got {spawns_with_patch} (was 1 + 5*60 = 301)"
        );

        // Skipping patch_id: must spawn exactly 1 git subprocess
        crate::util::git::reset_git_spawn_count();
        let start_no_patch = std::time::Instant::now();
        let commits_no_patch = read_commits_with_options(
            &dir,
            "main",
            None,
            60,
            ReadCommitsOptions {
                include_patch_id: false,
            },
        )
        .unwrap();
        let elapsed_no_patch = start_no_patch.elapsed();
        let spawns_no_patch = crate::util::git::git_spawn_count();

        assert_eq!(commits_no_patch.len(), 60);
        assert!(commits_no_patch.iter().all(|c| c.patch_id.is_none()));
        assert_eq!(
            spawns_no_patch, 1,
            "expected exactly 1 git subprocess when include_patch_id=false, got {spawns_no_patch}"
        );

        eprintln!(
            "read_commits(60): with_patch_id={spawns_with_patch} spawns in {elapsed_with_patch:?}; without_patch_id={spawns_no_patch} spawn in {elapsed_no_patch:?}"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
