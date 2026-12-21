//! Deterministic relation inference for the brain graph.
//! Connects architectural subsystems, modules, domain models, decisions,
//! conventions, pitfalls, and verified facts.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use crate::brain::graph::{BrainEdge, BrainGraph, EdgeKind};
use crate::memory::search::TermFreq;
use crate::memory::store::{Memory, MemoryEntry};
use crate::models::SessionEntry;

/// Build all edges between already-populated nodes in the graph.
pub fn build_edges(
    graph: &mut BrainGraph,
    memory: &Memory,
    sessions: &[SessionEntry],
    id_map: &HashMap<String, String>, // collapsed duplicate memory ids
) {
    build_edges_with_term_freqs(graph, memory, sessions, id_map, None);
}

/// Build all edges using optionally precomputed per-entry [`TermFreq`] vectors
/// (indexed by position in `memory.entries`) to avoid redundant tokenization.
pub(crate) fn build_edges_with_term_freqs(
    graph: &mut BrainGraph,
    memory: &Memory,
    _sessions: &[SessionEntry],
    id_map: &HashMap<String, String>, // collapsed duplicate memory ids
    precomputed_tfs: Option<&[Option<TermFreq>]>,
) {
    let node_ids: HashSet<String> = graph.nodes.iter().map(|n| n.id.clone()).collect();
    let mapped = |id: &str| id_map.get(id).cloned().unwrap_or_else(|| id.to_string());

    // 1. Link memory / fact nodes to architectural components
    for entry in &memory.entries {
        let from_id = mapped(&entry.id);
        if !node_ids.contains(&from_id) {
            continue;
        }

        let content_lower = entry.content.to_lowercase();

        // Connect to subsystems based on content / tags
        if content_lower.contains("web") || content_lower.contains("react") || content_lower.contains("ui") {
            if node_ids.contains("subsystem:web") {
                graph.edges.push(BrainEdge {
                    from: "subsystem:web".into(),
                    to: from_id.clone(),
                    kind: EdgeKind::ConstrainedBy,
                    weight: 0.8,
                });
            }
        }
        if content_lower.contains("storage") || content_lower.contains("board") || content_lower.contains("file") {
            if node_ids.contains("module:core:storage") {
                graph.edges.push(BrainEdge {
                    from: "module:core:storage".into(),
                    to: from_id.clone(),
                    kind: EdgeKind::ConstrainedBy,
                    weight: 0.8,
                });
            }
        }
        if content_lower.contains("agent") || content_lower.contains("worktree") || content_lower.contains("queue") {
            if node_ids.contains("service:task_queue") {
                graph.edges.push(BrainEdge {
                    from: "service:task_queue".into(),
                    to: from_id.clone(),
                    kind: EdgeKind::ConstrainedBy,
                    weight: 0.85,
                });
            }
        }
        if content_lower.contains("server") || content_lower.contains("api") || content_lower.contains("websocket") {
            if node_ids.contains("api:http_rest") {
                graph.edges.push(BrainEdge {
                    from: "api:http_rest".into(),
                    to: from_id.clone(),
                    kind: EdgeKind::ConstrainedBy,
                    weight: 0.8,
                });
            }
        }
        if content_lower.contains("desktop") || content_lower.contains("tauri") || content_lower.contains("menu") {
            if node_ids.contains("subsystem:desktop") {
                graph.edges.push(BrainEdge {
                    from: "subsystem:desktop".into(),
                    to: from_id.clone(),
                    kind: EdgeKind::ConstrainedBy,
                    weight: 0.8,
                });
            }
        }
    }

    // Collect valid entries and precompute mapped IDs once
    let valid_entries: Vec<(usize, &MemoryEntry, String)> = memory
        .entries
        .iter()
        .enumerate()
        .filter_map(|(orig_idx, e)| {
            let mapped_id = mapped(&e.id);
            if node_ids.contains(&mapped_id) {
                Some((orig_idx, e, mapped_id))
            } else {
                None
            }
        })
        .collect();

    let n = valid_entries.len();
    if n < 2 {
        return;
    }

    // 2. Shared tags (>= 2) -> Related via inverted index
    let mut entry_unique_tags: Vec<Vec<&str>> = Vec::with_capacity(n);
    let mut tag_index: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut seen_tags: HashSet<&str> = HashSet::new();

    for (idx, (_, entry, _)) in valid_entries.iter().enumerate() {
        seen_tags.clear();
        let mut unique = Vec::with_capacity(entry.tags.len());
        for tag in &entry.tags {
            let t = tag.as_str();
            if seen_tags.insert(t) {
                unique.push(t);
                tag_index.entry(t).or_default().push(idx);
            }
        }
        entry_unique_tags.push(unique);
    }

    let mut shared_counts: Vec<usize> = vec![0; n];
    let mut touched: Vec<usize> = Vec::new();

    for i in 0..n {
        for &tag in &entry_unique_tags[i] {
            if let Some(postings) = tag_index.get(tag) {
                for &j in postings.iter().rev() {
                    if j <= i {
                        break;
                    }
                    if shared_counts[j] == 0 {
                        touched.push(j);
                    }
                    shared_counts[j] += 1;
                }
            }
        }

        touched.sort_unstable();
        let from = &valid_entries[i].2;
        for &j in &touched {
            let shared = shared_counts[j];
            shared_counts[j] = 0;
            if shared >= 2 {
                let to = &valid_entries[j].2;
                if from != to {
                    graph.edges.push(BrainEdge {
                        from: from.clone(),
                        to: to.clone(),
                        kind: EdgeKind::Related,
                        weight: (0.4 + 0.1 * shared as f32).min(1.0),
                    });
                }
            }
        }
        touched.clear();
    }

    // 3. Content token-overlap similarity -> Related via precomputed TermFreq + token inverted index
    let term_freqs: Vec<Cow<'_, TermFreq>> = valid_entries
        .iter()
        .map(|(orig_idx, entry, _)| {
            if let Some(tf) = precomputed_tfs
                .and_then(|tfs| tfs.get(*orig_idx))
                .and_then(|o| o.as_ref())
            {
                Cow::Borrowed(tf)
            } else {
                Cow::Owned(TermFreq::from_text(&entry.content))
            }
        })
        .collect();

    let mut token_index: HashMap<&str, Vec<(usize, usize)>> = HashMap::new();
    for (idx, tf) in term_freqs.iter().enumerate() {
        if tf.magnitude() == 0.0 {
            continue;
        }
        for (token, &count) in tf.counts() {
            token_index.entry(token.as_str()).or_default().push((idx, count));
        }
    }

    let mut dot_accum: Vec<f32> = vec![0.0; n];
    for i in 0..n {
        let mag_i = term_freqs[i].magnitude();
        if mag_i == 0.0 {
            continue;
        }

        for (token, &count_i) in term_freqs[i].counts() {
            if let Some(postings) = token_index.get(token.as_str()) {
                let count_i_f = count_i as f32;
                for &(j, count_j) in postings.iter().rev() {
                    if j <= i {
                        break;
                    }
                    if dot_accum[j] == 0.0 {
                        touched.push(j);
                    }
                    dot_accum[j] += count_i_f * count_j as f32;
                }
            }
        }

        touched.sort_unstable();
        let from = &valid_entries[i].2;
        for &j in &touched {
            let dot = dot_accum[j];
            dot_accum[j] = 0.0;
            let mag_j = term_freqs[j].magnitude();
            if dot > 0.0 && mag_j > 0.0 {
                let sim = dot / (mag_i * mag_j);
                if sim > 0.45 && sim <= 0.95 {
                    let to = &valid_entries[j].2;
                    if from != to {
                        graph.edges.push(BrainEdge {
                            from: from.clone(),
                            to: to.clone(),
                            kind: EdgeKind::Related,
                            weight: sim,
                        });
                    }
                }
            }
        }
        touched.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::graph::BrainNode;
    use crate::brain::graph::NodeKind;
    use crate::memory::store::MemoryEntry;
    use crate::memory::MemoryTier;
    use chrono::Utc;
    use std::time::Instant;

    fn make_node(id: &str, tags: Vec<String>) -> BrainNode {
        BrainNode {
            id: id.into(),
            label: id.into(),
            kind: NodeKind::Memory,
            tier: None,
            importance: 0.8,
            access_count: 0,
            tags,
            created_at: Utc::now(),
            description: None,
            evidence: None,
        }
    }

    /// Reference pairwise implementation mirroring the original `build_edges` logic.
    fn build_edges_pairwise_reference(
        graph: &mut BrainGraph,
        memory: &Memory,
        id_map: &HashMap<String, String>,
    ) {
        let node_ids: HashSet<String> = graph.nodes.iter().map(|n| n.id.clone()).collect();
        let mapped = |id: &str| id_map.get(id).cloned().unwrap_or_else(|| id.to_string());

        let valid_entries: Vec<&_> = memory
            .entries
            .iter()
            .filter(|e| node_ids.contains(&mapped(&e.id)))
            .collect();

        for i in 0..valid_entries.len() {
            for j in (i + 1)..valid_entries.len() {
                let a: HashSet<&String> = valid_entries[i].tags.iter().collect();
                let b: HashSet<&String> = valid_entries[j].tags.iter().collect();
                let shared = a.intersection(&b).count();
                if shared >= 2 {
                    let from = mapped(&valid_entries[i].id);
                    let to = mapped(&valid_entries[j].id);
                    if from != to {
                        graph.edges.push(BrainEdge {
                            from,
                            to,
                            kind: EdgeKind::Related,
                            weight: (0.4 + 0.1 * shared as f32).min(1.0),
                        });
                    }
                }
            }
        }

        for i in 0..valid_entries.len() {
            for j in (i + 1)..valid_entries.len() {
                let ta = crate::memory::search::tokenize(&valid_entries[i].content);
                let tb = crate::memory::search::tokenize(&valid_entries[j].content);
                let sim = crate::memory::search::cosine_similarity(&ta, &tb);
                if sim > 0.45 && sim <= 0.95 {
                    let from = mapped(&valid_entries[i].id);
                    let to = mapped(&valid_entries[j].id);
                    if from != to {
                        graph.edges.push(BrainEdge {
                            from,
                            to,
                            kind: EdgeKind::Related,
                            weight: sim,
                        });
                    }
                }
            }
        }
    }

    fn assert_edges_eq(actual: &[BrainEdge], expected: &[BrainEdge]) {
        assert_eq!(
            actual.len(),
            expected.len(),
            "edge count mismatch: actual={} expected={}",
            actual.len(),
            expected.len()
        );
        for (idx, (a, e)) in actual.iter().zip(expected.iter()).enumerate() {
            assert_eq!(a.from, e.from, "edge[{idx}].from mismatch");
            assert_eq!(a.to, e.to, "edge[{idx}].to mismatch");
            assert_eq!(a.kind, e.kind, "edge[{idx}].kind mismatch");
            assert!(
                (a.weight - e.weight).abs() < 1e-6,
                "edge[{idx}].weight mismatch: actual={} expected={}",
                a.weight,
                e.weight
            );
        }
    }

    #[test]
    fn shared_tags_create_related_edge() {
        let mut memory = Memory::default();
        let mut e1 = MemoryEntry::new("alpha architecture rule", MemoryTier::ShortTerm);
        e1.tags = vec!["arch".into(), "rule".into()];
        let mut e2 = MemoryEntry::new("beta architecture rule", MemoryTier::ShortTerm);
        e2.tags = vec!["arch".into(), "rule".into()];
        memory.entries.push(e1.clone());
        memory.entries.push(e2.clone());

        let mut graph = BrainGraph::default();
        graph.nodes.push(make_node(&e1.id, e1.tags.clone()));
        graph.nodes.push(make_node(&e2.id, e2.tags.clone()));

        build_edges(&mut graph, &memory, &[], &HashMap::new());
        assert!(graph.edges.iter().any(|e| e.kind == EdgeKind::Related));
    }

    #[test]
    fn inverted_index_matches_pairwise_on_edge_cases() {
        let mut memory = Memory::default();
        let mut id_map = HashMap::new();

        // e0 & e1: overlapping tags AND moderate token-overlap similarity (0.45 < sim <= 0.95)
        let mut e0 = MemoryEntry::new("rust memory graph indexing pipeline", MemoryTier::LongTerm);
        e0.id = "m0".into();
        e0.tags = vec!["rust".into(), "graph".into(), "perf".into()];

        let mut e1 = MemoryEntry::new("rust memory graph builder cache", MemoryTier::LongTerm);
        e1.id = "m1".into();
        e1.tags = vec!["rust".into(), "graph".into()];

        // e2: duplicate tags on a single entry (only 1 unique shared tag with e0/e1 -> no tag edge)
        let mut e2 = MemoryEntry::new("totally unrelated database migration notes", MemoryTier::LongTerm);
        e2.id = "m2".into();
        e2.tags = vec!["rust".into(), "rust".into(), "rust".into()];

        // e3: empty content and punctuation-only / single-char content (zero tokens)
        let mut e3 = MemoryEntry::new("", MemoryTier::LongTerm);
        e3.id = "m3".into();
        e3.tags = vec!["rust".into(), "perf".into()];

        let mut e4 = MemoryEntry::new("a ! @ # b", MemoryTier::LongTerm);
        e4.id = "m4".into();
        e4.tags = vec!["rust".into(), "perf".into()];

        // e5: collapsed duplicate ID pointing to m0 -> must not emit self-edge m0->m0,
        // but must emit edges to other nodes (e.g. m1) identically to pairwise
        let mut e5 = MemoryEntry::new("rust memory graph indexing pipeline extra", MemoryTier::LongTerm);
        e5.id = "m5_dup".into();
        e5.tags = vec!["rust".into(), "graph".into(), "perf".into()];
        id_map.insert("m5_dup".into(), "m0".into());

        // e6: identical content to e0 (sim == 1.0 > 0.95 -> excluded from similarity edge)
        let mut e6 = MemoryEntry::new("rust memory graph indexing pipeline", MemoryTier::LongTerm);
        e6.id = "m6".into();
        e6.tags = vec!["only_one".into()];

        // e7: filtered-out entry not present in graph.nodes
        let mut e7 = MemoryEntry::new("rust memory graph indexing pipeline", MemoryTier::LongTerm);
        e7.id = "m7_missing".into();
        e7.tags = vec!["rust".into(), "graph".into()];

        let entries = vec![e0, e1, e2, e3, e4, e5, e6, e7];
        memory.entries = entries;

        let mut base_graph = BrainGraph::default();
        for id in ["m0", "m1", "m2", "m3", "m4", "m6"] {
            base_graph.nodes.push(make_node(id, vec![]));
        }

        let mut expected_graph = base_graph.clone();
        build_edges_pairwise_reference(&mut expected_graph, &memory, &id_map);

        let mut actual_graph = base_graph.clone();
        build_edges(&mut actual_graph, &memory, &[], &id_map);
        assert_edges_eq(&actual_graph.edges, &expected_graph.edges);

        // Also verify precomputed TermFreq path produces identical edges
        let precomputed: Vec<Option<TermFreq>> = memory
            .entries
            .iter()
            .map(|e| Some(TermFreq::from_text(&e.content)))
            .collect();
        let mut precomputed_graph = base_graph;
        build_edges_with_term_freqs(
            &mut precomputed_graph,
            &memory,
            &[],
            &id_map,
            Some(&precomputed),
        );
        assert_edges_eq(&precomputed_graph.edges, &expected_graph.edges);

        // Sanity checks on key edge cases
        assert!(
            !actual_graph.edges.iter().any(|e| e.from == e.to),
            "collapsed IDs must never emit self-edges"
        );
        assert!(
            !actual_graph
                .edges
                .iter()
                .any(|e| e.from == "m2" || e.to == "m2"),
            "duplicate single tag must not inflate shared count"
        );
        assert!(
            actual_graph
                .edges
                .iter()
                .any(|e| e.from == "m3" && e.to == "m4" && e.kind == EdgeKind::Related),
            "empty content entries with >= 2 shared tags must still connect"
        );
    }

    #[test]
    fn benchmark_500_entries_rebuild_latency() {
        const N: usize = 500;
        let topics = [
            "authentication oauth token refresh session expiry",
            "database migration postgres schema index vacuum",
            "consensus raft leader election heartbeat quorum",
            "rendering canvas layout viewport shader frame",
            "compiler parser lexer ast bytecode optimizer",
            "networking socket tls handshake packet router",
            "scheduler worker thread pool channel backpressure",
            "telemetry metrics tracing span histogram export",
            "caching lru eviction ttl invalidation shard",
            "encryption cipher nonce keypair signature verify",
        ];
        let tag_pool = [
            "arch", "perf", "security", "db", "net", "runtime", "compiler", "cache", "crypto",
            "observability",
        ];

        let mut memory = Memory::default();
        let mut base_graph = BrainGraph::default();

        for i in 0..N {
            let topic_a = topics[i % topics.len()];
            let topic_b = topics[(i / 10 + 3) % topics.len()];
            let content = format!(
                "entry_{i} guideline for {topic_a} with variant_{} and notes on {}",
                i % 25,
                if i % 4 == 0 { topic_b } else { "isolated module detail" }
            );
            let mut entry = MemoryEntry::new(content, MemoryTier::LongTerm);
            entry.id = format!("mem-{i:04}");
            entry.tags = vec![
                tag_pool[i % tag_pool.len()].into(),
                tag_pool[(i / 7 + 1) % tag_pool.len()].into(),
                format!("group-{}", i % 30),
            ];
            base_graph.nodes.push(make_node(&entry.id, entry.tags.clone()));
            memory.entries.push(entry);
        }

        let id_map = HashMap::new();

        let t_base = Instant::now();
        let mut base_edges_graph = base_graph.clone();
        build_edges_pairwise_reference(&mut base_edges_graph, &memory, &id_map);
        let base_elapsed = t_base.elapsed();

        let t0 = Instant::now();
        let mut opt_graph = base_graph.clone();
        build_edges(&mut opt_graph, &memory, &[], &id_map);
        let opt_elapsed = t0.elapsed();

        let t1 = Instant::now();
        let precomputed: Vec<Option<TermFreq>> = memory
            .entries
            .iter()
            .map(|e| Some(TermFreq::from_text(&e.content)))
            .collect();
        let mut pre_graph = base_graph;
        build_edges_with_term_freqs(&mut pre_graph, &memory, &[], &id_map, Some(&precomputed));
        let pre_elapsed = t1.elapsed();

        assert_edges_eq(&opt_graph.edges, &base_edges_graph.edges);
        assert_edges_eq(&pre_graph.edges, &base_edges_graph.edges);
        assert!(
            !opt_graph.edges.is_empty(),
            "synthetic 500-entry dataset should produce related edges"
        );

        let speedup = base_elapsed.as_secs_f64() / opt_elapsed.as_secs_f64().max(1e-9);
        eprintln!(
            "[bench 500 entries] pairwise={:?}, build_edges={:?} ({speedup:.1}x faster), precomputed={:?}, edges={}",
            base_elapsed,
            opt_elapsed,
            pre_elapsed,
            opt_graph.edges.len()
        );

        // Guard against regressions: inverted-index rebuild must beat pairwise baseline
        assert!(
            opt_elapsed < base_elapsed,
            "expected inverted-index build_edges ({opt_elapsed:?}) to be faster than pairwise ({base_elapsed:?})"
        );
        assert!(
            opt_elapsed.as_secs_f64() < 2.0,
            "500-entry build_edges took too long: {opt_elapsed:?}"
        );
    }
}
