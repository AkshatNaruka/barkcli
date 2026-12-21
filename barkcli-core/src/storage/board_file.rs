use anyhow::{Context, Result};
use std::path::PathBuf;

use crate::models::Board;
use crate::storage::board_dir::find_project_root;
use crate::util::path::{resolve_confined_path, validate_resource_id};

pub fn board_path(name: &str) -> Result<PathBuf> {
    validate_resource_id(name)?;
    let root = find_project_root()?;
    board_path_at(&root, name)
}

/// Resolve a board file path inside an explicit project root. Used by the
/// desktop server to mutate threads that live in a *different* checkout than
/// the one currently open.
pub fn board_path_at(root: &std::path::Path, name: &str) -> Result<PathBuf> {
    validate_resource_id(name)?;
    resolve_confined_path(root, &format!("{}.board", name))
}

/// Read a board that lives in an explicit project root.
pub fn read_board_at(root: &std::path::Path, name: &str) -> Result<Board> {
    let path = board_path_at(root, name)?;
    let content =
        std::fs::read_to_string(&path).context(format!("failed to read {}", path.display()))?;
    let board: Board =
        serde_yaml::from_str(&content).context(format!("failed to parse {}", path.display()))?;
    Ok(board)
}

/// Atomically read-modify-write a board inside an explicit project root.
pub fn update_board_at<F>(root: &std::path::Path, name: &str, f: F) -> Result<()>
where
    F: FnOnce(&mut Board) -> Result<()>,
{
    let path = board_path_at(root, name)?;
    crate::util::lock::with_lock(&path, || {
        let content = std::fs::read_to_string(&path)
            .context(format!("failed to read {}", path.display()))?;
        let mut board: Board = serde_yaml::from_str(&content)
            .context(format!("failed to parse {}", path.display()))?;

        f(&mut board)?;

        let content =
            serde_yaml::to_string(&board).context("failed to serialize board to YAML")?;
        let dir = path
            .parent()
            .context("board path has no parent directory")?;
        std::fs::create_dir_all(dir)
            .context(format!("failed to create directory {}", dir.display()))?;
        let temp_name = format!(".boardtmp.{}.{}", name, std::process::id());
        let temp_path = dir.join(&temp_name);
        std::fs::write(&temp_path, &content)
            .context(format!("failed to write temp file {}", temp_path.display()))?;
        std::fs::rename(&temp_path, &path).context(format!(
            "failed to rename {} -> {}",
            temp_path.display(),
            path.display()
        ))?;
        Ok(())
    })
}

pub fn board_dir() -> Result<PathBuf> {
    let root = find_project_root()?;
    Ok(root.join(".board"))
}

pub fn list_board_files() -> Result<Vec<String>> {
    let root = find_project_root()?;
    let mut boards = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("board") {
                if let Some(name) = path.file_stem().and_then(|s| s.to_str()) {
                    boards.push(name.to_string());
                }
            }
        }
    }
    boards.sort();
    Ok(boards)
}

pub fn read_board(name: &str) -> Result<Board> {
    let path = board_path(name)?;
    let content =
        std::fs::read_to_string(&path).context(format!("failed to read {}", path.display()))?;
    let board: Board =
        serde_yaml::from_str(&content).context(format!("failed to parse {}", path.display()))?;
    Ok(board)
}

/// Read board and return (board, file_content_hash) for conflict detection.
pub fn read_board_with_hash(name: &str) -> Result<(Board, String)> {
    let path = board_path(name)?;
    let content =
        std::fs::read_to_string(&path).context(format!("failed to read {}", path.display()))?;
    let board: Board =
        serde_yaml::from_str(&content).context(format!("failed to parse {}", path.display()))?;
    let hash = format!("{:x}", md5::compute(content.as_bytes()));
    Ok((board, hash))
}

