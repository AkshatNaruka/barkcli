//! read / write / edit (spec §4.3; evidence: SWE-agent 100-line viewer,
//! edit+lint, absolute paths).

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

use barkcli_kernel::cancel::CancelScope;
use barkcli_kernel::tool::{BoxFut, Tool};

use super::NativeTool;
use crate::model::ToolSpec;

const DEFAULT_LIMIT: usize = 100;
const MAX_LINE: usize = 2_000;

fn canonical_root(root: PathBuf) -> PathBuf {
    root.canonicalize().unwrap_or(root)
}

pub(crate) fn absolute(v: &Value) -> Result<PathBuf, String> {
    let s = v.as_str().ok_or("`path` must be a string")?;
    let p = PathBuf::from(s);
    if !p.is_absolute() {
        return Err(format!("path must be absolute, got '{s}'"));
    }
    Ok(p)
}

fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Resolve `p` (absolute) and require it to stay inside `root`, following
/// symlinks of the nearest existing ancestor.
pub(crate) fn inside_root(root: &Path, p: &Path) -> Result<PathBuf, String> {
    let norm = normalize(p);
    let mut existing = norm.clone();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    // symlink_metadata (not exists()) so a dangling symlink stops the walk and
    // is resolved below instead of being treated as a fresh file name.
    while std::fs::symlink_metadata(&existing).is_err() {
        match (existing.file_name().map(|n| n.to_os_string()), existing.parent().map(Path::to_path_buf)) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                existing = parent;
            }
            _ => break,
        }
    }
    let mut resolved = existing
        .canonicalize()
        .map_err(|e| format!("cannot resolve {} ({e}); dangling symlinks are not allowed", p.display()))?;
    for name in rest.iter().rev() {
        resolved.push(name);
    }
    if resolved.starts_with(root) {
        Ok(resolved)
    } else {
        Err(format!("{} is outside the workspace ({})", p.display(), root.display()))
    }
}

pub struct ReadTool {
    root: PathBuf,
}

impl ReadTool {
    pub fn new(root: PathBuf) -> Self {
        Self { root: canonical_root(root) }
    }
}

pub(crate) fn window(text: &str, offset: usize, limit: usize, label: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    if total == 0 {
        return format!("({label} is empty)");
    }
    let start = offset.max(1).min(total);
    let end = (start + limit.max(1) - 1).min(total);
    let mut out = String::new();
    for (i, line) in lines[start - 1..end].iter().enumerate() {
        let shown: String = line.chars().take(MAX_LINE).collect();
        let marker = if line.chars().count() > MAX_LINE { " [line truncated]" } else { "" };
        out.push_str(&format!("{:>6}\t{shown}{marker}\n", start + i));
    }
    out.push_str(&format!("(lines {start}-{end} of {total}"));
    if end < total {
        out.push_str(&format!("; use offset={} to read more", end + 1));
    }
    out.push(')');
    out
}

impl Tool for ReadTool {
    fn name(&self) -> &str {
        "read"
    }
    fn call<'a>(&'a self, args: &'a Value, _scope: &'a CancelScope) -> BoxFut<'a, Result<String, String>> {
        Box::pin(async move {
            let path = inside_root(&self.root, &absolute(&args["path"])?)?;
            let bytes = tokio::fs::read(&path).await.map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            if bytes.iter().take(8_192).any(|b| *b == 0) {
                return Err(format!("{} looks binary; inspect it with bash (e.g. `file`, `xxd | head`)", path.display()));
            }
            let text = String::from_utf8_lossy(&bytes);
            let offset = args["offset"].as_u64().unwrap_or(1) as usize;
            let limit = args["limit"].as_u64().unwrap_or(DEFAULT_LIMIT as u64) as usize;
            Ok(window(&text, offset, limit, &path.display().to_string()))
        })
    }
}

impl NativeTool for ReadTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "read".into(),
            description: "Read a text file window with line numbers inside the workspace. Absolute paths inside the workspace only. Defaults to 100 lines from offset 1; page with offset/limit.".into(),
            input_schema: json!({"type":"object","properties":{
                "path":{"type":"string","description":"Absolute file path inside the workspace"},
                "offset":{"type":"integer","minimum":1,"description":"1-based first line"},
                "limit":{"type":"integer","minimum":1,"description":"Number of lines (default 100)"}
            },"required":["path"]}),
        }
    }
}

pub struct WriteTool {
    root: PathBuf,
}

impl WriteTool {
    pub fn new(root: PathBuf) -> Self {
        Self { root: canonical_root(root) }
    }
}

impl Tool for WriteTool {
    fn name(&self) -> &str {
        "write"
    }
    fn call<'a>(&'a self, args: &'a Value, _scope: &'a CancelScope) -> BoxFut<'a, Result<String, String>> {
        Box::pin(async move {
            let path = inside_root(&self.root, &absolute(&args["path"])?)?;
            let content = args["content"].as_str().ok_or("`content` must be a string")?;
            if let Some(parent) = path.parent() {
                tokio::fs::create_dir_all(parent).await.map_err(|e| e.to_string())?;
            }
            write_nofollow(&path, content).await.map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            let check = syntax_check(&path, content).await;
            let msg = format!("Wrote {} bytes to {}", content.len(), path.display());
            match check {
                Some(err) => Err(format!("{msg}, but syntax check failed: {err}")),
                None => Ok(msg),
            }
        })
    }
}

impl NativeTool for WriteTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "write".into(),
            description: "Create or overwrite a file inside the workspace (absolute path). Parent directories are created. Prefer `edit` for changes to existing files.".into(),
            input_schema: json!({"type":"object","properties":{
                "path":{"type":"string"},"content":{"type":"string"}
            },"required":["path","content"]}),
        }
    }
}

