//! Single writer actor per database: group commit, then publish (spec §3.1–§3.2).
//! Runs on a dedicated OS thread because SQLite calls block.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use tokio::sync::{mpsc, oneshot};

use crate::bus::Bus;
use crate::error::{KernelError, Result};
use crate::event::{Event, NewEvent, SessionId};
use crate::log::EventLog;
use crate::projection::Projection;

pub const MAX_BATCH: usize = 256;
const QUEUE_CAPACITY: usize = 1024;

enum Cmd {
    Append {
        session: SessionId,
        events: Vec<NewEvent>,
        reply: oneshot::Sender<Result<Vec<Event>>>,
    },
    Barrier {
        reply: oneshot::Sender<Result<()>>,
    },
}

fn drain(rx: &mut mpsc::Receiver<Cmd>, first: Cmd) -> Vec<Cmd> {
    let mut cmds = vec![first];
    while cmds.len() < MAX_BATCH {
        match rx.try_recv() {
            Ok(c) => cmds.push(c),
            Err(_) => break,
        }
    }
    cmds
}

#[derive(Clone)]
pub struct LogWriter {
    tx: mpsc::Sender<Cmd>,
    commits: Arc<AtomicU64>,
}

impl LogWriter {
    pub fn spawn(
        mut log: EventLog,
        mut projections: Vec<Box<dyn Projection>>,
        bus: Bus,
    ) -> Result<(LogWriter, JoinHandle<()>)> {
        log.init_projections(&mut projections)?;
        let (tx, mut rx) = mpsc::channel::<Cmd>(QUEUE_CAPACITY);
        let commits = Arc::new(AtomicU64::new(0));
        let commits_thread = Arc::clone(&commits);
        let handle = std::thread::Builder::new()
            .name("barkcli-log-writer".into())
            .spawn(move || {
                while let Some(first) = rx.blocking_recv() {
                    let mut batch: Vec<(SessionId, Vec<NewEvent>)> = Vec::new();
                    let mut replies: Vec<oneshot::Sender<Result<Vec<Event>>>> = Vec::new();
                    let mut barriers: Vec<oneshot::Sender<Result<()>>> = Vec::new();
                    for cmd in drain(&mut rx, first) {
                        match cmd {
                            Cmd::Append { session, events, reply } => {
                                batch.push((session, events));
                                replies.push(reply);
                            }
                            Cmd::Barrier { reply } => barriers.push(reply),
                        }
                    }
                    if !batch.is_empty() {
                        commit_group(&mut log, &mut projections, &bus, &commits_thread, &batch, replies);
                    }
                    for reply in barriers {
                        let _ = reply.send(log.barrier());
                    }
                }
            })?;
        Ok((LogWriter { tx, commits }, handle))
    }

    pub async fn append(&self, session: impl Into<SessionId>, events: Vec<NewEvent>) -> Result<Vec<Event>> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Cmd::Append { session: session.into(), events, reply })
            .await
            .map_err(|_| KernelError::WriterStopped)?;
        rx.await.map_err(|_| KernelError::WriterStopped)?
    }

    pub async fn barrier(&self) -> Result<()> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Cmd::Barrier { reply })
            .await
            .map_err(|_| KernelError::WriterStopped)?;
        rx.await.map_err(|_| KernelError::WriterStopped)?
    }

    pub fn commits(&self) -> u64 {
        self.commits.load(Ordering::Relaxed)
    }
}

/// Commit the whole group in one transaction; if that fails, retry each
/// append alone so one bad caller cannot fail the others.
fn commit_group(
    log: &mut EventLog,
    projections: &mut [Box<dyn Projection>],
    bus: &Bus,
    commits: &AtomicU64,
    batch: &[(SessionId, Vec<NewEvent>)],
    replies: Vec<oneshot::Sender<Result<Vec<Event>>>>,
) {
    match log.append_batch(batch, projections) {
        Ok(written) => {
            commits.fetch_add(1, Ordering::Relaxed);
            for events in &written {
                bus.publish(events);
            }
            for (reply, events) in replies.into_iter().zip(written) {
                let _ = reply.send(Ok(events));
            }
        }
        Err(_) => {
            for (item, reply) in batch.iter().zip(replies) {
                let result = log.append_batch(std::slice::from_ref(item), projections).map(|mut w| {
                    commits.fetch_add(1, Ordering::Relaxed);
                    let events = w.pop().unwrap_or_default();
                    bus.publish(&events);
                    events
                });
                let _ = reply.send(result.map_err(|e| KernelError::Write(e.to_string())));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drain_collects_up_to_max_batch() {
        let (tx, mut rx) = mpsc::channel::<Cmd>(1024);
        for _ in 0..300 {
            let (reply, _rx) = oneshot::channel();
            tx.try_send(Cmd::Barrier { reply }).unwrap();
        }
        let first = rx.try_recv().unwrap();
        assert_eq!(drain(&mut rx, first).len(), MAX_BATCH);
        let first = rx.try_recv().unwrap();
        assert_eq!(drain(&mut rx, first).len(), 300 - MAX_BATCH);
    }
}
