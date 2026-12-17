use std::path::Path;
use std::process::Command;

/// Git environment variables that redirect a subprocess away from the repo we
/// are operating on. They are inherited from the desktop app / agent shell in
/// real deployments — notably `GIT_INDEX_FILE=.git/index` — and break
/// `git worktree add` in linked worktrees where `.git` is a *file*, producing
/// `fatal: .git/index: index file open failed: Not a directory`.
///
/// Every git subprocess in barkcli goes through this constructor. Keep the
/// list here, never in individual call sites.
pub const REDIRECTED_GIT_ENV: &[&str] = &[
    "GIT_INDEX_FILE",
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
];

#[cfg(test)]
thread_local! {
    static GIT_SPAWN_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub fn reset_git_spawn_count() {
    GIT_SPAWN_COUNT.with(|c| c.set(0));
}

#[cfg(test)]
pub fn git_spawn_count() -> usize {
    GIT_SPAWN_COUNT.with(|c| c.get())
}

/// Build a git command with repo-redirecting environment variables removed.
pub fn git_command() -> Command {
    #[cfg(test)]
    GIT_SPAWN_COUNT.with(|c| c.set(c.get() + 1));

    let mut command = Command::new("git");
    for key in REDIRECTED_GIT_ENV {
        command.env_remove(key);
    }
    command
}

/// Minimal git helpers for context syncing. All failures degrade gracefully —
/// a non-git repo simply yields empty results.

pub fn is_repo(root: &Path) -> bool {
    crate::util::git::git_command()
        .arg("-C")
        .arg(root)
        .arg("rev-parse")
        .arg("--git-dir")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn current_commit(root: &Path) -> Option<String> {
    crate::util::git::git_command()
        .args(["-C", root.to_str()?, "rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Files changed in the last commit (HEAD vs HEAD~1). Empty if no commits yet.
pub fn last_commit_files(root: &Path) -> Vec<String> {
    let output = crate::util::git::git_command()
        .args(["-C", root.to_str().unwrap_or("."), "diff", "--name-only", "HEAD~1", "HEAD"])
        .output();
    parse_lines(output)
}

/// Files with uncommitted changes (working tree + staged).
pub fn dirty_files(root: &Path) -> Vec<String> {
    let output = crate::util::git::git_command()
        .args(["-C", root.to_str().unwrap_or("."), "status", "--porcelain"])
        .output();
    let mut files = Vec::new();
    if let Ok(o) = output {
        if o.status.success() {
            for line in String::from_utf8_lossy(&o.stdout).lines() {
                let line = line.trim();
                if line.len() > 3 {
                    // `XY path` or `XY "path"` — strip quotes
                    let path = line[3..].trim_matches('"');
                    if !path.is_empty() {
                        files.push(path.to_string());
                    }
                }
            }
        }
    }
    files
}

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

/// Run git in `root` and return trimmed stdout; non-zero exit is an error
/// carrying the arguments and stderr. The one shared helper (M4b).
pub fn git_out(root: &Path, args: &[&str]) -> anyhow::Result<String> {
    let out = crate::util::git::git_command()
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|e| anyhow::anyhow!("git {} failed to start: {e}", args.join(" ")))?;
    if !out.status.success() {
        anyhow::bail!("git {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn git_out_returns_trimmed_stdout() {
        let dir = tmp_repo();
        let out = git_out(&dir, &["rev-parse", "--is-inside-work-tree"]).unwrap();
        assert_eq!(out, "true");
    }

    #[test]
    fn git_out_error_includes_args_and_stderr() {
        let dir = tmp_repo(); // fresh repo: HEAD does not exist yet
        let err = git_out(&dir, &["rev-parse", "HEAD"]).unwrap_err().to_string();
        assert!(err.starts_with("git rev-parse HEAD failed:"), "{err}");
        assert!(err.len() > "git rev-parse HEAD failed:".len(), "stderr included: {err}");
    }

    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    fn tmp_repo() -> std::path::PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("bark_core_git_{}_{}", std::process::id(), n));
        fs::create_dir_all(&dir).unwrap();
        let _ = crate::util::git::git_command().args(["init", "-q"]).current_dir(&dir).output();
        dir
    }

    #[test]
    fn not_a_repo() {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("bark_core_git_{}_{}", std::process::id(), n));
        fs::create_dir_all(&dir).unwrap();
        assert!(!is_repo(&dir));
        assert!(current_commit(&dir).is_none());
        assert!(last_commit_files(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dirty_files_detected() {
        let dir = tmp_repo();
        fs::write(dir.join("a.rs"), "fn a() {}").unwrap();
        let dirty = dirty_files(&dir);
        assert!(dirty.iter().any(|f| f == "a.rs"));
        let _ = fs::remove_dir_all(&dir);
    }
}
