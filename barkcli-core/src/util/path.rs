//! Shared identifier validation and workspace path confinement helpers.
//!
//! Every storage path builder, MCP file-path tool, and HTTP route handler should
//! route caller-supplied identifiers and relative paths through this module so
//! directory traversal (`../`, `\`, absolute paths, null bytes) and symlink
//! escapes are blocked regardless of entry point.

use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};

/// Default maximum length for validated resource identifiers (board names,
/// run IDs, train IDs, session IDs, bundle IDs).
pub const MAX_RESOURCE_ID_LEN: usize = 128;

/// Validate a caller-supplied resource identifier (board name, run ID, session
/// ID, merge train ID, bundle ID, etc.).
///
/// Rejects empty strings, strings longer than [`MAX_RESOURCE_ID_LEN`], null
/// bytes, path separators (`/` or `\`), `..`, leading or trailing dots, and
/// any character outside `[A-Za-z0-9._-]`.
pub fn validate_resource_id(id: &str) -> Result<&str> {
    validate_resource_id_with_limit(id, "resource id", MAX_RESOURCE_ID_LEN)
}

/// Validate a caller-supplied resource identifier with a custom label and
/// maximum length.
pub fn validate_resource_id_with_limit<'a>(
    id: &'a str,
    kind: &str,
    max_len: usize,
) -> Result<&'a str> {
    if id.is_empty() {
        bail!("{kind} is empty");
    }
    if id.len() > max_len {
        bail!("{kind} too long (max {max_len} chars)");
    }
    if id.contains('\0') {
        bail!("invalid {kind}: null bytes are not allowed");
    }
    if id.contains("..")
        || id.starts_with('.')
        || id.ends_with('.')
        || id.contains('/')
        || id.contains('\\')
    {
        bail!(
            "invalid {kind} '{id}': path traversal sequences, path separators, and leading/trailing dots are not allowed"
        );
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        bail!(
            "invalid {kind} '{id}': only letters, digits, '.', '_' and '-' allowed"
        );
    }
    Ok(id)
}

