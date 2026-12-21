use std::collections::HashMap;

use super::embeddings::EmbeddingEngine;
use super::store::MemoryEntry;
use super::tiers::TierManager;

/// Hybrid lexical search combining BM25 keyword matching + TF-IDF cosine
/// similarity. There is no neural/embedding model here: similarity is purely
/// token-overlap based on the query's terms.
///
/// Strategy:
/// 1. BM25 catches exact keyword matches (fast, precise)
/// 2. TF-IDF cosine similarity adds lexical term-weight overlap
/// 3. Results are combined with configurable weights
/// 4. Tier and recency boost applied as final ranking
pub fn search_memories<'a>(
    entries: &'a [MemoryEntry],
    query: &str,
    top: usize,
) -> Vec<&'a MemoryEntry> {
    search_memories_scored(entries, query, top).into_iter().map(|(e, _)| e).collect()
}

/// [`search_memories`] with each hit's final score (best first).
pub fn search_memories_scored<'a>(
    entries: &'a [MemoryEntry],
    query: &str,
    top: usize,
) -> Vec<(&'a MemoryEntry, f32)> {
    if query.is_empty() || entries.is_empty() {
        return Vec::new();
    }

    let query_tokens = tokenize(query);
    if query_tokens.is_empty() {
        return Vec::new();
    }

    // Build engine and embed query
    let texts: Vec<&str> = entries.iter().map(|e| e.content.as_str()).collect();
    let mut engine = EmbeddingEngine::new();
    engine.build_vocabulary(&texts);
    let query_embedding = engine.embed(query);

    // Compute BM25 scores
    let avg_dl = average_document_length(entries);
    let idf = compute_idf(entries, &query_tokens);

    // Score each entry with hybrid approach
    let mut scored: Vec<(&MemoryEntry, f32)> = entries
        .iter()
        .map(|entry| {
            let tokens = tokenize(&entry.content);

            // BM25 score (keyword matching)
            let bm25 = bm25_score(&tokens, &query_tokens, &idf, avg_dl);

            // TF-IDF cosine similarity (lexical token overlap)
            let entry_embedding = engine.embed(&entry.content);
            let lexical = query_embedding.cosine_similarity(&entry_embedding);

            // Hybrid score: 60% BM25 + 40% TF-IDF lexical cosine
            let hybrid = 0.6 * bm25 + 0.4 * lexical;

            // Apply tier and recency boosts
            let tier_boost = TierManager::tier_weight(entry.tier);
            let recency_boost = TierManager::recency_weight(entry.last_accessed);

            let final_score = hybrid * tier_boost * recency_boost;

            (entry, final_score)
        })
        .filter(|(_, score)| *score > 0.001) // Filter near-zero scores
        .collect();

    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(top);
    scored
}

/// Pure BM25 search (for when you want keyword-only matching).
pub fn bm25_search<'a>(entries: &'a [MemoryEntry], query: &str, top: usize) -> Vec<&'a MemoryEntry> {
    if query.is_empty() || entries.is_empty() {
        return Vec::new();
    }

    let query_tokens = tokenize(query);
    if query_tokens.is_empty() {
        return Vec::new();
    }

    let avg_dl = average_document_length(entries);
    let idf = compute_idf(entries, &query_tokens);

    let mut scored: Vec<(&MemoryEntry, f32)> = entries
        .iter()
        .map(|entry| {
            let tokens = tokenize(&entry.content);
            let score = bm25_score(&tokens, &query_tokens, &idf, avg_dl);
            (entry, score)
        })
        .filter(|(_, score)| *score > 0.0)
        .collect();

    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    scored.into_iter().take(top).map(|(e, _)| e).collect()
}

/// Pure lexical TF-IDF cosine search (shared-token similarity only).
pub fn lexical_search<'a>(entries: &'a [MemoryEntry], query: &str, top: usize) -> Vec<&'a MemoryEntry> {
    if query.is_empty() || entries.is_empty() {
        return Vec::new();
    }

    let texts: Vec<&str> = entries.iter().map(|e| e.content.as_str()).collect();
    let mut engine = EmbeddingEngine::new();
    engine.build_vocabulary(&texts);

    let query_embedding = engine.embed(query);

    let mut scored: Vec<(&MemoryEntry, f32)> = entries
        .iter()
        .map(|entry| {
            let entry_embedding = engine.embed(&entry.content);
            let score = query_embedding.cosine_similarity(&entry_embedding);
            (entry, score)
        })
        .filter(|(_, score)| *score > 0.001)
        .collect();

    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    scored.into_iter().take(top).map(|(e, _)| e).collect()
}

