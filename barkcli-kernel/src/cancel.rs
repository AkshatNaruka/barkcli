//! Cancellation tree: root → session → turn → tool, each with a typed cause
//! (spec §3.3, evidence K11). Hard-killing processes is the exec layer's job;
//! this only signals.

use std::sync::{Arc, Mutex};

use tokio_util::sync::CancellationToken;

pub use crate::event::CancelCause;

#[derive(Clone, Debug)]
pub struct CancelScope {
    token: CancellationToken,
    cause: Arc<Mutex<Option<CancelCause>>>,
}

impl CancelScope {
    pub fn root() -> Self {
        Self { token: CancellationToken::new(), cause: Arc::new(Mutex::new(None)) }
    }

    pub fn child(&self) -> Self {
        Self { token: self.token.child_token(), cause: Arc::new(Mutex::new(None)) }
    }

    /// Cancel this scope and its descendants. The first cause recorded wins.
    pub fn cancel(&self, cause: CancelCause) {
        if let Ok(mut slot) = self.cause.lock() {
            if slot.is_none() {
                *slot = Some(cause);
            }
        }
        self.token.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }

    pub fn cause(&self) -> Option<CancelCause> {
        if !self.token.is_cancelled() {
            return None;
        }
        let own = self.cause.lock().ok().and_then(|slot| slot.clone());
        Some(own.unwrap_or(CancelCause::Parent))
    }

    pub async fn cancelled(&self) {
        self.token.cancelled().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn parent_cancel_propagates_with_parent_cause() {
        let root = CancelScope::root();
        let turn = root.child();
        let tool = turn.child();
        root.cancel(CancelCause::User);
        assert_eq!(root.cause(), Some(CancelCause::User));
        assert_eq!(turn.cause(), Some(CancelCause::Parent));
        assert_eq!(tool.cause(), Some(CancelCause::Parent));
    }

    #[test]
    fn child_cancel_does_not_affect_parent_and_first_cause_wins() {
        let root = CancelScope::root();
        let tool = root.child();
        tool.cancel(CancelCause::Hook { reason: "deny".into() });
        tool.cancel(CancelCause::Budget);
        assert_eq!(tool.cause(), Some(CancelCause::Hook { reason: "deny".into() }));
        assert!(!root.is_cancelled());
        assert_eq!(root.cause(), None);
    }

    #[tokio::test]
    async fn cancelled_future_resolves() {
        let root = CancelScope::root();
        let child = root.child();
        let waiter = tokio::spawn(async move { child.cancelled().await; child.cause() });
        tokio::time::sleep(Duration::from_millis(10)).await;
        root.cancel(CancelCause::Disposed);
        assert_eq!(waiter.await.unwrap(), Some(CancelCause::Parent));
    }
}
