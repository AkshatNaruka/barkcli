//! The only retry owner (spec §3.6, evidence K12). Provider adapters make
//! exactly one attempt; callers log `llm/retry` before sleeping.

use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCode {
    RateLimited,
    Overloaded,
    Timeout,
    Network,
    ContextOverflow,
    Auth,
    InvalidRequest,
    Other,
}

impl FailureCode {
    pub fn is_retryable(self) -> bool {
        matches!(self, FailureCode::RateLimited | FailureCode::Overloaded | FailureCode::Timeout | FailureCode::Network)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmFailure {
    pub code: FailureCode,
    pub status: Option<u16>,
    pub retry_after_ms: Option<u64>,
    pub request_id: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub base: Duration,
    pub max_delay: Duration,
    pub jitter: f64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self { max_retries: 2, base: Duration::from_millis(500), max_delay: Duration::from_secs(10), jitter: 0.1 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryDecision {
    Retry { delay: Duration },
    GiveUp,
}

impl RetryPolicy {
    pub fn decide(&self, retry_number: u32, failure: &LlmFailure, unit: f64) -> RetryDecision {
        if retry_number == 0 || retry_number > self.max_retries || !failure.code.is_retryable() {
            return RetryDecision::GiveUp;
        }
        let factor = 2u32.saturating_pow(retry_number - 1);
        let mut delay = self.base.saturating_mul(factor).min(self.max_delay);
        if let Some(ms) = failure.retry_after_ms {
            delay = delay.max(Duration::from_millis(ms)).min(self.max_delay);
            return RetryDecision::Retry { delay };
        }
        let unit = unit.clamp(0.0, 1.0);
        let scale = 1.0 + self.jitter * (2.0 * unit - 1.0);
        let jittered = delay.mul_f64(scale.max(0.0)).min(self.max_delay);
        RetryDecision::Retry { delay: jittered }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(code: FailureCode, retry_after_ms: Option<u64>) -> LlmFailure {
        LlmFailure { code, status: Some(429), retry_after_ms, request_id: Some("req-1".into()), message: "x".into() }
    }

    #[test]
    fn exponential_backoff_without_jitter() {
        let p = RetryPolicy { jitter: 0.0, ..RetryPolicy::default() };
        let f = failure(FailureCode::RateLimited, None);
        assert_eq!(p.decide(1, &f, 0.5), RetryDecision::Retry { delay: Duration::from_millis(500) });
        assert_eq!(p.decide(2, &f, 0.5), RetryDecision::Retry { delay: Duration::from_millis(1000) });
        assert_eq!(p.decide(3, &f, 0.5), RetryDecision::GiveUp);
    }

    #[test]
    fn non_retryable_codes_give_up_immediately() {
        let p = RetryPolicy::default();
        for code in [FailureCode::Auth, FailureCode::InvalidRequest, FailureCode::ContextOverflow, FailureCode::Other] {
            assert_eq!(p.decide(1, &failure(code, None), 0.5), RetryDecision::GiveUp, "{code:?}");
        }
    }

    #[test]
    fn retry_after_is_honored_but_capped() {
        let p = RetryPolicy { jitter: 0.0, ..RetryPolicy::default() };
        assert_eq!(p.decide(1, &failure(FailureCode::RateLimited, Some(3_000)), 0.5), RetryDecision::Retry { delay: Duration::from_secs(3) });
        assert_eq!(p.decide(1, &failure(FailureCode::RateLimited, Some(60_000)), 0.5), RetryDecision::Retry { delay: Duration::from_secs(10) });
    }

    #[test]
    fn jitter_stays_within_ten_percent() {
        let p = RetryPolicy::default();
        let f = failure(FailureCode::Overloaded, None);
        let RetryDecision::Retry { delay: lo } = p.decide(1, &f, 0.0) else { panic!() };
        let RetryDecision::Retry { delay: hi } = p.decide(1, &f, 0.999_999) else { panic!() };
        assert!(lo >= Duration::from_millis(450) && hi <= Duration::from_millis(550), "{lo:?} {hi:?}");
    }

    #[test]
    fn retry_event_round_trips() {
        let ev = crate::event::CoreEvent::LlmRetry { attempt: 1, delay_ms: 500, failure: failure(FailureCode::Timeout, None) };
        let ne = ev.to_new().unwrap();
        assert_eq!(ne.kind, "llm/retry");
        let logged = crate::event::Event { session_id: "s".into(), seq: 1, ts_ms: 0, kind: ne.kind, ver: ne.ver, ignorable: false, payload: ne.payload };
        assert_eq!(crate::event::CoreEvent::decode(&logged).unwrap(), Some(ev));
    }
}
