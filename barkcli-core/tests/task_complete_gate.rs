//! Agent queue: completing a task through MCP must pass the test gate
//! (launch Waves 1-3). Separate test binary: it changes the process CWD.

use std::path::Path;

use barkcli_core::agent::queue::{create_task, TaskQueue, TaskStatus};
use barkcli_core::mcp::McpServer;

fn git(root: &Path, args: &[&str]) {
    let out = std::process::Command::new("git").args(args).current_dir(root).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

fn project() -> (std::path::PathBuf, std::path::PathBuf, String) {
    let root = std::env::temp_dir().join(format!("bark-taskgate-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join(".board/tasks")).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "user.email", "t@t"]);
    git(&root, &["config", "user.name", "t"]);
    std::fs::write(root.join("README.md"), "x\n").unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "init"]);
    let tasks = root.join(".board/tasks/tasks.json");
    let mut queue = TaskQueue::new();
    let task = create_task("card-1", "Add retries", "", vec![], vec![], "medium");
    let id = task.id.clone();
    queue.add(task);
    queue.claim(&id, "agent-a", None, 30).unwrap();
    queue.start(&id).unwrap();
    queue.save(&tasks).unwrap();
    (root, tasks, id)
}

#[test]
fn mcp_task_complete_refuses_failing_gate() {
    let (root, tasks, id) = project();
    let orig = std::env::current_dir().unwrap();
    std::env::set_current_dir(&root).unwrap();
    let mut server = McpServer::new();

    let err = server
        .call_tool("task_complete", serde_json::json!({ "board": "tasks", "task_id": id, "command": "exit 1" }))
        .unwrap_err()
        .to_string();
    assert!(err.contains("gate failed"), "{err}");
    let status = TaskQueue::load(&tasks).unwrap().get(&id).unwrap().status.clone();
    assert_ne!(status, TaskStatus::Completed, "a failing gate leaves the task open");

    let ok = server
        .call_tool("task_complete", serde_json::json!({ "board": "tasks", "task_id": id, "command": "true" }))
        .unwrap();
    assert_eq!(ok["completed"], true, "{ok}");
    assert_eq!(TaskQueue::load(&tasks).unwrap().get(&id).unwrap().status, TaskStatus::Completed);

    std::env::set_current_dir(orig).unwrap();
    let _ = std::fs::remove_dir_all(root);
}
