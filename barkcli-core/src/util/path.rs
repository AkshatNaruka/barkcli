//! Shared identifier validation and canonical path confinement helpers.
//!
//! Every storage path builder, MCP file-path tool, and HTTP route uses these
//! helpers so untrusted callers cannot traverse outside the project workspace
//! or `.board/` via `../`, Windows separators, null bytes, absolute paths, or
//! symlinks.

use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};

/// Default maximum length for validated resource identifiers (boards, runs,
/// sessions, merge trains, bundles).
pub const DEFAULT_MAX_RESOURCE_ID_LEN: usize = 128;

/// Validate a resource identifier using the default length cap (128 chars).
///
/// Allows ASCII letters, digits, `.`, `_`, and `-`. Rejects empty strings,
/// overlong strings, null bytes, `..`, `/`, `\`, and leading or trailing dots.
pub fn validate_resource_id(id: &str) -> Result<&str> {
    validate_resource_id_with_max_len(id, DEFAULT_MAX_RESOURCE_ID_LEN)
}

/// Validate a resource identifier with an explicit maximum length.
pub fn validate_resource_id_with_max_len(id: &str, max_len: usize) -> Result<&str> {
    if id.is_empty() {
        bail!("invalid resource id: must not be empty");
    }
    if id.len() > max_len {
        bail!(
            "invalid resource id: too long ({} chars, max {})",
            id.len(),
            max_len
        );
    }
    if id.contains('\0') {
        bail!("invalid resource id: null bytes are not allowed");
    }
    if id.contains("..") || id.contains('/') || id.contains('\\') {
        bail!(
            "invalid resource id '{}': path traversal sequences and path separators are not allowed",
            id
        );
    }
    if id.starts_with('.') || id.ends_with('.') {
        bail!(
            "invalid resource id '{}': leading or trailing dots are not allowed",
            id
        );
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
    {
        bail!(
            "invalid resource id '{}': only ASCII letters, digits, '.', '_' and '-' are allowed",
            id
        );
    }
    Ok(id)
}

/// Resolve a relative path strictly inside `base_dir`.
///
/// Rejects empty paths, null bytes, Windows `\` separators, Windows drive
/// prefixes, absolute paths, and `..` / root / prefix components. Canonicalizes
/// `base_dir` and the resolved target (or nearest existing ancestor when
/// creating new files), rejecting both live and dangling symlinks that escape
/// `base_dir`.
pub fn resolve_confined_path(base_dir: &Path, rel_path: &str) -> Result<PathBuf> {
    if rel_path.contains('\0') {
        bail!("invalid path: null bytes are not allowed");
    }
    let trimmed = rel_path.trim();
    if trimmed.is_empty() {
        bail!("invalid path: must not be empty");
    }
    if trimmed.contains('\\') {
        bail!("invalid path '{}': Windows path separators are not allowed", trimmed);
    }
    if has_windows_drive_prefix(trimmed) {
        bail!("invalid path '{}': absolute paths are not allowed", trimmed);
    }

    let rel = Path::new(trimmed);
    if rel.is_absolute() {
        bail!("invalid path '{}': absolute paths are not allowed", trimmed);
    }

    let mut clean_rel = PathBuf::new();
    for component in rel.components() {
        match component {
            Component::Normal(part) => clean_rel.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!(
                    "invalid path '{}': path traversal outside base directory is not allowed",
                    trimmed
                );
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
        bail!(
            "invalid path '{}': resolved path escapes base directory",
            trimmed
        );
    }
    Ok(resolved)
}

fn has_windows_drive_prefix(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Canonicalize `path` if it exists, or canonicalize its nearest existing
/// ancestor (checking `symlink_metadata` so dangling symlinks are detected and
/// rejected rather than bypassed).
fn canonicalize_or_nearest_ancestor(path: &Path) -> Result<PathBuf> {
    let mut current = path;
    let mut tail = Vec::new();

    loop {
        match fs::symlink_metadata(current) {
            Ok(meta) => {
                let mut resolved = fs::canonicalize(current).map_err(|err| {
                    if meta.file_type().is_symlink() {
                        anyhow!(
                            "symlink '{}' cannot be resolved within base directory: {}",
                            current.display(),
                            err
                        )
                    } else {
                        anyhow!(
                            "failed to canonicalize '{}': {}",
                            current.display(),
                            err
                        )
                    }
                })?;
                for part in tail.into_iter().rev() {
                    resolved.push(part);
                }
                return Ok(resolved);
            }
            Err(_) => {
                let Some(name) = current.file_name() else {
                    bail!("path '{}' has no accessible ancestor", path.display());
                };
                tail.push(name.to_os_string());
                let Some(parent) = current.parent() else {
                    bail!("path '{}' has no accessible ancestor", path.display());
                };
                if parent.as_os_str().is_empty() {
                    let cwd = std::env::current_dir()
                        .context("failed to determine current directory")?;
                    let mut resolved = fs::canonicalize(&cwd)?;
                    for part in tail.into_iter().rev() {
                        resolved.push(part);
                    }
                    return Ok(resolved);
                }
                current = parent;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_resource_id_accepts_valid_identifiers() {
        for valid in [
            "main",
            "dev",
            "my-board_v1",
            "a.b-c",
            "run_550e8400-e29b-41d4-a716-446655440000",
            "sess-550e8400-e29b-41d4-a716-446655440000",
            "train_1234abcd",
            "feature-auth-unsorted",
            "v1.2.3",
        ] {
            assert_eq!(validate_resource_id(valid).unwrap(), valid);
        }
        let max_default = "a".repeat(DEFAULT_MAX_RESOURCE_ID_LEN);
        assert!(validate_resource_id(&max_default).is_ok());
        assert!(validate_resource_id_with_max_len(&"x".repeat(64), 64).is_ok());
    }

    #[test]
    fn validate_resource_id_rejects_unsafe_inputs() {
        let too_long_default = "a".repeat(DEFAULT_MAX_RESOURCE_ID_LEN + 1);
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
            "foo..bar",
            "null\0byte",
            "with space",
            "with:colon",
            too_long_default.as_str(),
        ] {
            assert!(
                validate_resource_id(invalid).is_err(),
                "expected validate_resource_id({invalid:?}) to fail"
            );
        }
        assert!(validate_resource_id_with_max_len(&"x".repeat(65), 64).is_err());
    }

    #[test]
    fn resolve_confined_path_accepts_in_base_paths() {
        let root = std::env::temp_dir().join(format!("bark_path_ok_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("src")).unwrap();
        let file = root.join("src").join("lib.rs");
        fs::write(&file, "fn main() {}\n").unwrap();

        let resolved = resolve_confined_path(&root, "src/lib.rs").unwrap();
        assert_eq!(resolved, fs::canonicalize(&file).unwrap());

        // Non-existent file inside base_dir is allowed for creation.
        let created = resolve_confined_path(&root, "src/new_file.rs").unwrap();
        assert!(created.starts_with(fs::canonicalize(&root).unwrap()));
        assert!(created.ends_with("src/new_file.rs"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_confined_path_rejects_traversal_and_absolute_paths() {
        let root = std::env::temp_dir().join(format!("bark_path_bad_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();

        for bad in [
            "",
            "   ",
            "../outside.rs",
            "src/../../outside.rs",
            "/etc/passwd",
            "C:\\Windows\\System32",
            "C:foo",
            "src\\lib.rs",
            "..\\outside.rs",
            "foo\0bar.rs",
        ] {
            assert!(
                resolve_confined_path(&root, bad).is_err(),
                "expected resolve_confined_path({bad:?}) to fail"
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_confined_path_rejects_symlink_escapes() {
        use std::os::unix::fs::symlink;

        let parent =
            std::env::temp_dir().join(format!("bark_path_sym_{}", uuid::Uuid::new_v4()));
        let workspace = parent.join("workspace");
        fs::create_dir_all(&workspace).unwrap();

        let outside_file = parent.join("outside_canary.rs");
        fs::write(&outside_file, "SECRET").unwrap();

        let escape_link = workspace.join("escape.rs");
        symlink(&outside_file, &escape_link).unwrap();
        assert!(resolve_confined_path(&workspace, "escape.rs").is_err());

        // Dangling symlink pointing outside must also be rejected.
        let dangling_link = workspace.join("dangling.rs");
        symlink(parent.join("does_not_exist.rs"), &dangling_link).unwrap();
        assert!(resolve_confined_path(&workspace, "dangling.rs").is_err());

        // Symlink inside workspace pointing to another file inside workspace is allowed.
        let inside_file = workspace.join("inside.rs");
        fs::write(&inside_file, "OK").unwrap();
        let inside_link = workspace.join("inside_link.rs");
        symlink(&inside_file, &inside_link).unwrap();
        assert_eq!(
            resolve_confined_path(&workspace, "inside_link.rs").unwrap(),
            fs::canonicalize(&inside_file).unwrap()
        );

        let _ = fs::remove_dir_all(&parent);
    }
}
