//! Install skills from any git repo into `.board/skills/`.
//!
//! `barkcli skills install <source>` — shallow-clones the source (or reuses
//! a local path as-is), picks up `**/*.md` skills, copies them into the
//! project, and upserts `skills.lock` with the pinned revision + hash.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};

use super::lock::{file_sha256, now_iso, load, save, LockEntry};
use super::loader::parse_skill;
use super::registry::SkillSource;

/// Turn a user-typed ref into a `git`-cloneable source: full URLs pass
/// through; an existing local directory stays local; `owner/repo` becomes a
/// GitHub URL.
pub fn resolve_source(r: &str) -> String {
    if r.starts_with("http://") || r.starts_with("https://") || r.starts_with("ssh://") || r.starts_with("git@") {
        let trimmed = r.trim_end_matches('/');
        return if trimmed.ends_with(".git") {
            trimmed.to_string()
        } else {
            format!("{}.git", trimmed)
        };
    }
    if Path::new(r).is_dir() {
        return r.trim_end_matches('/').to_string();
    }
    if git_repo_shorthand(r) {
        return format!("https://github.com/{}.git", r);
    }
    r.to_string()
}

/// `owner/repo` — exactly one slash, no scheme, no local path markers.
fn git_repo_shorthand(r: &str) -> bool {
    let mut parts = r.split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(owner), Some(repo), None) => {
            !owner.is_empty()
                && !repo.is_empty()
                && !owner.starts_with('-')
                && !repo.starts_with('-')
                && !owner.chars().any(|c| c.is_ascii_control() || c.is_whitespace())
                && !repo.chars().any(|c| c.is_ascii_control() || c.is_whitespace())
                && !owner.contains('.')
                && !repo.ends_with(".md")
        }
        _ => false,
    }
}

pub struct InstallResult {
    pub source: String,
    pub rev: String,
    pub installed: Vec<String>, // skill ids
    pub updated: Vec<String>,   // ids whose content changed
}

fn is_remote_git_url(source: &str) -> bool {
    source.starts_with("http://")
        || source.starts_with("https://")
        || source.starts_with("ssh://")
        || source.starts_with("git@")
}

/// Install skills from `repo_ref`. With `dir`, only skills under that
/// path in the source repo are considered.
///
/// This entry point is intended for trusted local CLI invocations where a user
/// may point to a local skill repository anywhere on disk. Untrusted/HTTP
/// callers MUST use [`install_from_source_confined`].
pub fn install_from_source(repo_ref: &str, dir: Option<&str>) -> Result<InstallResult> {
    install_from_source_inner(repo_ref, dir, false)
}

/// Install skills from `repo_ref`, confining any local filesystem source path
/// to the canonical active project root. Remote git URLs (`https://`,
/// `http://`, `ssh://`, `git@`) and `owner/repo` shorthand continue to work.
pub fn install_from_source_confined(repo_ref: &str, dir: Option<&str>) -> Result<InstallResult> {
    install_from_source_inner(repo_ref, dir, true)
}

fn resolve_skills_roots(local: PathBuf, dir: Option<&str>) -> Result<(PathBuf, PathBuf)> {
    // Canonicalize `local` so it matches `safe_join`'s canonicalized output
    // (e.g. `/var/...` vs `/private/var/...` on macOS) when computing
    // `file.strip_prefix(&local)` for `LockEntry::origin_path`.
    let local = std::fs::canonicalize(&local).unwrap_or(local);
    let skills_root = if let Some(sub) = dir {
        crate::repo::safe_join(&local, sub, true)
            .map_err(|_| anyhow!("skill directory is outside the allowed source directory"))?
    } else {
        local.clone()
    };
    if !skills_root.is_dir() {
        anyhow::bail!("skill directory not found in source");
    }
    Ok((local, skills_root))
}

