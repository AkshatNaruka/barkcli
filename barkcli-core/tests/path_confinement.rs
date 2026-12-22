//! Integration tests verifying identifier validation and canonical path
//! confinement across all `barkcli-core` storage path builders.

use std::fs;
use std::path::PathBuf;

use barkcli_core::agent::session::{session_path, session_path_in};
use barkcli_core::history::store::{bundle_path, bundle_path_in};
use barkcli_core::runtime::merge_train::{train_path, train_path_in};
use barkcli_core::runtime::store::RuntimeStore;
use barkcli_core::storage::board_file::{board_path, board_path_at};
use barkcli_core::util::path::{resolve_confined_path, validate_resource_id};

fn make_temp_project(label: &str) -> (PathBuf, PathBuf) {
    let parent = std::env::temp_dir().join(format!(
        "bark_confinement_{}_{}",
        label,
        uuid::Uuid::new_v4().simple()
    ));
    let workspace = parent.join("workspace");
    fs::create_dir_all(workspace.join(".board")).unwrap();
    (parent, workspace)
}

const INVALID_IDS: &[&str] = &[
    "",
    ".",
    "..",
    "../outside_canary",
    "../../etc/passwd",
    "/etc/passwd",
    "sub/dir",
    "sub\\dir",
    "..\\outside_canary",
    ".hidden",
    "trailing.",
    "a..b",
    "null\0byte",
    "has space",
];

#[test]
fn board_path_at_and_board_path_enforce_confinement() {
    let (parent, workspace) = make_temp_project("board");
    let canonical_ws = fs::canonicalize(&workspace).unwrap();

    // Valid board names succeed.
    for valid in ["main", "dev", "my-board_v1.2", "sprint-42"] {
        let p = board_path_at(&workspace, valid).unwrap();
        assert!(p.starts_with(&canonical_ws));
        assert!(p.ends_with(format!("{valid}.board")));
    }

    // Invalid IDs are rejected.
    for bad in INVALID_IDS {
        assert!(
            board_path_at(&workspace, bad).is_err(),
            "board_path_at should reject {bad:?}"
        );
    }

    // Symlink escape inside workspace is rejected.
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = parent.join("outside_canary.board");
        fs::write(&outside, "columns: []\ncards: []\n").unwrap();
        symlink(&outside, workspace.join("escape.board")).unwrap();
        assert!(
            board_path_at(&workspace, "escape").is_err(),
            "board_path_at should reject symlink escaping workspace"
        );
    }

    // Also test CWD-based `board_path` in this isolated test process.
    let orig_cwd = std::env::current_dir().unwrap();
    std::env::set_current_dir(&workspace).unwrap();
    let ok = board_path("main").unwrap();
    assert!(ok.starts_with(&canonical_ws));
    for bad in ["../outside_canary", "/etc/passwd", "..\\outside_canary"] {
        assert!(board_path(bad).is_err(), "board_path should reject {bad:?}");
    }

    // Also test CWD-based `train_path`, `session_path`, `bundle_path`.
    let board_dir = workspace.join(".board");
    let canonical_board_dir = fs::canonicalize(&board_dir).unwrap();

    let tp = train_path("train_1234abcd").unwrap();
    assert!(tp.starts_with(canonical_board_dir.join("merge-trains")));
    let sp = session_path("sess-550e8400-e29b-41d4-a716-446655440000").unwrap();
    assert!(sp.starts_with(canonical_board_dir.join("sessions")));
    let bp = bundle_path("feature-auth-unsorted").unwrap();
    assert!(bp.starts_with(canonical_board_dir.join("bundles")));

    for bad in ["../outside", "/etc/passwd", "..\\outside"] {
        assert!(train_path(bad).is_err(), "train_path should reject {bad:?}");
        assert!(
            session_path(bad).is_err(),
            "session_path should reject {bad:?}"
        );
        assert!(
            bundle_path(bad).is_err(),
            "bundle_path should reject {bad:?}"
        );
    }

    std::env::set_current_dir(orig_cwd).unwrap();
    let _ = fs::remove_dir_all(&parent);
}

#[test]
fn runtime_store_paths_enforce_confinement() {
    let (parent, workspace) = make_temp_project("runtime");
    let board_dir = workspace.join(".board");
    let store = RuntimeStore::new(&board_dir);
    let canonical_runs = fs::canonicalize(store.runs_dir()).unwrap();

    let valid_id = "run_550e8400-e29b-41d4-a716-446655440000";
    assert!(store.run_path(valid_id).unwrap().starts_with(&canonical_runs));
    assert!(store
        .raw_log_path(valid_id)
        .unwrap()
        .starts_with(&canonical_runs));
    assert!(store
        .gate_log_path(valid_id)
        .unwrap()
        .starts_with(&canonical_runs));

    for bad in INVALID_IDS {
        assert!(
            store.run_path(bad).is_err(),
            "run_path should reject {bad:?}"
        );
        assert!(
            store.raw_log_path(bad).is_err(),
            "raw_log_path should reject {bad:?}"
        );
        assert!(
            store.gate_log_path(bad).is_err(),
            "gate_log_path should reject {bad:?}"
        );
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside_json = parent.join("outside.json");
        fs::write(&outside_json, "{}").unwrap();
        symlink(&outside_json, store.runs_dir().join("symrun.json")).unwrap();
        assert!(
            store.run_path("symrun").is_err(),
            "run_path should reject symlink escape"
        );

        let outside_dir = parent.join("outside_dir");
        fs::create_dir_all(&outside_dir).unwrap();
        symlink(&outside_dir, store.runs_dir().join("symdir")).unwrap();
        assert!(
            store.raw_log_path("symdir").is_err(),
            "raw_log_path should reject symlink escape"
        );
    }

    let _ = fs::remove_dir_all(&parent);
}

#[test]
fn train_session_bundle_paths_reject_traversal_and_symlinks() {
    let (parent, workspace) = make_temp_project("storage");
    let board_dir = workspace.join(".board");
    let trains_dir = board_dir.join("merge-trains");
    let sessions_dir = board_dir.join("sessions");
    let bundles_dir = board_dir.join("bundles");
    fs::create_dir_all(&trains_dir).unwrap();
    fs::create_dir_all(&sessions_dir).unwrap();
    fs::create_dir_all(&bundles_dir).unwrap();

    for bad in INVALID_IDS {
        assert!(train_path_in(&board_dir, bad).is_err());
        assert!(session_path_in(&sessions_dir, bad).is_err());
        assert!(bundle_path_in(&bundles_dir, bad).is_err());
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = parent.join("outside_secret");
        fs::write(&outside, "secret").unwrap();

        symlink(&outside, trains_dir.join("escape.json")).unwrap();
        assert!(train_path_in(&board_dir, "escape").is_err());

        symlink(&outside, sessions_dir.join("escape.json")).unwrap();
        assert!(session_path_in(&sessions_dir, "escape").is_err());

        symlink(&outside, bundles_dir.join("escape.yaml")).unwrap();
        assert!(bundle_path_in(&bundles_dir, "escape").is_err());
    }

    // Confirm helpers preserve valid IDs including dots, underscores, hyphens.
    assert!(validate_resource_id("release-v1.2_rc1").is_ok());
    assert!(resolve_confined_path(&workspace, ".board/runs").is_ok());

    let _ = fs::remove_dir_all(&parent);
}