pub struct EditTool {
    root: PathBuf,
}

impl EditTool {
    pub fn new(root: PathBuf) -> Self {
        Self { root: canonical_root(root) }
    }
}

/// Replace a file's contents atomically: write a fresh temp file in the same
/// directory (exclusive create, no symlink following) and rename it over the
/// target. A rename replaces the directory entry, so it never writes through
/// a symlink or a hardlink to a file outside the workspace. Existing file
/// permissions are preserved.
pub(crate) async fn write_nofollow(path: &Path, content: &str) -> std::io::Result<()> {
    let path = path.to_path_buf();
    let content = content.to_string();
    tokio::task::spawn_blocking(move || {
        use std::io::Write;
        let dir = path.parent().ok_or_else(|| std::io::Error::other("path has no parent"))?;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let tmp = dir.join(format!(".{name}.barkcli-{nonce}.tmp"));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // Private until the final permissions are applied (no window where
            // content is readable with looser permissions than intended).
            opts.custom_flags(libc::O_NOFOLLOW).mode(0o600);
        }
        let target_perms = std::fs::symlink_metadata(&path).ok().filter(|m| m.file_type().is_file()).map(|m| m.permissions());
        let result = (|| {
            let mut f = opts.open(&tmp)?;
            match target_perms {
                Some(p) => f.set_permissions(p)?,
                None => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        f.set_permissions(std::fs::Permissions::from_mode(0o644))?;
                    }
                }
            }
            f.write_all(content.as_bytes())?;
            f.sync_all()?;
            std::fs::rename(&tmp, &path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result
    })
    .await
    .map_err(std::io::Error::other)?
}

/// Run a syntax checker with a cleared environment from a neutral directory,
/// so neither workspace files nor PYTHON*/NODE_OPTIONS variables can inject code.
async fn run_checker(program: &str, args: &[&str]) -> Option<String> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args).stdin(std::process::Stdio::null()).kill_on_drop(true).current_dir("/").env_clear();
    if let Some(path) = std::env::var_os("PATH") {
        cmd.env("PATH", path);
    }
    match tokio::time::timeout(Duration::from_secs(15), cmd.output()).await {
        Ok(Ok(out)) if !out.status.success() => {
            let mut msg = String::from_utf8_lossy(&out.stderr).to_string();
            msg.push_str(&String::from_utf8_lossy(&out.stdout));
            Some(msg.trim().chars().take(2_000).collect())
        }
        _ => None, // checker missing, timed out, or passed
    }
}

/// Returns an error message when the file fails a syntax check we know how to run.
pub(crate) async fn syntax_check(path: &Path, content: &str) -> Option<String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let p = path.to_string_lossy().to_string();
    match ext.as_str() {
        "json" => serde_json::from_str::<Value>(content).err().map(|e| e.to_string()),
        "toml" => toml::from_str::<toml::Table>(content).err().map(|e| e.to_string()),
        "yaml" | "yml" => serde_yaml::from_str::<serde_yaml::Value>(content).err().map(|e| e.to_string()),
        // -I: isolated mode (no cwd/site/env on sys.path); parse only, never import.
        "py" => run_checker("python3", &["-I", "-c", "import ast,sys; ast.parse(open(sys.argv[1], encoding='utf-8').read(), sys.argv[1])", &p]).await,
        "js" | "mjs" | "cjs" => run_checker("node", &["--check", &p]).await,
        _ => None,
    }
}

impl Tool for EditTool {
    fn name(&self) -> &str {
        "edit"
    }
    fn call<'a>(&'a self, args: &'a Value, _scope: &'a CancelScope) -> BoxFut<'a, Result<String, String>> {
        Box::pin(async move {
            let path = inside_root(&self.root, &absolute(&args["path"])?)?;
            let old = args["old_string"].as_str().ok_or("`old_string` must be a string")?;
            let new = args["new_string"].as_str().ok_or("`new_string` must be a string")?;
            let replace_all = args["replace_all"].as_bool().unwrap_or(false);
            if old.is_empty() {
                return Err("`old_string` must not be empty (use `write` to create files)".into());
            }
            if old == new {
                return Err("`old_string` and `new_string` are identical".into());
            }
            let text = tokio::fs::read_to_string(&path).await.map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            let count = text.matches(old).count();
            if count == 0 {
                return Err(format!("old_string not found in {}; read the file and copy the exact text (including whitespace)", path.display()));
            }
            if count > 1 && !replace_all {
                return Err(format!("old_string matches {count} times in {}; include more surrounding context or set replace_all", path.display()));
            }
            let updated = if replace_all { text.replace(old, new) } else { text.replacen(old, new, 1) };
            write_nofollow(&path, &updated).await.map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            let msg = format!("Edited {} ({} replacement{})", path.display(), if replace_all { count } else { 1 }, if replace_all && count != 1 { "s" } else { "" });
            match syntax_check(&path, &updated).await {
                Some(err) => Err(format!("{msg}; the edit was applied but syntax check failed: {err}")),
                None => Ok(msg),
            }
        })
    }
}

impl NativeTool for EditTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "edit".into(),
            description: "Replace an exact, unique string in a workspace file (absolute path). Fails if old_string is missing or ambiguous unless replace_all=true. JSON/TOML/YAML/Python/JS files are syntax-checked after the edit.".into(),
            input_schema: json!({"type":"object","properties":{
                "path":{"type":"string"},"old_string":{"type":"string"},"new_string":{"type":"string"},
                "replace_all":{"type":"boolean"}
            },"required":["path","old_string","new_string"]}),
        }
    }
}
