//! Three-way merge for `.board` YAML files (the `barkcli merge-driver` git
//! merge driver, installed by `barkcli init` via `.gitattributes`).
//!
//! Cards are merged by `id`: a card added, changed or deleted on one side
//! only is taken from that side; a card changed differently on both sides is
//! a real conflict and is reported (git then marks the file conflicted).
//! Board-level fields take "ours" unless only "theirs" changed them.

use anyhow::{Context, Result};
use serde_yaml::{Mapping, Value};

/// Outcome of a three-way board merge.
#[derive(Debug, Clone, PartialEq)]
pub enum BoardMerge {
    /// Merged YAML, ready to write.
    Clean(String),
    /// Card ids changed differently on both sides.
    Conflict(Vec<String>),
}

fn parse(label: &str, text: &str) -> Result<Mapping> {
    if text.trim().is_empty() {
        return Ok(Mapping::new());
    }
    match serde_yaml::from_str::<Value>(text).with_context(|| format!("{label} board is not valid YAML"))? {
        Value::Mapping(m) => Ok(m),
        _ => anyhow::bail!("{label} board is not a YAML mapping"),
    }
}

fn cards(board: &Mapping) -> Vec<(String, Value)> {
    board
        .get("cards")
        .and_then(Value::as_sequence)
        .map(|seq| {
            seq.iter()
                .filter_map(|c| c.get("id").and_then(Value::as_str).map(|id| (id.to_string(), c.clone())))
                .collect()
        })
        .unwrap_or_default()
}

fn find<'a>(list: &'a [(String, Value)], id: &str) -> Option<&'a Value> {
    list.iter().find(|(i, _)| i == id).map(|(_, v)| v)
}

/// Pick one side of a three-way merge for a value (cards or board fields).
fn pick(base: Option<&Value>, ours: Option<&Value>, theirs: Option<&Value>) -> Result<Option<Value>, ()> {
    if ours == theirs {
        return Ok(ours.cloned());
    }
    if ours == base {
        return Ok(theirs.cloned());
    }
    if theirs == base {
        return Ok(ours.cloned());
    }
    Err(())
}

pub fn merge_boards(base: &str, ours: &str, theirs: &str) -> Result<BoardMerge> {
    let (b, o, t) = (parse("base", base)?, parse("ours", ours)?, parse("theirs", theirs)?);
    let (bc, oc, tc) = (cards(&b), cards(&o), cards(&t));

    // Card order: ours first, then cards only theirs added, in their order.
    let mut ids: Vec<String> = oc.iter().map(|(id, _)| id.clone()).collect();
    for (id, _) in &tc {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    let mut merged_cards = Vec::new();
    let mut conflicts = Vec::new();
    for id in &ids {
        match pick(find(&bc, id), find(&oc, id), find(&tc, id)) {
            Ok(Some(card)) => merged_cards.push(card),
            Ok(None) => {}
            Err(()) => conflicts.push(id.clone()),
        }
    }
    if !conflicts.is_empty() {
        return Ok(BoardMerge::Conflict(conflicts));
    }

    let mut out = o.clone();
    let keys: Vec<Value> = o.keys().chain(t.keys()).cloned().collect();
    for key in keys {
        if key.as_str() == Some("cards") || key.as_str() == Some("version") {
            continue;
        }
        match pick(b.get(&key), o.get(&key), t.get(&key)) {
            Ok(Some(v)) => {
                out.insert(key, v);
            }
            Ok(None) => {
                out.remove(&key);
            }
            Err(()) => return Ok(BoardMerge::Conflict(vec![format!("board field '{}'", key.as_str().unwrap_or("?"))])),
        }
    }
    // Both sides bump `version` on every edit: the merge is a new version.
    let version = |m: &Mapping| m.get("version").and_then(Value::as_u64).unwrap_or(0);
    if o.contains_key("version") || t.contains_key("version") {
        out.insert(Value::from("version"), Value::from(version(&o).max(version(&t)) + 1));
    }
    out.insert(Value::from("cards"), Value::Sequence(merged_cards));
    Ok(BoardMerge::Clean(serde_yaml::to_string(&Value::Mapping(out))?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "name: dev\nversion: 3\ncards:\n- id: a\n  title: A\n  column: todo\n";

    fn ids(yaml: &str) -> Vec<String> {
        cards(&parse("x", yaml).unwrap()).into_iter().map(|(id, _)| id).collect()
    }

    #[test]
    fn board_merge_driver_merges_concurrent_card_adds() {
        let ours = "name: dev\nversion: 4\ncards:\n- id: a\n  title: A\n  column: todo\n- id: b\n  title: B\n  column: todo\n";
        let theirs = "name: dev\nversion: 4\ncards:\n- id: a\n  title: A\n  column: todo\n- id: c\n  title: C\n  column: doing\n";
        let BoardMerge::Clean(out) = merge_boards(BASE, ours, theirs).unwrap() else { panic!("expected clean merge") };
        assert_eq!(ids(&out), vec!["a", "b", "c"]);
        assert!(out.contains("version: 5"), "{out}");
    }

    #[test]
    fn one_sided_moves_and_deletions_merge() {
        let ours = "name: dev\nversion: 4\ncards:\n- id: a\n  title: A\n  column: done\n";
        let theirs = "name: dev\nversion: 4\ncards: []\n";
        // ours moved `a`, theirs deleted it: both changed → conflict.
        assert_eq!(merge_boards(BASE, ours, theirs).unwrap(), BoardMerge::Conflict(vec!["a".into()]));
        // only theirs deleted, ours untouched → deleted.
        let BoardMerge::Clean(out) = merge_boards(BASE, BASE, theirs).unwrap() else { panic!() };
        assert!(ids(&out).is_empty());
        // only ours moved → kept.
        let BoardMerge::Clean(out) = merge_boards(BASE, ours, BASE).unwrap() else { panic!() };
        assert!(out.contains("column: done"));
    }

    #[test]
    fn board_merge_driver_surfaces_real_conflicts() {
        let ours = "name: dev\nversion: 4\ncards:\n- id: a\n  title: A (ours)\n  column: todo\n";
        let theirs = "name: dev\nversion: 4\ncards:\n- id: a\n  title: A (theirs)\n  column: todo\n";
        assert_eq!(merge_boards(BASE, ours, theirs).unwrap(), BoardMerge::Conflict(vec!["a".into()]));
    }
}