/// BM25 scoring function.
fn bm25_score(
    doc_tokens: &[String],
    query_tokens: &[String],
    idf: &HashMap<String, f32>,
    avg_dl: f32,
) -> f32 {
    let k1 = 1.2;
    let b = 0.75;
    let doc_len = doc_tokens.len() as f32;

    // Term frequency for this document
    let mut tf: HashMap<String, usize> = HashMap::new();
    for token in doc_tokens {
        *tf.entry(token.clone()).or_insert(0) += 1;
    }

    let mut score = 0.0;
    for qt in query_tokens {
        if let Some(&tf_val) = tf.get(qt) {
            let idf_val = idf.get(qt).copied().unwrap_or(0.0);
            let numerator = tf_val as f32 * (k1 + 1.0);
            let denominator = tf_val as f32 + k1 * (1.0 - b + b * doc_len / avg_dl);
            score += idf_val * numerator / denominator;
        }
    }

    score
}

/// Compute IDF (inverse document frequency) for query tokens.
fn compute_idf(entries: &[MemoryEntry], query_tokens: &[String]) -> HashMap<String, f32> {
    let n = entries.len() as f32;
    let mut idf = HashMap::new();

    for qt in query_tokens {
        let doc_count = entries
            .iter()
            .filter(|e| tokenize(&e.content).contains(qt))
            .count() as f32;

        // BM25 IDF with floor to avoid negative values
        let idf_val = ((n - doc_count + 0.5) / (doc_count + 0.5) + 1.0).max(0.01);
        idf.insert(qt.clone(), idf_val);
    }

    idf
}

/// Average document length across all entries.
fn average_document_length(entries: &[MemoryEntry]) -> f32 {
    if entries.is_empty() {
        return 0.0;
    }
    let total: usize = entries.iter().map(|e| tokenize(&e.content).len()).sum();
    total as f32 / entries.len() as f32
}

/// Tokenize text into lowercase words.
///
/// Splits on whitespace and punctuation, filters out short tokens.
pub fn tokenize(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|s| s.len() > 1)
        .map(|s| s.to_string())
        .collect()
}

/// Compute cosine similarity between two token vectors.
pub fn cosine_similarity(a: &[String], b: &[String]) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }

    let mut freq_a: HashMap<&str, usize> = HashMap::new();
    for t in a {
        *freq_a.entry(t).or_insert(0) += 1;
    }

    let mut freq_b: HashMap<&str, usize> = HashMap::new();
    for t in b {
        *freq_b.entry(t).or_insert(0) += 1;
    }

    // Dot product
    let mut dot = 0.0;
    for (term, &count_a) in &freq_a {
        if let Some(&count_b) = freq_b.get(term) {
            dot += count_a as f32 * count_b as f32;
        }
    }

    if dot == 0.0 {
        return 0.0;
    }

    // Magnitudes
    let mag_a: f32 = freq_a.values().map(|&c| c as f32 * c as f32).sum::<f32>().sqrt();
    let mag_b: f32 = freq_b.values().map(|&c| c as f32 * c as f32).sum::<f32>().sqrt();

    if mag_a == 0.0 || mag_b == 0.0 {
        return 0.0;
    }

    dot / (mag_a * mag_b)
}

/// Precomputed token frequency vector with cached L2 magnitude.
#[derive(Debug, Clone, Default)]
pub struct TermFreq {
    counts: HashMap<String, usize>,
    magnitude: f32,
}

impl TermFreq {
    /// Tokenize `text` once and compute its term frequency map and L2 magnitude.
    pub fn from_text(text: &str) -> Self {
        let tokens = tokenize(text);
        let mut counts: HashMap<String, usize> = HashMap::new();
        for token in tokens {
            *counts.entry(token).or_insert(0) += 1;
        }
        let magnitude = counts
            .values()
            .map(|&c| {
                let cf = c as f32;
                cf * cf
            })
            .sum::<f32>()
            .sqrt();
        Self { counts, magnitude }
    }

    /// Term frequency counts map.
    pub fn counts(&self) -> &HashMap<String, usize> {
        &self.counts
    }

    /// Cached L2 magnitude of the term frequency vector.
    pub fn magnitude(&self) -> f32 {
        self.magnitude
    }

