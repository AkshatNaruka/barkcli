//! Git subprocess constructor for the native runtime.
//!
//! Mirrors `barkcli-core::util::git::git_command` without adding a core
//! dependency to this crate. Repo-redirecting variables inherited from a
//! desktop/agent shell must never change which repository a command sees.

use std::process::Command;

const REDIRECTED_GIT_ENV: &[&str] = &[
    "GIT_INDEX_FILE",
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
];

pub fn git_command() -> Command {
    let mut command = Command::new("git");
    for key in REDIRECTED_GIT_ENV {
        command.env_remove(key);
    }
    command
}
