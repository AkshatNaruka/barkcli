use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub const BOARD_DIR_NAME: &str = ".board";

pub fn find_board_dir_opt() -> Result<Option<PathBuf>> {
    // Prefer a `.board` discovered by walking up from the current working
    // directory. This keeps tests and in-project invocations anchored to the
    // tree they are actually running in, even when BARKCLI_PROJECT is set by
    // an outer harness (bark daemon, CI). Fall back to the env var only when
    // no board is reachable from CWD.
    let cwd = std::env::current_dir().context("failed to get current directory")?;
    let mut current: Option<&Path> = Some(cwd.as_path());
    while let Some(dir) = current {
        let candidate = dir.join(BOARD_DIR_NAME);
        if candidate.is_dir() {
            return Ok(Some(candidate));
        }
        current = dir.parent();
    }
    if let Ok(project) = std::env::var("BARKCLI_PROJECT") {
        let p = PathBuf::from(project);
        let candidate = p.join(BOARD_DIR_NAME);
        if candidate.is_dir() {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

pub fn find_board_dir() -> Result<PathBuf> {
    find_board_dir_opt()?.context("fatal: not a board project (run `barkcli init`)")
}

pub fn ensure_board_dir() -> Result<PathBuf> {
    match find_board_dir_opt()? {
        Some(path) => Ok(path),
        None => {
            let path = std::env::current_dir().context("failed to get current directory")?.join(BOARD_DIR_NAME);
            std::fs::create_dir_all(&path).context("failed to create .board directory")?;
            std::fs::create_dir_all(path.join("boards")).ok();
            std::fs::create_dir_all(path.join("metadata")).ok();
            std::fs::create_dir_all(path.join("history")).ok();
            std::fs::create_dir_all(path.join("locks")).ok();
            Ok(path)
        }
    }
}

pub fn find_project_root() -> Result<PathBuf> {
    // Prefer a board discovered from CWD (see find_board_dir_opt) so that
    // in-project and test runs stay anchored to their own tree even when
    // BARKCLI_PROJECT is set by an outer harness. Fall back to the env var
    // only when no board is reachable from CWD.
    if let Ok(board_dir) = find_board_dir() {
        if let Some(parent) = board_dir.parent() {
            return Ok(parent.to_path_buf());
        }
    }
    if let Ok(project) = std::env::var("BARKCLI_PROJECT") {
        let p = PathBuf::from(project);
        if p.is_dir() {
            return Ok(p);
        }
    }
    let board_dir = find_board_dir()?;
    board_dir
        .parent()
        .map(|p| p.to_path_buf())
        .context("fatal: .board is at filesystem root")
}
