//! Incremental SQLite static code graph (blueprint P3.4).
//!
//! Deterministic, offline, Rust/TS-focused. The graph is for *localization*
//! only — blueprint explicitly forbids graph-based conversational memory.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Result;
use regex::Regex;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphEntity {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub path: String,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphEdge {
    pub from_id: String,
    pub to_id: String,
    pub kind: String,
}

/// SQLite-backed directed heterogeneous graph.
pub struct CodeGraph {
    conn: Mutex<Connection>,
}

impl CodeGraph {
    pub fn in_memory() -> Result<Self> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    pub fn open(root: &Path) -> Result<Self> {
        let dir = root.join(".board").join("graph");
        std::fs::create_dir_all(&dir)?;
        let conn = Connection::open(dir.join("code.sqlite"))?;
        let _mode: String =
            conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Self::from_connection(conn)
    }

    pub fn db_path(root: &Path) -> PathBuf {
        root.join(".board").join("graph").join("code.sqlite")
    }

    fn from_connection(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS entities (
                id TEXT PRIMARY KEY, name TEXT NOT NULL, kind TEXT NOT NULL,
                path TEXT NOT NULL, line INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS edges (
                from_id TEXT NOT NULL, to_id TEXT NOT NULL, kind TEXT NOT NULL,
                PRIMARY KEY (from_id, to_id, kind));",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Rebuild the graph from source files under `root` (bounded traversal).
    pub fn index(&self, root: &Path, max_files: usize) -> Result<usize> {
        let symbol_pattern = Regex::new(
            r"(?m)^\s*(?:pub(?:\([^)]*\))?\s+|export\s+|async\s+)*(?:fn|function|struct|enum|trait|class|interface|def)\s+([A-Za-z_][A-Za-z0-9_]*)",
        )?;
        let import_pattern = Regex::new(r#"(?m)^\s*(?:use\s+[\w:]+|import\s+.*from\s+["'][^"']+)"#)?;
        let mut files = Vec::new();
        collect_files(root, root, max_files, &mut files);
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute_batch("DELETE FROM entities; DELETE FROM edges;")?;
        {
            let mut insert_file = tx.prepare_cached(
                "INSERT OR REPLACE INTO entities VALUES (?1, ?2, 'file', ?3, 1)",
            )?;
            let mut insert_symbol = tx.prepare_cached(
                "INSERT OR REPLACE INTO entities VALUES (?1, ?2, 'symbol', ?3, ?4)",
            )?;
            let mut insert_contains = tx.prepare_cached(
                "INSERT OR IGNORE INTO edges VALUES (?1, ?2, 'contains')",
            )?;
            let mut insert_imports = tx.prepare_cached(
                "INSERT OR IGNORE INTO edges VALUES (?1, ?2, 'imports')",
            )?;
            for file in &files {
                let relative = file
                    .strip_prefix(root)
                    .unwrap_or(file)
                    .to_string_lossy()
                    .to_string();
                let file_id = format!("file:{}", relative);
                insert_file.execute(params![file_id, relative, relative])?;
                let Ok(text) = std::fs::read_to_string(file) else { continue };
                for (index, capture) in symbol_pattern.captures_iter(&text).enumerate() {
                    let Some(name) = capture.get(1) else { continue };
                    let id = format!("{}:{}:{}", relative, name.as_str(), index);
                    let line = text[..name.start()].bytes().filter(|b| *b == b'\n').count() + 1;
                    insert_symbol.execute(params![id, name.as_str(), relative, line])?;
                    insert_contains.execute(params![file_id, id])?;
                }
                for capture in import_pattern.captures_iter(&text) {
                    let imported = capture.get(0).map(|m| m.as_str()).unwrap_or("");
                    insert_imports.execute(params![file_id, imported])?;
                }
            }
        }
        tx.commit()?;
        Ok(files.len())
    }

    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<GraphEntity>> {
        let conn = self.conn.lock().unwrap();
        let mut statement = conn.prepare(
            "SELECT id, name, kind, path, line FROM entities WHERE name LIKE ?1 ORDER BY name LIMIT ?2",
        )?;
        let rows = statement
            .query_map(params![format!("%{}%", query), limit], |row| {
                Ok(GraphEntity {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    kind: row.get(2)?,
                    path: row.get(3)?,
                    line: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn traverse(&self, id: &str, hops: usize) -> Result<Vec<GraphEntity>> {
        let conn = self.conn.lock().unwrap();
        let mut seen = std::collections::HashSet::new();
        let mut frontier = vec![id.to_string()];
        let mut found = Vec::new();
        for _ in 0..hops.max(1) {
            let mut next = Vec::new();
            for current in &frontier {
                if !seen.insert(current.clone()) {
                    continue;
                }
                let mut statement = conn.prepare(
                    "SELECT e.id, e.name, e.kind, e.path, e.line FROM entities e \
                     JOIN edges ON edges.to_id = e.id WHERE edges.from_id = ?1 \
                     UNION \
                     SELECT e.id, e.name, e.kind, e.path, e.line FROM entities e \
                     JOIN edges ON edges.from_id = e.id WHERE edges.to_id = ?1",
                )?;
                let rows = statement
                    .query_map(params![current], |row| {
                        Ok(GraphEntity {
                            id: row.get(0)?,
                            name: row.get(1)?,
                            kind: row.get(2)?,
                            path: row.get(3)?,
                            line: row.get(4)?,
                        })
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                drop(statement);
                for entity in rows {
                    if !seen.contains(&entity.id) {
                        next.push(entity.id.clone());
                        found.push(entity);
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        Ok(found)
    }

    /// Compact context slice: matching entities plus one hop of dependencies.
    pub fn slice(&self, query: &str) -> Result<Vec<GraphEntity>> {
        let matches = self.search(query, 5)?;
        let mut result = matches.clone();
        for entity in matches {
            result.extend(self.traverse(&entity.id, 1)?);
        }
        result.sort_by(|a, b| a.id.cmp(&b.id));
        result.dedup_by(|a, b| a.id == b.id);
        Ok(result)
    }
}

fn collect_files(root: &Path, dir: &Path, max_files: usize, out: &mut Vec<PathBuf>) {
    if out.len() >= max_files {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if out.len() >= max_files {
            break;
        }
        if path.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if matches!(name, "target" | "node_modules" | ".git" | "dist") {
                continue;
            }
            collect_files(root, &path, max_files, out);
        } else if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("rs") | Some("ts") | Some("tsx")
        ) {
            out.push(path);
        }
    }
    let _ = root;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_search_traverse_and_slice() {
        let root = std::env::temp_dir().join(format!("bark_graph_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("src/lib.rs"),
            "pub fn alpha() {}\nstruct Beta;\n",
        )
        .unwrap();
        let graph = CodeGraph::in_memory().unwrap();
        assert_eq!(graph.index(&root, 10).unwrap(), 1);
        let found = graph.search("alpha", 5).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, "symbol");
        assert!(!graph.traverse(&found[0].id, 2).unwrap().is_empty());
        assert!(!graph.slice("Beta").unwrap().is_empty());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn open_sets_wal_mode_and_indexes_on_disk() {
        let root = std::env::temp_dir().join(format!("bark_graph_wal_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("src/lib.rs"),
            "use std::path::Path;\npub fn alpha() {}\nstruct Beta;\n",
        )
        .unwrap();

        let graph = CodeGraph::open(&root).unwrap();
        {
            let conn = graph.conn.lock().unwrap();
            let journal_mode: String = conn
                .query_row("PRAGMA journal_mode", [], |row| row.get(0))
                .unwrap();
            let synchronous: i64 = conn
                .query_row("PRAGMA synchronous", [], |row| row.get(0))
                .unwrap();
            assert_eq!(journal_mode.to_lowercase(), "wal");
            assert_eq!(synchronous, 1); // NORMAL
        }

        assert_eq!(graph.index(&root, 10).unwrap(), 1);
        // Re-index to verify cached statements and atomic rebuilds work repeatedly.
        assert_eq!(graph.index(&root, 10).unwrap(), 1);

        let found = graph.search("alpha", 5).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, "symbol");
        assert!(!graph.traverse(&found[0].id, 2).unwrap().is_empty());

        {
            let conn = graph.conn.lock().unwrap();
            let entity_count: i64 = conn
                .query_row("SELECT COUNT(*) FROM entities", [], |row| row.get(0))
                .unwrap();
            let contains_count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM edges WHERE kind = 'contains'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let imports_count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM edges WHERE kind = 'imports'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(entity_count, 3); // 1 file + 2 symbols
            assert_eq!(contains_count, 2);
            assert_eq!(imports_count, 1);
        }

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn index_100_files_on_disk_within_latency_budget() {
        use std::time::{Duration, Instant};

        let root = std::env::temp_dir().join(format!("bark_graph_perf_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();

        for i in 0..100 {
            let mut source = String::from("use std::path::Path;\nuse std::collections::HashMap;\n");
            for j in 0..10 {
                source.push_str(&format!("pub fn func_{}_{}() {{}}\n", i, j));
            }
            std::fs::write(root.join(format!("src/mod_{:03}.rs", i)), source).unwrap();
        }

        let graph = CodeGraph::open(&root).unwrap();
        let start = Instant::now();
        let indexed = graph.index(&root, 100).unwrap();
        let elapsed = start.elapsed();

        assert_eq!(indexed, 100);
        assert!(
            elapsed < Duration::from_secs(2),
            "indexing 100 on-disk files took {:?}, exceeding 2s budget",
            elapsed
        );

        let conn = graph.conn.lock().unwrap();
        let entity_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM entities", [], |row| row.get(0))
            .unwrap();
        let edge_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM edges", [], |row| row.get(0))
            .unwrap();
        assert_eq!(entity_count, 1100); // 100 files + 1000 symbols
        assert_eq!(edge_count, 1200); // 1000 contains + 200 imports

        drop(conn);
        std::fs::remove_dir_all(root).ok();
    }
}
