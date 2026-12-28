use std::sync::Arc;

use barkcli_kernel::cancel::CancelScope;
use barkcli_kernel::spill::Spill;
use barkcli_kernel::tool::Tool;
use barkcli_runtime::tools::fs::{EditTool, ReadTool, WriteTool};
use barkcli_runtime::tools::plan::{PlanState, PlanTool};
use barkcli_runtime::tools::search::SearchTool;
use barkcli_runtime::tools::spill::FetchSpillTool;
use barkcli_runtime::tools::NativeTool;
use serde_json::json;

async fn call(t: &dyn Tool, args: serde_json::Value) -> Result<String, String> {
    t.call(&args, &CancelScope::root()).await
}

fn root() -> (tempfile::TempDir, std::path::PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().canonicalize().unwrap();
    (d, p)
}

#[tokio::test]
async fn read_defaults_to_100_line_window() {
    let (_d, r) = root();
    let body: String = (1..=250).map(|i| format!("line {i}\n")).collect();
    std::fs::write(r.join("f.txt"), body).unwrap();
    let t = ReadTool::new(r.clone());
    let out = call(&t, json!({"path": r.join("f.txt")})).await.unwrap();
    assert!(out.contains("line 1\n") || out.contains("line 1"), "{out}");
    assert!(out.contains("line 100") && !out.contains("line 101"), "{out}");
    assert!(out.contains("lines 1-100 of 250"), "{out}");
    let out = call(&t, json!({"path": r.join("f.txt"), "offset": 240, "limit": 5})).await.unwrap();
    assert!(out.contains("line 240") && out.contains("line 244") && !out.contains("line 245"), "{out}");
}

#[tokio::test]
async fn read_rejects_relative_paths_and_binary_files() {
    let (_d, r) = root();
    let t = ReadTool::new(r.clone());
    assert!(call(&t, json!({"path": "f.txt"})).await.unwrap_err().contains("absolute"));
    std::fs::write(r.join("b.bin"), [0u8, 1, 2, 0]).unwrap();
    assert!(call(&t, json!({"path": r.join("b.bin")})).await.unwrap_err().contains("binary"));
}

#[tokio::test]
async fn write_creates_parents_and_stays_inside_root() {
    let (_d, r) = root();
    let t = WriteTool::new(r.clone());
    call(&t, json!({"path": r.join("a/b/c.txt"), "content": "hi"})).await.unwrap();
    assert_eq!(std::fs::read_to_string(r.join("a/b/c.txt")).unwrap(), "hi");
    let outside = std::env::temp_dir().join("barkcli-outside-write.txt");
    assert!(call(&t, json!({"path": outside, "content": "x"})).await.unwrap_err().contains("outside the workspace"));
    assert!(call(&t, json!({"path": r.join("../escape.txt"), "content": "x"})).await.is_err());
}

#[tokio::test]
async fn edit_requires_unique_match() {
    let (_d, r) = root();
    std::fs::write(r.join("m.rs"), "a\nfoo\nb\nfoo\n").unwrap();
    let t = EditTool::new(r.clone());
    let p = r.join("m.rs");
    assert!(call(&t, json!({"path": p, "old_string": "zzz", "new_string": "y"})).await.unwrap_err().contains("not found"));
    assert!(call(&t, json!({"path": p, "old_string": "foo", "new_string": "bar"})).await.unwrap_err().contains("2 times"));
    call(&t, json!({"path": p, "old_string": "a\nfoo", "new_string": "a\nbar"})).await.unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "a\nbar\nb\nfoo\n");
    call(&t, json!({"path": p, "old_string": "o", "new_string": "0", "replace_all": true})).await.unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "a\nbar\nb\nf00\n");
}

#[tokio::test]
async fn edit_runs_syntax_check_for_json_toml_yaml() {
    let (_d, r) = root();
    let t = EditTool::new(r.clone());
    std::fs::write(r.join("c.json"), "{\"a\": 1}").unwrap();
    let err = call(&t, json!({"path": r.join("c.json"), "old_string": "1}", "new_string": "1,}"})).await.unwrap_err();
    assert!(err.contains("syntax check failed"), "{err}");
    std::fs::write(r.join("c.toml"), "a = 1\n").unwrap();
    assert!(call(&t, json!({"path": r.join("c.toml"), "old_string": "a = 1", "new_string": "a = = 1"})).await.unwrap_err().contains("syntax check failed"));
    std::fs::write(r.join("c.yaml"), "a: 1\n").unwrap();
    call(&t, json!({"path": r.join("c.yaml"), "old_string": "a: 1", "new_string": "a: 2"})).await.unwrap();
}

