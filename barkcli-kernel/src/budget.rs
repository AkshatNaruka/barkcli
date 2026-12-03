//! Token / USD / wall-time budgets enforced across sub-agent trees (spec §3.7).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::event::Usage;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Price {
    pub usd_per_m_uncached: f64,
    pub usd_per_m_cached: f64,
    pub usd_per_m_output: f64,
}

impl Price {
    pub fn cost(&self, u: &Usage) -> f64 {
        (u.input_uncached as f64 * self.usd_per_m_uncached
            + u.input_cached as f64 * self.usd_per_m_cached
            + u.output as f64 * self.usd_per_m_output)
            / 1_000_000.0
    }
}

#[derive(Debug, Clone, Default)]
pub struct PriceTable {
    pub version: String,
    prices: HashMap<String, Price>,
}

impl PriceTable {
    pub fn new(version: impl Into<String>) -> Self {
        Self { version: version.into(), prices: HashMap::new() }
    }
    pub fn insert(&mut self, model: impl Into<String>, price: Price) {
        self.prices.insert(model.into(), price);
    }
    pub fn get(&self, model: &str) -> Option<Price> {
        self.prices.get(model).copied()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BudgetLimits {
    pub usd: Option<f64>,
    pub total_tokens: Option<u64>,
    pub wall: Option<Duration>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BudgetExceeded {
    Usd { spent: f64, limit: f64 },
    Tokens { used: u64, limit: u64 },
    Wall { elapsed_ms: u64, limit_ms: u64 },
}

#[derive(Debug, Default, Clone, Copy)]
struct Spent {
    usd: f64,
    tokens: u64,
}

#[derive(Debug)]
struct Node {
    parent: Option<Arc<Node>>,
    limits: BudgetLimits,
    started: Instant,
    spent: Mutex<Spent>,
}

impl Node {
    fn spent(&self) -> Spent {
        self.spent.lock().map(|s| *s).unwrap_or_default()
    }

    fn exceeded(&self) -> Option<BudgetExceeded> {
        let s = self.spent();
        if let Some(limit) = self.limits.usd {
            if s.usd > limit {
                return Some(BudgetExceeded::Usd { spent: s.usd, limit });
            }
        }
        if let Some(limit) = self.limits.total_tokens {
            if s.tokens > limit {
                return Some(BudgetExceeded::Tokens { used: s.tokens, limit });
            }
        }
        if let Some(limit) = self.limits.wall {
            let elapsed = self.started.elapsed();
            if elapsed > limit {
                return Some(BudgetExceeded::Wall {
                    elapsed_ms: u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
                    limit_ms: u64::try_from(limit.as_millis()).unwrap_or(u64::MAX),
                });
            }
        }
        None
    }
}

#[derive(Debug, Clone)]
pub struct BudgetLedger {
    node: Arc<Node>,
}

impl BudgetLedger {
    pub fn root(limits: BudgetLimits) -> Self {
        Self { node: Arc::new(Node { parent: None, limits, started: Instant::now(), spent: Mutex::new(Spent::default()) }) }
    }

    pub fn child(&self, limits: BudgetLimits) -> Self {
        Self {
            node: Arc::new(Node {
                parent: Some(Arc::clone(&self.node)),
                limits,
                started: Instant::now(),
                spent: Mutex::new(Spent::default()),
            }),
        }
    }

    pub fn charge(&self, usage: &Usage, usd: f64) {
        let tokens = usage.input_uncached + usage.input_cached + usage.output;
        let mut cur: Option<&Arc<Node>> = Some(&self.node);
        while let Some(node) = cur {
            if let Ok(mut s) = node.spent.lock() {
                s.usd += usd;
                s.tokens = s.tokens.saturating_add(tokens);
            }
            cur = node.parent.as_ref();
        }
    }

    pub fn spent(&self) -> (f64, u64) {
        let s = self.node.spent();
        (s.usd, s.tokens)
    }

    pub fn check(&self) -> Option<BudgetExceeded> {
        let mut cur: Option<&Arc<Node>> = Some(&self.node);
        while let Some(node) = cur {
            if let Some(ex) = node.exceeded() {
                return Some(ex);
            }
            cur = node.parent.as_ref();
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(uncached: u64, cached: u64, output: u64) -> Usage {
        Usage { input_uncached: uncached, input_cached: cached, output }
    }

    #[test]
    fn price_math_per_million_tokens() {
        // DeepSeek V4.1 Flash list prices from the evidence ledger (§4): $0.15 miss, $0.003 hit, $0.60 output.
        let p = Price { usd_per_m_uncached: 0.15, usd_per_m_cached: 0.003, usd_per_m_output: 0.60 };
        let cost = p.cost(&usage(1_000_000, 10_000_000, 500_000));
        assert!((cost - (0.15 + 0.03 + 0.30)).abs() < 1e-9, "{cost}");
    }

    #[test]
    fn child_charges_roll_up_to_ancestors() {
        let root = BudgetLedger::root(BudgetLimits::default());
        let turn = root.child(BudgetLimits::default());
        let sub = turn.child(BudgetLimits::default());
        sub.charge(&usage(100, 50, 10), 0.5);
        turn.charge(&usage(1, 0, 0), 0.25);
        assert_eq!(sub.spent(), (0.5, 160));
        assert_eq!(turn.spent(), (0.75, 161));
        assert_eq!(root.spent(), (0.75, 161));
    }

    #[test]
    fn ancestor_limit_stops_descendants() {
        let root = BudgetLedger::root(BudgetLimits { usd: Some(1.0), ..Default::default() });
        let sub = root.child(BudgetLimits::default()).child(BudgetLimits::default());
        sub.charge(&usage(0, 0, 0), 0.6);
        assert_eq!(sub.check(), None);
        sub.charge(&usage(0, 0, 0), 0.6);
        assert!(matches!(sub.check(), Some(BudgetExceeded::Usd { limit, .. }) if limit == 1.0));
    }

    #[test]
    fn token_and_wall_limits() {
        let tokens = BudgetLedger::root(BudgetLimits { total_tokens: Some(100), ..Default::default() });
        tokens.charge(&usage(60, 30, 20), 0.0);
        assert!(matches!(tokens.check(), Some(BudgetExceeded::Tokens { used: 110, limit: 100 })));
        let wall = BudgetLedger::root(BudgetLimits { wall: Some(Duration::from_millis(1)), ..Default::default() });
        std::thread::sleep(Duration::from_millis(5));
        assert!(matches!(wall.check(), Some(BudgetExceeded::Wall { .. })));
    }

    #[test]
    fn price_table_lookup() {
        let mut t = PriceTable::new("2026-12-03");
        t.insert("deepseek-v4-flash", Price { usd_per_m_uncached: 0.15, usd_per_m_cached: 0.003, usd_per_m_output: 0.60 });
        assert!(t.get("deepseek-v4-flash").is_some());
        assert!(t.get("unknown").is_none());
        assert_eq!(t.version, "2026-12-03");
    }
}
