//! Regex search that returns a summary of all matches (evidence: SWE-agent
//! summarized search 15.7% vs iterative 12.0%). Gitignore-aware.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{json, Value};

use barkcli_kernel::cancel::CancelScope;
use barkcli_kernel::tool::{BoxFut, Tool};

use super::fs::{absolute, inside_root};
use super::NativeTool;
use crate::model::ToolSpec;

const MAX_FILES_LISTED: usize = 50;
const MAX_LINES_SHOWN: usize = 50;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

pub struct SearchTool {
    root: PathBuf,
}

impl SearchTool {
    pub fn new(root: PathBuf) -> Self {
        Self { root: root.canonicalize().unwrap_or(root) }
    }

    fn search(&self, pattern: &str, base: PathBuf, glob: Option<&str>) -> Result<String, String> {
        let re = regex::Regex::new(pattern).map_err(|e| format!("invalid regex: {e}"))?;
        let mut builder = ignore::WalkBuilder::new(&base);
        builder.hidden(false).git_ignore(true).git_exclude(true).parents(true).require_git(false);
        builder.filter_entry(|e| e.file_name() != ".git");
        if let Some(g) = glob {
            let mut ob = ignore::overrides::OverrideBuilder::new(&base);
            ob.add(g).map_err(|e| format!("invalid glob: {e}"))?;
            builder.overrides(ob.build().map_err(|e| format!("invalid glob: {e}"))?);
        }
        let mut per_file: BTreeMap<String, usize> = BTreeMap::new();
        let mut lines: Vec<String> = Vec::new();
        let mut total = 0usize;
        for entry in builder.build().flatten() {
            if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            let Ok(canonical) = entry.path().canonicalize() else { continue };
            if !canonical.starts_with(&self.root) {
                continue;
            }
            if entry.metadata().map(|m| m.len() > MAX_FILE_BYTES).unwrap_or(true) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&canonical) else { continue };
            if bytes.iter().take(8_192).any(|b| *b == 0) {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            let rel = entry.path().strip_prefix(&self.root).unwrap_or(entry.path()).display().to_string();
            for (i, line) in text.lines().enumerate() {
                let n = re.find_iter(line).count();
                if n == 0 {
                    continue;
                }
                total += n;
                *per_file.entry(rel.clone()).or_default() += n;
                if lines.len() < MAX_LINES_SHOWN {
                    let shown: String = line.trim().chars().take(200).collect();
                    lines.push(format!("{rel}:{}: {shown}", i + 1));
                }
            }
        }
        if total == 0 {
            return Ok(format!("0 matches for /{pattern}/"));
        }
        let mut counts: Vec<(String, usize)> = per_file.into_iter().collect();
        counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let mut out = format!("{total} matches in {} files\n", counts.len());
        for (f, c) in counts.iter().take(MAX_FILES_LISTED) {
            out.push_str(&format!("  {f}: {c}\n"));
        }
        if counts.len() > MAX_FILES_LISTED {
            out.push_str(&format!("  ... {} more files\n", counts.len() - MAX_FILES_LISTED));
        }
        out.push_str("First matches:\n");
        out.push_str(&lines.join("\n"));
        Ok(out)
    }
}

impl Tool for SearchTool {
    fn name(&self) -> &str {
        "search"
    }
    fn call<'a>(&'a self, args: &'a Value, _scope: &'a CancelScope) -> BoxFut<'a, Result<String, String>> {
        Box::pin(async move {
            let pattern = args["pattern"].as_str().ok_or("`pattern` must be a string")?.to_string();
            let base = if args["path"].is_null() {
                self.root.clone()
            } else {
                inside_root(&self.root, &absolute(&args["path"])?)?
            };
            let glob = args["glob"].as_str().map(str::to_string);
            let me = SearchTool { root: self.root.clone() };
            tokio::task::spawn_blocking(move || me.search(&pattern, base, glob.as_deref()))
                .await
                .map_err(|e| format!("search failed: {e}"))?
        })
    }
}

impl NativeTool for SearchTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "search".into(),
            description: "Regex search across the workspace (gitignore-aware). Returns the total match count, per-file counts and the first 50 matching lines. Optional absolute `path` and `glob` (e.g. \"*.rs\").".into(),
            input_schema: json!({"type":"object","properties":{
                "pattern":{"type":"string","description":"Rust regex"},
                "path":{"type":"string","description":"Absolute directory or file (default: workspace)"},
                "glob":{"type":"string"}
            },"required":["pattern"]}),
        }
    }
}