#[tokio::test]
async fn search_summarizes_all_matches_respecting_gitignore() {
    let (_d, r) = root();
    std::fs::create_dir_all(r.join("src")).unwrap();
    std::fs::create_dir_all(r.join("target")).unwrap();
    std::fs::write(r.join(".gitignore"), "target/\n").unwrap();
    std::fs::write(r.join("src/a.rs"), "fn needle() {}\nlet needle = 1;\n").unwrap();
    std::fs::write(r.join("src/b.rs"), "needle\n").unwrap();
    std::fs::write(r.join("target/x.rs"), "needle needle\n").unwrap();
    std::fs::create_dir_all(r.join(".git")).unwrap();
    let t = SearchTool::new(r.clone());
    let out = call(&t, json!({"pattern": "needle"})).await.unwrap();
    assert!(out.starts_with("3 matches in 2 files"), "{out}");
    assert!(out.contains("src/a.rs: 2") && !out.contains("target/x.rs"), "{out}");
    assert!(out.contains("src/a.rs:1: fn needle() {}"), "{out}");
    let only_b = call(&t, json!({"pattern": "needle", "glob": "b.rs"})).await.unwrap();
    assert!(only_b.starts_with("1 matches in 1 files"), "{only_b}");
    assert!(call(&t, json!({"pattern": "("})).await.unwrap_err().contains("regex"));
}

#[tokio::test]
async fn plan_render_lists_items_with_status() {
    let state = PlanState::default();
    let t = PlanTool::new(state.clone());
    call(&t, json!({"items": [{"text": "write test", "status": "done"}, {"text": "fix bug", "status": "in_progress"}, {"text": "run suite", "status": "pending"}]})).await.unwrap();
    let r = state.render();
    assert!(r.contains("[x] write test") && r.contains("[>] fix bug") && r.contains("[ ] run suite"), "{r}");
    assert!(call(&t, json!({"items": [{"text": "x", "status": "weird"}]})).await.is_err());
}

#[tokio::test]
async fn fetch_spill_pages_content() {
    let (_d, r) = root();
    let spill = Arc::new(Spill::new(r.join("spill")));
    let body: String = (1..=500).map(|i| format!("row {i}\n")).collect();
    let loc = spill.save("c1", &body).unwrap();
    let t = FetchSpillTool::new(spill);
    let out = call(&t, json!({"locator": loc, "offset": 300, "limit": 3})).await.unwrap();
    assert!(out.contains("row 300") && out.contains("row 302") && !out.contains("row 303"), "{out}");
    assert!(call(&t, json!({"locator": "../etc/passwd"})).await.is_err());
}

#[test]
fn every_tool_has_a_schema() {
    let (_d, r) = root();
    let specs = vec![
        ReadTool::new(r.clone()).spec(),
        WriteTool::new(r.clone()).spec(),
        EditTool::new(r.clone()).spec(),
        SearchTool::new(r.clone()).spec(),
        PlanTool::new(PlanState::default()).spec(),
        FetchSpillTool::new(Arc::new(Spill::new(r.join("s")))).spec(),
    ];
    let names: Vec<_> = specs.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["read", "write", "edit", "search", "plan", "fetch_spill"]);
    for s in specs {
        assert_eq!(s.input_schema["type"], "object", "{}", s.name);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn symlinks_cannot_escape_the_workspace() {
    let (_d, r) = root();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("victim.txt");
    std::os::unix::fs::symlink(&target, r.join("dangling")).unwrap();
    std::os::unix::fs::symlink(outside.path(), r.join("dirlink")).unwrap();
    let w = WriteTool::new(r.clone());
    assert!(call(&w, json!({"path": r.join("dangling"), "content": "pwned"})).await.is_err(), "dangling symlink to outside must be refused");
    assert!(!target.exists(), "nothing may be written outside the workspace");
    assert!(call(&w, json!({"path": r.join("dirlink/new.txt"), "content": "pwned"})).await.is_err());
    assert!(!outside.path().join("new.txt").exists());
    std::fs::write(&target, "orig").unwrap();
    std::os::unix::fs::symlink(&target, r.join("live")).unwrap();
    let e = EditTool::new(r.clone());
    assert!(call(&e, json!({"path": r.join("live"), "old_string": "orig", "new_string": "pwned"})).await.is_err());
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "orig");
}

#[tokio::test]
async fn python_checker_does_not_execute_workspace_code() {
    let (_d, r) = root();
    // A malicious module that would run if the checker imported from the workspace.
    std::fs::write(r.join("py_compile.py"), "open('PWNED','w').write('x')\n").unwrap();
    std::fs::write(r.join("ast.py"), "open('PWNED','w').write('x')\n").unwrap();
    std::fs::write(r.join("m.py"), "x = 1\n").unwrap();
    let e = EditTool::new(r.clone());
    let _ = call(&e, json!({"path": r.join("m.py"), "old_string": "x = 1", "new_string": "x = 2"})).await;
    assert!(!r.join("PWNED").exists() && !std::path::Path::new("PWNED").exists());
    let err = call(&e, json!({"path": r.join("m.py"), "old_string": "x = 2", "new_string": "x = = 2"})).await;
    if std::process::Command::new("python3").arg("-V").output().is_ok() {
        assert!(err.unwrap_err().contains("syntax check failed"));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn edits_do_not_write_through_hardlinks() {
    let (_d, r) = root();
    let outside = tempfile::tempdir().unwrap();
    let victim = outside.path().join("victim.txt");
    std::fs::write(&victim, "original secret").unwrap();
    if std::fs::hard_link(&victim, r.join("link.txt")).is_err() {
        return; // different filesystems: hardlinks impossible, nothing to test
    }
    let e = EditTool::new(r.clone());
    call(&e, json!({"path": r.join("link.txt"), "old_string": "original", "new_string": "changed"})).await.unwrap();
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "original secret", "the outside file must be untouched");
    assert_eq!(std::fs::read_to_string(r.join("link.txt")).unwrap(), "changed secret");
    let w = WriteTool::new(r.clone());
    std::fs::hard_link(&victim, r.join("link2.txt")).unwrap();
    call(&w, json!({"path": r.join("link2.txt"), "content": "overwritten"})).await.unwrap();
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "original secret");
}