/// Atomically write a board file using temp-file-then-rename.
/// This prevents data corruption from partial writes or crashes.
/// Uses advisory file lock to coordinate concurrent access (SPEC-001).
pub fn write_board(name: &str, board: &Board) -> Result<()> {
    let path = board_path(name)?;
    crate::util::lock::with_lock(&path, || {
        let content =
            serde_yaml::to_string(board).context("failed to serialize board to YAML")?;

        let dir = path
            .parent()
            .context("board path has no parent directory")?;

        std::fs::create_dir_all(dir)
            .context(format!("failed to create directory {}", dir.display()))?;

        let temp_name = format!(
            ".boardtmp.{}.{}",
            name,
            std::process::id()
        );
        let temp_path = dir.join(&temp_name);

        std::fs::write(&temp_path, &content)
            .context(format!("failed to write temp file {}", temp_path.display()))?;

        std::fs::rename(&temp_path, &path).context(format!(
            "failed to rename {} -> {}",
            temp_path.display(),
            path.display()
        ))?;

        Ok(())
    })
}

/// Write board only if the file hasn't changed since `expected_hash`.
/// Returns Ok(true) on success, Ok(false) if conflict detected, Err on I/O failure.
pub fn write_board_if_unchanged(
    name: &str,
    board: &Board,
    expected_hash: &str,
) -> Result<bool> {
    // Re-read to check if file changed
    let (_, current_hash) = read_board_with_hash(name)?;
    if current_hash != *expected_hash {
        return Ok(false); // Conflict: file changed since we read it
    }
    write_board(name, board)?;
    Ok(true)
}

pub fn board_exists(name: &str) -> bool {
    board_path(name).is_ok_and(|p| p.exists())
}

/// Atomically read-modify-write a board under a file lock (SPEC-001).
/// The closure is executed while holding an exclusive lock, preventing lost updates.
pub fn update_board<F>(name: &str, f: F) -> Result<()>
where
    F: FnOnce(&mut Board) -> Result<()>,
{
    let path = board_path(name)?;
    crate::util::lock::with_lock(&path, || {
        // Read inside lock
        let content = std::fs::read_to_string(&path)
            .context(format!("failed to read {}", path.display()))?;
        let mut board: Board = serde_yaml::from_str(&content)
            .context(format!("failed to parse {}", path.display()))?;

        f(&mut board)?;

        let content =
            serde_yaml::to_string(&board).context("failed to serialize board to YAML")?;

        let dir = path
            .parent()
            .context("board path has no parent directory")?;
        std::fs::create_dir_all(dir)
            .context(format!("failed to create directory {}", dir.display()))?;

        let temp_name = format!(".boardtmp.{}.{}", name, std::process::id());
        let temp_path = dir.join(&temp_name);
        std::fs::write(&temp_path, &content)
            .context(format!("failed to write temp file {}", temp_path.display()))?;
        std::fs::rename(&temp_path, &path).context(format!(
            "failed to rename {} -> {}",
            temp_path.display(),
            path.display()
        ))?;

        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_path_and_board_path_at_reject_traversal_and_unsafe_names() {
        let dir = std::env::temp_dir().join(format!(
            "bark_board_path_{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        assert!(board_path_at(&dir, "dev").is_ok());
        assert!(board_path_at(&dir, "my-board_v1.2").is_ok());

        for bad in [
            "",
            "../outside",
            "../../etc/passwd",
            "/etc/passwd",
            "a/b",
            "a\\b",
            "..\\outside",
            ".hidden",
            "trailing.",
            "bad\0name",
        ] {
            assert!(
                board_path_at(&dir, bad).is_err(),
                "board_path_at should reject {:?}",
                bad
            );
            assert!(
                board_path(bad).is_err(),
                "board_path should reject {:?}",
                bad
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn board_path_at_rejects_symlink_escape() {
        use std::os::unix::fs::symlink;

        let parent = std::env::temp_dir().join(format!(
            "bark_board_sym_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let root = parent.join("workspace");
        let outside = parent.join("outside.board");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&outside, "title: secret\n").unwrap();
        symlink(&outside, root.join("escape.board")).unwrap();

        assert!(board_path_at(&root, "escape").is_err());

        let _ = std::fs::remove_dir_all(&parent);
    }
}
