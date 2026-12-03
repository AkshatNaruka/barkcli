//! Per-session reader: catch up from the log, follow the bus, and resume from
//! the log after eviction — never a gap, never a duplicate (spec §3.2).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use crate::bus::{Bus, Subscription};
use crate::error::Result;
use crate::event::{Event, Seq, SessionId};
use crate::log::EventLog;

pub struct SessionStream {
    db: PathBuf,
    bus: Bus,
    session: SessionId,
    last_seq: Seq,
    sub: Subscription,
    backlog: VecDeque<Event>,
}

impl SessionStream {
    pub fn open(db: &Path, bus: &Bus, session: &str, after: Seq) -> Result<Self> {
        // Subscribe first so nothing committed after the log read is missed.
        let sub = bus.subscribe(Some(session.to_string()));
        let backlog: VecDeque<Event> = EventLog::open_read_only(db)?.read(session, after, usize::MAX)?.into();
        Ok(Self {
            db: db.to_path_buf(),
            bus: bus.clone(),
            session: session.to_string(),
            last_seq: after,
            sub,
            backlog,
        })
    }

    pub fn last_seq(&self) -> Seq {
        self.last_seq
    }

    pub async fn next(&mut self) -> Result<Event> {
        loop {
            if let Some(ev) = self.backlog.pop_front() {
                if ev.seq == self.last_seq + 1 {
                    self.last_seq = ev.seq;
                    return Ok(ev);
                }
                if ev.seq <= self.last_seq {
                    continue;
                }
                // A hole in the backlog: re-read from the log.
                self.backlog.clear();
                self.refill()?;
                continue;
            }
            match self.sub.recv().await {
                Some(ev) if ev.seq <= self.last_seq => continue,
                Some(ev) if ev.seq == self.last_seq + 1 => {
                    self.last_seq = ev.seq;
                    return Ok((*ev).clone());
                }
                Some(_) => self.refill()?,
                None => {
                    // Evicted for falling behind: resubscribe, then catch up from the log.
                    self.sub = self.bus.subscribe(Some(self.session.clone()));
                    self.refill()?;
                }
            }
        }
    }

    fn refill(&mut self) -> Result<()> {
        let events = EventLog::open_read_only(&self.db)?.read(&self.session, self.last_seq, usize::MAX)?;
        self.backlog.extend(events);
        Ok(())
    }
}