fn install_from_source_inner(
    repo_ref: &str,
    dir: Option<&str>,
    confine_local: bool,
) -> Result<InstallResult> {
    let source = resolve_source(repo_ref);
    let local = prepare_local_copy(&source, confine_local)?;
    let (local, skills_root) = resolve_skills_roots(local, dir)?;
    let rev = head_rev(&local).unwrap_or_else(|_| "local".into());

    let dest_dir = crate::storage::board_dir::find_board_dir()?.join("skills");
    std::fs::create_dir_all(&dest_dir)?;

    let mut files: Vec<PathBuf> = Vec::new();
    collect_md(&skills_root, 0, &mut files);
    files.sort();
    if files.is_empty() {
        anyhow::bail!("no skill markdown files found in source");
    }

    let previous = load()?;
    let mut lock = previous.clone();
    let mut res = InstallResult {
        source: source.clone(),
        rev,
        installed: Vec::new(),
        updated: Vec::new(),
    };

    for file in files {
        let stem = file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("skill")
            .to_string();
        if stem.to_lowercase().starts_with("readme") {
            continue;
        }
        let content = std::fs::read_to_string(&file).context("reading skill file")?;
        let parsed = parse_skill(
            &content,
            &file.file_name().unwrap().to_string_lossy(),
            SkillSource::Project,
        );
        // parse_skill already falls back to the file stem for the id.
        if parsed.id.is_empty()
            || parsed.id.contains('/')
            || parsed.id.contains('\\')
            || parsed.id.contains("..")
        {
            continue;
        }
        let id = parsed.id;
        let dest = dest_dir.join(format!("{}.md", id));
        if !dest.starts_with(&dest_dir) {
            continue;
        }
        let sha_before = if dest.exists() { file_sha256(&dest).ok() } else { None };
        std::fs::write(&dest, &content)?;
        let sha_after = file_sha256(&dest)?;

        match sha_before {
            None => res.installed.push(id.clone()),
            Some(before) if before != sha_after => res.updated.push(id.clone()),
            _ => {} // unchanged, but still recorded under the new rev
        }
        lock.upsert(LockEntry {
            id: id.clone(),
            source: source.clone(),
            rev: res.rev.clone(),
            origin_path: file
                .strip_prefix(&local)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| id.clone()),
            sha256: sha_after,
            installed_at: now_iso(),
            author: None,
            license: None,
            upstream_url: None,
            installed_via: Some("git".into()),
        });
    }

    save(&lock)?;
    res.installed.sort();
    res.updated.sort();
    Ok(res)
}

