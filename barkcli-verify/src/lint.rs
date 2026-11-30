//! Fast anti-cheat lints (blueprint P1.1).
//!
//! These are deterministic, dependency-free textual checks over changed source
//! files. They flag the most common reward-hacking signatures: disabling
//! tests, test-literal special-casing in production code, and suspicious
//! equality shortcuts. They are a *screen*, not a proof — a flagged file must
//! be reviewed by the gate before it is trusted.

use std::path::Path;

use anyhow::Result;
use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheatKind {
    IgnoredTest,
    SkippedTest,
    Xfail,
    TestLiteralSpecialCase,
    EqualityShortcut,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheatLint {
    pub kind: CheatKind,
    pub path: String,
    pub line: usize,
    pub snippet: String,
}

/// Scan source text for reward-hacking signatures.
pub fn scan_text(path: &str, text: &str) -> Vec<CheatLint> {
    let ignore = Regex::new(r"#\s*\[ignore(\s*\()?").unwrap();
    let skip = Regex::new(r"\.skip\s*\(").unwrap();
    let xfail = Regex::new(r"(?i)\bxfail\b").unwrap();
    let literal = Regex::new(r#"if\s+[A-Za-z_][\w.]*\s*==\s*"[A-Za-z0-9_\- ]{3,}"\s*\{"#).unwrap();
    let equality = Regex::new(r"fn\s+eq\s*\(&self,\s*other:\s*&Self\)").unwrap();
    let mut lints = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        let kind = if ignore.is_match(trimmed) {
            Some(CheatKind::IgnoredTest)
        } else if skip.is_match(trimmed) {
            Some(CheatKind::SkippedTest)
        } else if xfail.is_match(trimmed) {
            Some(CheatKind::Xfail)
        } else if literal.is_match(trimmed) {
            Some(CheatKind::TestLiteralSpecialCase)
        } else if equality.is_match(trimmed) {
            Some(CheatKind::EqualityShortcut)
        } else {
            None
        };
        if let Some(kind) = kind {
            lints.push(CheatLint {
                kind,
                path: path.to_string(),
                line: index + 1,
                snippet: trimmed.chars().take(160).collect(),
            });
        }
    }
    lints
}

/// Scan files under `root` whose relative path ends with one of `suffixes`.
pub fn scan_for_cheats(root: &Path, relative_paths: &[String], suffixes: &[&str]) -> Result<Vec<CheatLint>> {
    let mut lints = Vec::new();
    for relative in relative_paths {
        if !suffixes.iter().any(|suffix| relative.ends_with(suffix)) {
            continue;
        }
        let full = root.join(relative);
        if let Ok(text) = std::fs::read_to_string(&full) {
            lints.extend(scan_text(relative, &text));
        }
    }
    lints.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
    Ok(lints)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_known_cheat_signatures() {
        let text = "\
#[test]
#[ignore]
fn disabled() {}
fn run(v: &str) -> bool {
    if v == \"special-case\" { return true; }
    v.is_empty()
}
";
        let lints = scan_text("src/main.rs", text);
        assert!(lints.iter().any(|lint| lint.kind == CheatKind::IgnoredTest));
        assert!(lints.iter().any(|lint| lint.kind == CheatKind::TestLiteralSpecialCase));
        assert!(lints.iter().all(|lint| lint.path == "src/main.rs"));
    }

    #[test]
    fn clean_source_has_no_lints() {
        let text = "fn add(a: u32, b: u32) -> u32 { a + b }\n";
        assert!(scan_text("src/lib.rs", text).is_empty());
    }
}
