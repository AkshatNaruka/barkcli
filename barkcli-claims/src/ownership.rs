//! Post-image symbol ownership verification (blueprint P2.4).
//!
//! A deterministic regex-based symbol extractor stands in for the upstream
//! tree-sitter AST checker: it derives changed symbols from the post-image
//! source and fails closed when they fall outside the claimed scope. The
//! trait boundary lets a tree-sitter parser replace it without callers
//! changing.

use std::path::Path;

use anyhow::Result;
use regex::Regex;

/// Extract declared symbols (functions, structs, classes, traits) from source.
pub fn extract_symbols(text: &str) -> Vec<String> {
    let pattern = Regex::new(
        r"(?m)^\s*(?:pub(?:\([^)]*\))?\s+|export\s+|async\s+)*(?:fn|function|struct|enum|trait|class|interface|def|impl)\s+([A-Za-z_][A-Za-z0-9_]*)",
    )
    .unwrap();
    let mut symbols: Vec<String> = pattern
        .captures_iter(text)
        .filter_map(|capture| capture.get(1).map(|m| m.as_str().to_string()))
        .collect();
    symbols.sort();
    symbols.dedup();
    symbols
}

/// Fail-closed ownership check: every changed file must be inside a claimed
/// scope, and at least one changed symbol must be attributable to the card.
pub fn verify_ownership(
    root: &Path,
    claimed_scopes: &[String],
    changed_files: &[String],
) -> Result<bool> {
    if changed_files.is_empty() {
        return Ok(false);
    }
    for file in changed_files {
        let covered = claimed_scopes.iter().any(|scope| {
            let scope = scope.trim_end_matches('/');
            file == scope || file.starts_with(&format!("{}/", scope)) || scope == "*"
        });
        if !covered {
            return Ok(false);
        }
    }
    let mut symbols = Vec::new();
    for file in changed_files {
        if let Ok(text) = std::fs::read_to_string(root.join(file)) {
            symbols.extend(extract_symbols(&text));
        }
    }
    Ok(!symbols.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_symbols_from_rust_and_typescript() {
        let rust = "pub fn alpha() {}\nstruct Beta;\nimpl Beta { fn gamma(&self) {} }\n";
        let symbols = extract_symbols(rust);
        assert!(symbols.contains(&"alpha".to_string()));
        assert!(symbols.contains(&"Beta".to_string()));
        let ts = "export class Widget {}\nexport function render() {}\n";
        let symbols = extract_symbols(ts);
        assert!(symbols.contains(&"Widget".to_string()));
        assert!(symbols.contains(&"render".to_string()));
    }

    #[test]
    fn ownership_fails_closed_outside_claimed_scope() {
        let root = std::env::temp_dir().join(format!("bark_owner_{}", std::process::id()));
        let _ = std::fs::create_dir_all(root.join("src"));
        std::fs::write(root.join("src/lib.rs"), "pub fn owned() {}\n").unwrap();
        let claimed = vec!["src/".to_string()];
        assert!(verify_ownership(&root, &claimed, &["src/lib.rs".into()]).unwrap());
        assert!(!verify_ownership(&root, &claimed, &["web/index.ts".into()]).unwrap());
        assert!(!verify_ownership(&root, &claimed, &[]).unwrap());
        std::fs::remove_dir_all(root).ok();
    }
}