/// Canonicalize `path` if it exists, or canonicalize its nearest existing
/// ancestor and re-attach the non-existent tail components.
///
/// Dangling symlinks are explicitly rejected rather than skipped as
/// non-existent so a dangling symlink inside a confined directory cannot be
/// used to create or access a file outside the directory.
fn canonicalize_or_nearest_ancestor(path: &Path) -> Result<PathBuf> {
    if path.exists() {
        return fs::canonicalize(path)
            .with_context(|| format!("failed to canonicalize {}", path.display()));
    }
    let mut existing = path;
    let mut tail = Vec::new();
    while !existing.exists() {
        // If `symlink_metadata` succeeds while `exists()` is false, this is a
        // dangling symlink. Reject it instead of walking past it.
        if fs::symlink_metadata(existing).is_ok() {
            bail!(
                "path '{}' traverses a dangling or unresolvable symlink",
                path.display()
            );
        }
        let Some(name) = existing.file_name() else {
            bail!("path '{}' has no existing ancestor", path.display());
        };
        tail.push(name.to_os_string());
        let Some(parent) = existing.parent() else {
            bail!("path '{}' has no existing ancestor", path.display());
        };
        existing = parent;
    }
    let mut resolved = fs::canonicalize(existing)
        .with_context(|| format!("failed to canonicalize {}", existing.display()))?;
    for part in tail.into_iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

/// Resolve `rel_path` strictly within `base_dir`.
///
/// Rejects empty strings, null bytes, Windows backslash separators (`\`),
/// absolute paths, and any `Component::ParentDir`, `Component::RootDir`, or
/// `Component::Prefix`. Canonicalizes `base_dir` and the resolved target (or
/// its nearest existing ancestor when creating new files) and verifies that the
/// resulting path starts with the canonical `base_dir` so symlinks cannot
/// escape confinement.
pub fn resolve_confined_path(base_dir: &Path, rel_path: &str) -> Result<PathBuf> {
    if rel_path.is_empty() {
        bail!("relative path is empty");
    }
    if rel_path.contains('\0') {
        bail!("invalid path: null bytes are not allowed");
    }
    if rel_path.contains('\\') {
        bail!("invalid path '{rel_path}': backslash separators are not allowed");
    }

    let rel = Path::new(rel_path);
    if rel.is_absolute() {
        bail!("invalid path '{rel_path}': absolute paths are not allowed");
    }

    let mut clean_rel = PathBuf::new();
    for component in rel.components() {
        match component {
            Component::Normal(part) => clean_rel.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("invalid path '{rel_path}': path escapes base directory");
            }
        }
    }

    let canonical_base = canonicalize_or_nearest_ancestor(base_dir)
        .with_context(|| format!("base directory '{}' is not accessible", base_dir.display()))?;
    let candidate = if clean_rel.as_os_str().is_empty() {
        canonical_base.clone()
    } else {
        canonical_base.join(&clean_rel)
    };
    let resolved = canonicalize_or_nearest_ancestor(&candidate)?;

    if !resolved.starts_with(&canonical_base) {
        return Err(anyhow!(
            "path '{}' escapes base directory '{}'",
            rel_path,
            canonical_base.display()
        ));
    }

    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(prefix: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("{prefix}_{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn validate_resource_id_accepts_valid_identifiers() {
        for valid in [
            "dev",
            "main",
            "my-board_v1",
            "a.b-c",
            "run_550e8400-e29b-41d4-a716-446655440000",
            "train-1234abcd",
            "sess-abcdef12",
            "main-unsorted",
            "v1.2.3-rc1",
        ] {
            assert_eq!(validate_resource_id(valid).unwrap(), valid);
        }
        let max_len = "x".repeat(MAX_RESOURCE_ID_LEN);
        assert!(validate_resource_id(&max_len).is_ok());
    }

    #[test]
    fn validate_resource_id_rejects_traversal_and_unsafe_chars() {
        let too_long = "x".repeat(MAX_RESOURCE_ID_LEN + 1);
        for invalid in [
            "",
            ".",
            "..",
            "../outside",
            "../../etc/passwd",
            "/etc/passwd",
            "a/b",
            "a\\b",
            "..\\outside",
            ".hidden",
            "trailing.",
            "a..b",
            "x\0y",
            "dev board",
            "dev:board",
            too_long.as_str(),
        ] {
            assert!(
                validate_resource_id(invalid).is_err(),
                "expected validate_resource_id to reject {:?}",
                invalid
            );
        }
    }

    #[test]
    fn resolve_confined_path_allows_in_workspace_paths() {
        let base = temp_dir("bark_confine_ok");
        let sub = base.join("src");
        fs::create_dir_all(&sub).unwrap();
        let existing_file = sub.join("lib.rs");
        fs::write(&existing_file, "fn main() {}").unwrap();

        let resolved_existing = resolve_confined_path(&base, "src/lib.rs").unwrap();
        assert_eq!(resolved_existing, fs::canonicalize(&existing_file).unwrap());

        let resolved_new = resolve_confined_path(&base, "src/new_file.rs").unwrap();
        assert_eq!(
            resolved_new,
            fs::canonicalize(&sub).unwrap().join("new_file.rs")
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn resolve_confined_path_rejects_traversal_absolute_and_windows_separators() {
        let base = temp_dir("bark_confine_bad");
        for bad in [
            "",
            "../outside.rs",
            "sub/../../outside.rs",
            "/etc/passwd",
            "a\\b.rs",
            "..\\outside.rs",
            "foo\0bar.rs",
        ] {
            assert!(
                resolve_confined_path(&base, bad).is_err(),
                "expected resolve_confined_path to reject {:?}",
                bad
            );
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_confined_path_rejects_symlink_escapes() {
        use std::os::unix::fs::symlink;

        let parent = temp_dir("bark_confine_sym");
        let base = parent.join("workspace");
        let outside = parent.join("outside.txt");
        let dangling_outside = parent.join("dangling_outside.txt");
        fs::create_dir_all(&base).unwrap();
        fs::write(&outside, "secret").unwrap();

        symlink(&outside, base.join("escape.txt")).unwrap();
        symlink(&dangling_outside, base.join("dangling.txt")).unwrap();
        symlink(&parent, base.join("escape_dir")).unwrap();

        assert!(resolve_confined_path(&base, "escape.txt").is_err());
        assert!(resolve_confined_path(&base, "dangling.txt").is_err());
        assert!(resolve_confined_path(&base, "escape_dir/outside.txt").is_err());
        assert!(resolve_confined_path(&base, "escape_dir/new_file.txt").is_err());

        let _ = fs::remove_dir_all(&parent);
    }
}
