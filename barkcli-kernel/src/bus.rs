//! Live fan-out. Encode once, one bounded queue per subscriber; a subscriber
//! that falls behind is evicted and resumes from the log. The publisher never
//! blocks (spec §3.2, evidence K17).

use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::mpsc;

use crate::event::{Event, SessionId};

struct Sub {
    session: Option<SessionId>,
    tx: mpsc::Sender<Arc<Event>>,
}

struct Inner {
    next_id: u64,
    subs: Vec<Sub>,
}

#[derive(Clone)]
pub struct Bus {
    inner: Arc<Mutex<Inner>>,
    capacity: usize,
}

pub struct Subscription {
    pub id: u64,
    rx: mpsc::Receiver<Arc<Event>>,
}

impl Subscription {
    /// `None` means this subscription was evicted (or the bus is gone):
    /// resubscribe and catch up from the log.
    pub async fn recv(&mut self) -> Option<Arc<Event>> {
        self.rx.recv().await
    }

    pub fn try_recv(&mut self) -> Option<Arc<Event>> {
        self.rx.try_recv().ok()
    }
}

impl Bus {
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner { next_id: 1, subs: Vec::new() })),
            capacity: capacity.max(1),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        match self.inner.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    pub fn subscribe(&self, session: Option<SessionId>) -> Subscription {
        let (tx, rx) = mpsc::channel(self.capacity);
        let mut inner = self.lock();
        let id = inner.next_id;
        inner.next_id += 1;
        inner.subs.push(Sub { session, tx });
        Subscription { id, rx }
    }

    /// Deliver events to matching subscribers. Never awaits; returns how many
    /// subscribers were evicted because their queue was full or closed.
    pub fn publish(&self, events: &[Event]) -> usize {
        let arcs: Vec<Arc<Event>> = events.iter().cloned().map(Arc::new).collect();
        let mut inner = self.lock();
        let before = inner.subs.len();
        inner.subs.retain(|sub| {
            for ev in &arcs {
                if let Some(s) = &sub.session {
                    if s != &ev.session_id {
                        continue;
                    }
                }
                if sub.tx.try_send(Arc::clone(ev)).is_err() {
                    return false;
                }
            }
            true
        });
        before - inner.subs.len()
    }

    pub fn subscriber_count(&self) -> usize {
        self.lock().subs.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(session: &str, seq: u64) -> Event {
        Event { session_id: session.into(), seq, ts_ms: 0, kind: "user/message".into(), ver: 1, ignorable: false, payload: serde_json::json!({"text": "x"}) }
    }

    #[tokio::test]
    async fn filters_by_session() {
        let bus = Bus::new(8);
        let mut a = bus.subscribe(Some("a".into()));
        let mut all = bus.subscribe(None);
        bus.publish(&[ev("b", 1), ev("a", 1)]);
        assert_eq!(a.recv().await.unwrap().session_id, "a");
        assert!(a.try_recv().is_none());
        assert_eq!(all.recv().await.unwrap().session_id, "b");
        assert_eq!(all.recv().await.unwrap().session_id, "a");
    }

    #[tokio::test]
    async fn slow_subscriber_is_evicted_and_publisher_never_blocks() {
        let bus = Bus::new(2);
        let mut slow = bus.subscribe(None);
        let mut fast = bus.subscribe(None);
        let mut evicted = 0;
        for seq in 1..=5 {
            evicted += bus.publish(&[ev("s", seq)]); // synchronous: cannot block
            assert_eq!(fast.recv().await.unwrap().seq, seq);
        }
        assert_eq!(evicted, 1);
        assert_eq!(bus.subscriber_count(), 1);
        // The evicted stream drains what it had, then ends.
        assert_eq!(slow.recv().await.unwrap().seq, 1);
        assert_eq!(slow.recv().await.unwrap().seq, 2);
        assert!(slow.recv().await.is_none());
    }

    #[test]
    fn zero_capacity_is_clamped() {
        let bus = Bus::new(0);
        let _s = bus.subscribe(None);
        assert_eq!(bus.publish(&[ev("s", 1)]), 0);
    }
}