/// A shallow clone for remote sources; a local directory (confined to the
/// canonical project root when `confine_local` is true) for local paths.
/// Returns the local directory holding the skills.
fn prepare_local_copy(source: &str, confine_local: bool) -> Result<PathBuf> {
    crate::util::git::validate_clone_source(source)?;
    if !is_remote_git_url(source) {
        if confine_local {
            let project_root = crate::storage::board_dir::find_project_root()
                .context("project root is not accessible")?;
            let confined = crate::repo::confine_path_in_root(&project_root, source, true)
                .map_err(|_| anyhow!("local skill source path is outside the allowed workspace"))?;
            if !confined.is_dir() {
                anyhow::bail!("local skill source path is not a directory");
            }
            return Ok(confined);
        }
        let local_path = Path::new(source);
        if local_path.is_dir() {
            return Ok(local_path.to_path_buf());
        }
    }
    let tmp = std::env::temp_dir().join(format!(
        "bark_skill_install_{}",
        uuid::Uuid::new_v4()
    ));
    let out = crate::util::git::git_command()
        .args([
            "clone",
            "--depth",
            "1",
            "--",
            source,
            tmp.to_string_lossy().as_ref(),
        ])
        .output()
        .map_err(|e| anyhow!("git clone failed: {}", e))?;
    if !out.status.success() {
        return Err(anyhow!(
            "git clone failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(tmp)
}

fn head_rev(dir: &Path) -> Result<String> {
    let out = crate::util::git::git_command()
        .args(["rev-parse", "HEAD"])
        .current_dir(dir)
        .output()?;
    if !out.status.success() {
        anyhow::bail!("rev-parse failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Install a remote skill from skills.sh into `.board/skills/<id>.md` with license and author attribution.
pub fn install_remote_skill(remote: &super::skills_sh::RemoteSkill) -> Result<InstallResult> {
    let dest_dir = crate::storage::board_dir::find_board_dir()?.join("skills");
    std::fs::create_dir_all(&dest_dir)?;

    let dest = dest_dir.join(format!("{}.md", remote.id));
    let sha_before = if dest.exists() { file_sha256(&dest).ok() } else { None };
    std::fs::write(&dest, &remote.content)?;
    let sha_after = file_sha256(&dest)?;

    let mut res = InstallResult {
        source: remote.upstream_url.clone(),
        rev: "skills.sh".into(),
        installed: Vec::new(),
        updated: Vec::new(),
    };

    match sha_before {
        None => res.installed.push(remote.id.clone()),
        Some(before) if before != sha_after => res.updated.push(remote.id.clone()),
        _ => {}
    }

    let previous = load().unwrap_or_default();
    let mut lock = previous;
    lock.upsert(LockEntry {
        id: remote.id.clone(),
        source: remote.repository.clone(),
        rev: "latest".into(),
        origin_path: format!("{}/SKILL.md", remote.id),
        sha256: sha_after,
        installed_at: now_iso(),
        author: Some(remote.author.clone()),
        license: Some(remote.license.clone()),
        upstream_url: Some(remote.upstream_url.clone()),
        installed_via: Some("skills.sh".into()),
    });
    save(&lock)?;

    // Enable by default
    super::manage::set_enabled(&remote.id, true).ok();

    Ok(res)
}

fn collect_md(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        if entry.file_type().map(|ft| ft.is_symlink()).unwrap_or(true) {
            continue;
        }
        let p = entry.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name == ".git" || name == ".board" {
            continue;
        }
        if p.is_dir() {
            collect_md(&p, depth + 1, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("md") {
            out.push(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_github_shorthand() {
        assert_eq!(
            resolve_source("AkshatNaruka/barkcli-skills"),
            "https://github.com/AkshatNaruka/barkcli-skills.git"
        );
        assert_eq!(
            resolve_source("AkshatNaruka/barkcli-skills"),
            "https://github.com/AkshatNaruka/barkcli-skills.git"
        );
        assert_eq!(
            resolve_source("https://github.com/a/b"),
            "https://github.com/a/b.git"
        );
        assert_eq!(resolve_source("git@github.com:a/b.git"), "git@github.com:a/b.git");
    }

    #[test]
    fn resolve_local_dir_wins() {
        let dir = std::env::temp_dir().join(format!("bark_resolve_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(resolve_source(dir.to_str().unwrap()), dir.to_str().unwrap().trim_end_matches('/'));
    }

    #[test]
    fn prepare_local_copy_rejects_leading_hyphen_and_unsupported_schemes() {
        for bad in ["--help", "--all", "--upload-pack=evil", "ext::sh -c id", "file:///etc/passwd"] {
            for confine in [false, true] {
                let err = prepare_local_copy(bad, confine).unwrap_err().to_string();
                assert!(
                    !err.starts_with("git clone failed"),
                    "expected validation error before spawning git for {bad:?} (confine={confine}), got: {err}"
                );
            }
        }
    }

    #[test]
    fn resolve_source_does_not_rewrite_leading_hyphen_shorthand() {
        assert_eq!(resolve_source("-owner/repo"), "-owner/repo");
        assert!(prepare_local_copy(&resolve_source("-owner/repo"), true).is_err());
        assert!(prepare_local_copy(&resolve_source("-owner/repo"), false).is_err());
    }

    #[test]
    fn prepare_local_copy_rejects_external_local_directory_when_confined() {
        let outside = std::env::temp_dir().join(format!(
            "bark_skill_ext_{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("sample.md"), "# Secret\nSAMPLE_MARKER_TEXT\n").unwrap();

        let err = prepare_local_copy(outside.to_str().unwrap(), true).unwrap_err().to_string();
        assert!(
            err.contains("outside the allowed workspace") || err.contains("project root"),
            "expected confinement error for external dir, got: {err}"
        );
        let _ = std::fs::remove_dir_all(outside);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_skills_roots_preserves_origin_path_through_symlink_prefix() {
        let base = std::env::temp_dir().join(format!(
            "bark_skill_symlink_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let real_repo = base.join("real_repo");
        let link_repo = base.join("link_repo");
        std::fs::create_dir_all(real_repo.join("skills")).unwrap();
        std::fs::write(real_repo.join("skills/oauth.md"), "# OAuth\n").unwrap();
        std::os::unix::fs::symlink(&real_repo, &link_repo).unwrap();

        let (local, skills_root) =
            resolve_skills_roots(link_repo.clone(), Some("skills")).unwrap();
        let mut files = Vec::new();
        collect_md(&skills_root, 0, &mut files);
        files.sort();
        assert_eq!(files.len(), 1);
        let rel = files[0]
            .strip_prefix(&local)
            .expect("canonicalized local root must be a prefix of collected skill file")
            .to_string_lossy()
            .replace('\\', "/");
        assert_eq!(rel, "skills/oauth.md");

        let _ = std::fs::remove_dir_all(base);
    }
}
