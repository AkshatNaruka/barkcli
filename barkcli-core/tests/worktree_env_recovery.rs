//! Regression: an inherited `GIT_INDEX_FILE` from the desktop/agent shell used
//! to make `git worktree add` fail with `.git/index: Not a directory`, which
//! stopped a prompt before any agent could run. Also covers orphaned worktree
//! directories left behind by a crashed setup.

use std::path::PathBuf;
use std::process::Command;

use barkcli_core::agent::worktree::acquire_worktree;
use barkcli_core::util::git::git_command;

fn temp_repo() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "bark-wt-env-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&root).unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["config", "user.email", "test@example.com"],
        vec!["config", "user.name", "Test"],
    ] {
        let status = Command::new("git").args(args).current_dir(&root).status().unwrap();
        assert!(status.success());
    }
    std::fs::write(root.join("README"), "init\n").unwrap();
    for args in [vec!["add", "README"], vec!["commit", "-q", "-m", "init"]] {
        let status = Command::new("git").args(args).current_dir(&root).status().unwrap();
        assert!(status.success());
    }
    root
}

#[test]
fn inherited_git_index_file_and_orphan_directory_do_not_block_worktree() {
    let root = temp_repo();
    let previous_dir = std::env::current_dir().unwrap();
    let previous_project = std::env::var("BARKCLI_PROJECT").ok();
    let previous_index = std::env::var("GIT_INDEX_FILE").ok();

    std::env::set_current_dir(&root).unwrap();
    std::env::set_var("BARKCLI_PROJECT", &root);
    // Exactly what the running Bark.app process inherited.
    std::env::set_var("GIT_INDEX_FILE", ".git/index");

    // A crashed setup left a plain directory where the worktree should go.
    let orphan = root.join(".board").join("worktrees").join("stale");
    std::fs::create_dir_all(&orphan).unwrap();
    std::fs::write(orphan.join("junk.txt"), "leftover").unwrap();

    let worktree = acquire_worktree("stale").expect("worktree acquisition must survive inherited git env");
    assert!(worktree.join("README").exists());
    assert_eq!(
        git_command()
            .args(["branch", "--show-current"])
            .current_dir(&worktree)
            .output()
            .unwrap()
            .stdout
            .iter()
            .map(|b| *b as char)
            .collect::<String>()
            .trim(),
        "bark/stale"
    );

    // The inherited variable alone breaks plain git in a linked worktree;
    // our sanitized helper is what makes the run possible.
    let raw = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&worktree)
        .output()
        .unwrap();
    assert!(!raw.status.success());

    match previous_index {
        Some(value) => std::env::set_var("GIT_INDEX_FILE", value),
        None => std::env::remove_var("GIT_INDEX_FILE"),
    }
    match previous_project {
        Some(value) => std::env::set_var("BARKCLI_PROJECT", value),
        None => std::env::remove_var("BARKCLI_PROJECT"),
    }
    std::env::set_current_dir(previous_dir).unwrap();
    std::fs::remove_dir_all(root).ok();
}