    /// Returns `true` if this vector contains no tokens.
    pub fn is_empty(&self) -> bool {
        self.counts.is_empty()
    }

    /// Compute cosine similarity against another precomputed [`TermFreq`].
    pub fn cosine_similarity(&self, other: &Self) -> f32 {
        if self.counts.is_empty()
            || other.counts.is_empty()
            || self.magnitude == 0.0
            || other.magnitude == 0.0
        {
            return 0.0;
        }

        let (small, large) = if self.counts.len() <= other.counts.len() {
            (&self.counts, &other.counts)
        } else {
            (&other.counts, &self.counts)
        };

        let mut dot = 0.0f32;
        for (term, &count_a) in small {
            if let Some(&count_b) = large.get(term) {
                dot += count_a as f32 * count_b as f32;
            }
        }

        if dot == 0.0 {
            return 0.0;
        }

        dot / (self.magnitude * other.magnitude)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::store::MemoryTier;

    fn make_entry(content: &str) -> MemoryEntry {
        MemoryEntry::new(content, MemoryTier::LongTerm)
    }

    #[test]
    fn test_tokenize() {
        let tokens = tokenize("Hello, World! This is a test.");
        assert!(tokens.contains(&"hello".to_string()));
        assert!(tokens.contains(&"world".to_string()));
        assert!(tokens.contains(&"test".to_string()));
        // Single chars filtered out
        assert!(!tokens.contains(&"a".to_string()));
    }

    #[test]
    fn test_hybrid_search() {
        let entries = vec![
            make_entry("Rust is a systems programming language"),
            make_entry("Python is a scripting language"),
            make_entry("JavaScript runs in the browser"),
        ];

        let results = search_memories(&entries, "Rust programming", 2);
        assert!(!results.is_empty());
        // First result should be about Rust
        assert!(results[0].content.contains("Rust"));
    }

    #[test]
    fn test_bm25_search() {
        let entries = vec![
            make_entry("Rust is a systems programming language"),
            make_entry("Python is a scripting language"),
        ];

        let results = bm25_search(&entries, "Rust", 2);
        assert!(!results.is_empty());
        assert!(results[0].content.contains("Rust"));
    }

    #[test]
    fn test_lexical_search() {
        let entries = vec![
            make_entry("The cat sat on the mat"),
            make_entry("Rust is a programming language"),
        ];

        let results = lexical_search(&entries, "cat", 2);
        assert!(!results.is_empty());
        assert!(results[0].content.contains("cat"));
        // Lexical only: "cat" must not match an unrelated entry.
        assert!(!results.iter().any(|e| e.content.contains("Rust")));
    }

    #[test]
    fn test_no_match() {
        let entries = vec![
            make_entry("Rust is a systems language"),
            make_entry("Python is a scripting language"),
        ];

        let results = search_memories(&entries, "quantum computing", 5);
        assert!(results.is_empty());
    }

    #[test]
    fn test_empty() {
        let results = search_memories(&[], "test", 5);
        assert!(results.is_empty());
    }

    #[test]
    fn test_cosine_similarity() {
        let a = tokenize("hello world foo");
        let b = tokenize("hello world bar");
        let sim = cosine_similarity(&a, &b);
        assert!(sim > 0.5); // High similarity (2/3 overlap)
    }

    #[test]
    fn test_cosine_no_overlap() {
        let a = tokenize("hello world");
        let b = tokenize("foo bar baz");
        let sim = cosine_similarity(&a, &b);
        assert_eq!(sim, 0.0);
    }

    #[test]
    fn test_term_freq_cosine_matches_pairwise() {
        let pairs = [
            ("hello world foo", "hello world bar"),
            ("rust rust memory graph", "rust graph storage"),
            ("identical content here", "identical content here"),
            ("alpha beta", "gamma delta"),
            ("", "non empty"),
            ("a b c !@#", "hello world"),
            ("", ""),
        ];
        for (text_a, text_b) in pairs {
            let ta = tokenize(text_a);
            let tb = tokenize(text_b);
            let expected = cosine_similarity(&ta, &tb);
            let tf_a = TermFreq::from_text(text_a);
            let tf_b = TermFreq::from_text(text_b);
            let actual = tf_a.cosine_similarity(&tf_b);
            assert!(
                (actual - expected).abs() < 1e-6,
                "mismatch for ({text_a:?}, {text_b:?}): expected {expected}, got {actual}"
            );
        }
    }
}