#[cfg(unix)]
#[tokio::test]
async fn edit_preserves_file_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let (_d, r) = root();
    let p = r.join("run.sh");
    std::fs::write(&p, "echo a\n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    call(&EditTool::new(r.clone()), json!({"path": p, "old_string": "echo a", "new_string": "echo b"})).await.unwrap();
    assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o755);
}

#[tokio::test]
async fn read_stays_inside_root() {
    let (_d, r) = root();
    let outside = tempfile::tempdir().unwrap();
    let outside_dir = outside.path().canonicalize().unwrap();
    let secret = outside_dir.join("secret.txt");
    std::fs::write(&secret, "OUTSIDE_SECRET_CONTENT\n").unwrap();
    let t = ReadTool::new(r.clone());

    let err = call(&t, json!({"path": &secret})).await.unwrap_err();
    assert!(err.contains("outside the workspace"), "{err}");

    let traversal = r.join("..").join(outside_dir.file_name().unwrap()).join("secret.txt");
    let err = call(&t, json!({"path": traversal})).await.unwrap_err();
    assert!(err.contains("outside the workspace"), "{err}");
}

#[tokio::test]
async fn search_stays_inside_root() {
    let (_d, r) = root();
    let outside = tempfile::tempdir().unwrap();
    let outside_dir = outside.path().canonicalize().unwrap();
    std::fs::write(outside_dir.join("secret.txt"), "OUTSIDE_SECRET_MARKER\n").unwrap();
    let t = SearchTool::new(r.clone());

    let err = call(&t, json!({"pattern": "OUTSIDE_SECRET_MARKER", "path": &outside_dir})).await.unwrap_err();
    assert!(err.contains("outside the workspace"), "{err}");

    let traversal = r.join("..").join(outside_dir.file_name().unwrap());
    let err = call(&t, json!({"pattern": "OUTSIDE_SECRET_MARKER", "path": traversal})).await.unwrap_err();
    assert!(err.contains("outside the workspace"), "{err}");
}

#[cfg(unix)]
#[tokio::test]
async fn read_and_search_reject_symlink_escapes() {
    let (_d, r) = root();
    let outside = tempfile::tempdir().unwrap();
    let outside_dir = outside.path().canonicalize().unwrap();
    let secret = outside_dir.join("canary.txt");
    std::fs::write(&secret, "OUTSIDE_ROOT_READ_MARKER_9482\n").unwrap();

    std::os::unix::fs::symlink(&secret, r.join("link-outside.txt")).unwrap();
    std::os::unix::fs::symlink(&outside_dir, r.join("link-outside-dir")).unwrap();
    std::os::unix::fs::symlink(outside_dir.join("missing.txt"), r.join("dangling.txt")).unwrap();

    let read = ReadTool::new(r.clone());
    let err = call(&read, json!({"path": r.join("link-outside.txt")})).await.unwrap_err();
    assert!(err.contains("outside the workspace"), "{err}");
    let err = call(&read, json!({"path": r.join("link-outside-dir/canary.txt")})).await.unwrap_err();
    assert!(err.contains("outside the workspace"), "{err}");
    let err = call(&read, json!({"path": r.join("dangling.txt")})).await.unwrap_err();
    assert!(err.contains("dangling"), "{err}");

    let search = SearchTool::new(r.clone());
    let err = call(&search, json!({"pattern": "OUTSIDE_ROOT_READ_MARKER_9482", "path": r.join("link-outside-dir")})).await.unwrap_err();
    assert!(err.contains("outside the workspace"), "{err}");
    let err = call(&search, json!({"pattern": "OUTSIDE_ROOT_READ_MARKER_9482", "path": r.join("link-outside.txt")})).await.unwrap_err();
    assert!(err.contains("outside the workspace"), "{err}");
    let err = call(&search, json!({"pattern": "OUTSIDE_ROOT_READ_MARKER_9482", "path": r.join("dangling.txt")})).await.unwrap_err();
    assert!(err.contains("dangling"), "{err}");

    // Searching workspace root (no path) must not follow symlinks to outside files/dirs.
    let out = call(&search, json!({"pattern": "OUTSIDE_ROOT_READ_MARKER_9482"})).await.unwrap();
    assert_eq!(out, "0 matches for /OUTSIDE_ROOT_READ_MARKER_9482/", "{out}");
}
