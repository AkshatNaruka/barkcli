//! Registrations are reversible: every register returns a Disposer, and
//! dispose waits for in-flight calls to finish (spec §3.5, evidence K15).

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use tokio::sync::Notify;

use crate::cancel::{CancelCause, CancelScope};
use crate::error::{KernelError, Result};
use crate::tool::Tool;

struct InFlight {
    count: AtomicUsize,
    idle: Notify,
}

pub struct InFlightGuard {
    inflight: Arc<InFlight>,
    scope: CancelScope,
}

impl InFlightGuard {
    /// Cancelled (cause `Disposed`) when the registration is disposed.
    pub fn scope(&self) -> &CancelScope {
        &self.scope
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if self.inflight.count.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.inflight.idle.notify_waiters();
        }
    }
}

struct Entry {
    tool: Arc<dyn Tool>,
    inflight: Arc<InFlight>,
    scope: CancelScope,
}

#[derive(Default)]
pub struct Registry {
    tools: Mutex<HashMap<String, Entry>>,
}

impl Registry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Entry>> {
        match self.tools.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    pub fn register(self: &Arc<Self>, tool: Arc<dyn Tool>) -> Result<Disposer> {
        let name = tool.name().to_string();
        let mut tools = self.lock();
        if tools.contains_key(&name) {
            return Err(KernelError::AlreadyRegistered(name));
        }
        let inflight = Arc::new(InFlight { count: AtomicUsize::new(0), idle: Notify::new() });
        let scope = CancelScope::root();
        tools.insert(name.clone(), Entry { tool, inflight: Arc::clone(&inflight), scope: scope.clone() });
        Ok(Disposer { registry: Arc::downgrade(self), name: Some(name), inflight, scope })
    }

    pub fn get(&self, name: &str) -> Option<(Arc<dyn Tool>, InFlightGuard)> {
        let tools = self.lock();
        let entry = tools.get(name)?;
        entry.inflight.count.fetch_add(1, Ordering::SeqCst);
        Some((
            Arc::clone(&entry.tool),
            InFlightGuard { inflight: Arc::clone(&entry.inflight), scope: entry.scope.clone() },
        ))
    }

    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.lock().keys().cloned().collect();
        names.sort();
        names
    }

    fn remove(&self, name: &str) {
        self.lock().remove(name);
    }
}

pub struct Disposer {
    registry: Weak<Registry>,
    name: Option<String>,
    inflight: Arc<InFlight>,
    scope: CancelScope,
}

impl Disposer {
    /// Unregister, cancel in-flight calls, then wait until they have finished
    /// (spec §3.5: unregister → cancel → await).
    pub async fn dispose(mut self) {
        if let (Some(name), Some(reg)) = (self.name.take(), self.registry.upgrade()) {
            reg.remove(&name);
        }
        self.scope.cancel(CancelCause::Disposed);
        loop {
            // Created before the check: notify_waiters reaches futures created earlier.
            let notified = self.inflight.idle.notified();
            if self.inflight.count.load(Ordering::SeqCst) == 0 {
                break;
            }
            notified.await;
        }
    }
}

impl Drop for Disposer {
    fn drop(&mut self) {
        if let (Some(name), Some(reg)) = (self.name.take(), self.registry.upgrade()) {
            reg.remove(&name);
        }
        self.scope.cancel(CancelCause::Disposed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cancel::CancelScope;
    use crate::tool::{BoxFut, Tool};
    use serde_json::Value;
    use std::time::Duration;

    struct Named(&'static str);
    impl Tool for Named {
        fn name(&self) -> &str {
            self.0
        }
        fn call<'a>(&'a self, _args: &'a Value, _scope: &'a CancelScope) -> BoxFut<'a, std::result::Result<String, String>> {
            Box::pin(async { Ok("ok".to_string()) })
        }
    }

    #[test]
    fn register_get_and_reject_duplicates() {
        let r = Registry::new();
        let _d = r.register(Arc::new(Named("read"))).unwrap();
        assert!(r.get("read").is_some());
        assert!(matches!(r.register(Arc::new(Named("read"))), Err(KernelError::AlreadyRegistered(_))));
        assert_eq!(r.names(), vec!["read".to_string()]);
    }

    #[test]
    fn dropping_disposer_unregisters() {
        let r = Registry::new();
        let d = r.register(Arc::new(Named("read"))).unwrap();
        drop(d);
        assert!(r.get("read").is_none());
    }

    #[tokio::test]
    async fn dispose_waits_for_in_flight_calls() {
        let r = Registry::new();
        let d = r.register(Arc::new(Named("bash"))).unwrap();
        let (_tool, guard) = r.get("bash").unwrap();
        let released = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&released);
        let holder = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
            drop(guard);
        });
        d.dispose().await;
        assert!(released.load(std::sync::atomic::Ordering::SeqCst), "dispose returned before the in-flight call finished");
        assert!(r.get("bash").is_none(), "new calls must not find a disposed tool");
        holder.await.unwrap();
    }
}
