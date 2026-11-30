//! File-backed long-horizon initializer (blueprint P3.5).
//!
//! Multi-hour builds must survive context resets: write the plan, test
//! results, a startup script and git-committed handoff notes to disk.

use std::path::Path;

use anyhow::Result;
use serde_json::json;

/// Create the initializer files under `<root>/.board/initializer/`.
pub fn initialize(root: &Path, goal: &str, test_commands: &[String]) -> Result<()> {
    let dir = root.join(".board").join("initializer");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join("BUILD_PLAN.md"),
        format!("# Build plan\n\nGoal: {goal}\n\n## Steps\n- [ ] Verify baseline\n- [ ] Implement\n- [ ] Gate\n"),
    )?;
    std::fs::write(
        dir.join("test-results.json"),
        serde_json::to_string_pretty(&json!({ "status": "pending", "commands": test_commands }))?,
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("startup.sh");
        std::fs::write(
            &script,
            format!("#!/bin/sh\nset -eu\ncd \"{}\"\n{}\n", root.display(), test_commands.join("\n")),
        )?;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::write(
        dir.join("HANDOFF.md"),
        "# Handoff\n\nUpdate this file before a context reset: what changed, what passed, what remains.\n",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializer_writes_all_state_files() {
        let root = std::env::temp_dir().join(format!("bark_init_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        initialize(&root, "ship feature", &["cargo test".into()]).unwrap();
        let dir = root.join(".board").join("initializer");
        assert!(dir.join("BUILD_PLAN.md").exists());
        assert!(dir.join("test-results.json").exists());
        assert!(dir.join("HANDOFF.md").exists());
        std::fs::remove_dir_all(root).ok();
    }
}
