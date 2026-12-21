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

fn check_no_control_or_whitespace(kind: &str, value: &str) -> anyhow::Result<()> {
    if value.is_empty() {
        anyhow::bail!("{kind} cannot be empty");
    }
    if value.chars().any(|c| c.is_ascii_control()) {
        anyhow::bail!("{kind} contains control characters");
    }
    if value.chars().any(|c| c.is_whitespace()) {
        anyhow::bail!("{kind} cannot contain whitespace");
    }
    if value.starts_with('-') {
        anyhow::bail!("{kind} cannot start with '-'");
    }
    Ok(())
}

/// Validate a git reference name (branch, tag, or ref expression such as `HEAD`,
/// `feature/auth`, `HEAD~1`). Rejects empty strings, ASCII control characters
/// (including null bytes), whitespace, and leading hyphens.
pub fn validate_git_ref(value: &str) -> anyhow::Result<()> {
    check_no_control_or_whitespace("git ref", value)
}

/// Validate a git commit SHA (short or full hexadecimal object ID, 4..=64 hex
/// characters). Rejects empty strings, ASCII control characters (including null
/// bytes), whitespace, leading hyphens, and non-hex characters.
pub fn validate_git_sha(value: &str) -> anyhow::Result<()> {
    check_no_control_or_whitespace("git commit SHA", value)?;
    if !(4..=64).contains(&value.len()) || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        anyhow::bail!("invalid git commit SHA '{value}'");
    }
    Ok(())
}

/// Validate a git revision range (e.g. `HEAD`, `main..HEAD`, `main...HEAD`,
/// `HEAD~1..feat`). Rejects empty strings, ASCII control characters (including
/// null bytes), whitespace, and leading hyphens on the range or either side.
pub fn validate_git_range(value: &str) -> anyhow::Result<()> {
    check_no_control_or_whitespace("git revision range", value)?;
    if let Some((left, right)) = value.split_once("...").or_else(|| value.split_once("..")) {
        if !left.is_empty() {
            validate_git_ref(left)?;
        }
        if !right.is_empty() {
            validate_git_ref(right)?;
        }
    }
    Ok(())
}

/// Validate a git clone source. Rejects empty strings, ASCII control characters
/// (including null bytes), and leading hyphens. Allows only explicit safe remote
/// schemes (`https://`, `http://`, `ssh://`, `git@`) or existing local directories.
pub fn validate_clone_source(value: &str) -> anyhow::Result<()> {
    if value.is_empty() {
        anyhow::bail!("clone source cannot be empty");
    }
    if value.chars().any(|c| c.is_ascii_control()) {
        anyhow::bail!("clone source contains control characters");
    }
    if value.starts_with('-') || value.trim_start().starts_with('-') {
        anyhow::bail!("clone source cannot start with '-'");
    }
    for prefix in ["https://", "http://", "ssh://", "git@"] {
        if let Some(rest) = value.strip_prefix(prefix) {
            if rest.is_empty() || rest.chars().any(|c| c.is_whitespace()) {
                anyhow::bail!("invalid clone source URL '{value}'");
            }
            return Ok(());
        }
    }
    if Path::new(value).is_dir() {
        return Ok(());
    }
    anyhow::bail!(
        "unsupported clone source '{value}': expected https://, http://, ssh://, git@, or an existing local directory"
    )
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

    #[test]
    fn validate_git_ref_accepts_valid_and_rejects_invalid() {
        for valid in ["main", "HEAD", "feature/auth", "v1.0.0", "HEAD~1", "abc1234"] {
            assert!(validate_git_ref(valid).is_ok(), "should accept {valid}");
        }
        for invalid in ["", "--all", "--help", "-n", "a\0b", "a\nb", "a\x1fb", "main --all"] {
            assert!(validate_git_ref(invalid).is_err(), "should reject {invalid:?}");
        }
    }

    #[test]
    fn validate_git_sha_accepts_valid_and_rejects_invalid() {
        for valid in [
            "deadbeef",
            "0123456789abcdef0123456789abcdef01234567",
            "ABCDEF12",
        ] {
            assert!(validate_git_sha(valid).is_ok(), "should accept {valid}");
        }
        for invalid in ["", "abc", "--all", "--help", "-1", "dead\0beef", "not-a-sha", "zzzz"] {
            assert!(validate_git_sha(invalid).is_err(), "should reject {invalid:?}");
        }
    }

    #[test]
    fn validate_git_range_accepts_valid_and_rejects_invalid() {
        for valid in ["HEAD", "main..HEAD", "main...HEAD", "HEAD~1..feat", "feature/a..feature/b"] {
            assert!(validate_git_range(valid).is_ok(), "should accept {valid}");
        }
        for invalid in [
            "",
            "--all",
            "--help",
            "--no-index",
            "main..--help",
            "main...--all",
            "main\0..HEAD",
            "main .. HEAD",
        ] {
            assert!(validate_git_range(invalid).is_err(), "should reject {invalid:?}");
        }
    }

    #[test]
    fn validate_clone_source_accepts_safe_schemes_and_local_dirs() {
        let dir = tmp_repo();
        for valid in [
            "https://github.com/org/repo.git",
            "http://example.com/repo.git",
            "ssh://git@github.com/org/repo.git",
            "git@github.com:org/repo.git",
            dir.to_str().unwrap(),
        ] {
            assert!(validate_clone_source(valid).is_ok(), "should accept {valid}");
        }
        for invalid in [
            "",
            "--help",
            "--all",
            "--upload-pack=evil",
            " -o",
            "ext::sh -c id",
            "file:///etc/passwd",
            "git://example.com/repo.git",
            "https://",
            "https://example.com/repo\0.git",
            "/definitely/nonexistent/barkcli/dir",
        ] {
            assert!(validate_clone_source(invalid).is_err(), "should reject {invalid:?}");
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
