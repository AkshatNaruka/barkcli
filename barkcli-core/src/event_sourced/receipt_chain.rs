//! SHA-256 chained typed receipts (blueprint Phase 0 / P0.1).
//!
//! A command receipt answers "did this command land?"; a *chain* answers the
//! stronger question "has any receipt been rewritten since?". Every accepted
//! command appends one immutable entry whose hash binds:
//!
//! * the previous entry's hash (so removing or reordering entries breaks the chain),
//! * the command identity and type,
//! * the event ids produced by the command, and
//! * the verbatim command payload.
//!
//! The chain is written in the **same transaction** as the events and the
//! receipt, so tests can await a typed receipt instead of polling the board
//! files. `GENESIS_HASH` is the fixed chain head for an empty log.

use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::command::CommandReceipt;
use super::event::EventId;
use super::EventSourcedError;

/// Fixed hash used as `prev_hash` for the first entry.
pub const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// One immutable, typed receipt-chain entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainEntry {
    pub seq: u64,
    pub command_id: String,
    pub command_type: String,
    pub stream_id: String,
    pub result_event_ids: Vec<EventId>,
    pub payload_hash: String,
    pub prev_hash: String,
    pub hash: String,
    pub accepted_at: DateTime<Utc>,
}

/// Canonical bytes hashed for an entry. Field order is fixed and must never
/// change without a version bump (otherwise historical chains stop verifying).
fn canonical_bytes(entry: &ChainEntry) -> Vec<u8> {
    let mut canonical = serde_json::Map::new();
    canonical.insert("seq".into(), serde_json::json!(entry.seq));
    canonical.insert("command_id".into(), serde_json::json!(entry.command_id));
    canonical.insert("command_type".into(), serde_json::json!(entry.command_type));
    canonical.insert("stream_id".into(), serde_json::json!(entry.stream_id));
    canonical.insert(
        "result_event_ids".into(),
        serde_json::json!(entry.result_event_ids),
    );
    canonical.insert("payload_hash".into(), serde_json::json!(entry.payload_hash));
    canonical.insert("prev_hash".into(), serde_json::json!(entry.prev_hash));
    canonical.insert(
        "accepted_at".into(),
        serde_json::json!(entry.accepted_at.to_rfc3339()),
    );
    serde_json::to_vec(&serde_json::Value::Object(canonical))
        .unwrap_or_else(|_| b"{}".to_vec())
}

fn compute_hash(entry: &ChainEntry) -> String {
    let mut bytes = entry.prev_hash.as_bytes().to_vec();
    bytes.extend_from_slice(&canonical_bytes(entry));
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    format!("{:x}", hasher.finalize())
}

fn hash_payload(receipt: &CommandReceipt) -> String {
    let bytes = serde_json::to_vec(&receipt.command_payload).unwrap_or_else(|_| b"null".to_vec());
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    format!("{:x}", hasher.finalize())
}

impl ChainEntry {
    /// Build an entry binding `receipt` to `prev_hash` (pure: no I/O, no clock).
    pub fn new(seq: u64, receipt: &CommandReceipt, prev_hash: &str) -> Self {
        let mut entry = Self {
            seq,
            command_id: receipt.command_id.to_string(),
            command_type: receipt.command_type.clone(),
            stream_id: receipt.stream_id.clone(),
            result_event_ids: receipt.result_event_ids.clone(),
            payload_hash: hash_payload(receipt),
            prev_hash: prev_hash.to_string(),
            hash: String::new(),
            accepted_at: receipt.accepted_at,
        };
        entry.hash = compute_hash(&entry);
        entry
    }

    /// Verify this entry's own hash and its link to `prev_hash`.
    pub fn verify(&self, prev_hash: &str) -> bool {
        self.prev_hash == prev_hash && compute_hash(self) == self.hash
    }

    /// Verify the entire chain structurally: contiguous sequence numbers and
    /// every hash linking to its predecessor.
    pub fn verify_chain(entries: &[Self]) -> Result<(), EventSourcedError> {
        let mut expected_seq = 1;
        let mut prev_hash = GENESIS_HASH.to_string();
        for entry in entries {
            if entry.seq != expected_seq {
                return Err(EventSourcedError::Validation(format!(
                    "receipt chain sequence gap: expected {}, found {}",
                    expected_seq, entry.seq
                )));
            }
            if !entry.verify(&prev_hash) {
                return Err(EventSourcedError::Validation(format!(
                    "receipt chain hash mismatch at seq {}",
                    entry.seq
                )));
            }
            expected_seq += 1;
            prev_hash = entry.hash.clone();
        }
        Ok(())
    }
}

/// Append a receipt entry inside the caller's transaction. The previous head
/// is read from the same transaction, so concurrent writers cannot fork the
/// chain (SQLite serialises them via `BEGIN IMMEDIATE`).
pub(crate) fn append_in_tx(
    conn: &Connection,
    receipt: &CommandReceipt,
) -> Result<ChainEntry, EventSourcedError> {
    let last: Option<String> = conn
        .query_row(
            "SELECT hash FROM receipt_chain ORDER BY seq DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| EventSourcedError::Store(e.to_string()))?;
    let seq: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM receipt_chain",
            [],
            |row| row.get(0),
        )
        .map_err(|e| EventSourcedError::Store(e.to_string()))?;
    let entry = ChainEntry::new(seq as u64, receipt, last.as_deref().unwrap_or(GENESIS_HASH));
    let ids = serde_json::to_string(&entry.result_event_ids).unwrap_or_else(|_| "[]".into());
    conn.execute(
        "INSERT INTO receipt_chain \
         (seq, command_id, command_type, stream_id, result_event_ids, payload_hash, prev_hash, hash, accepted_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            entry.seq,
            entry.command_id,
            entry.command_type,
            entry.stream_id,
            ids,
            entry.payload_hash,
            entry.prev_hash,
            entry.hash,
            entry.accepted_at.to_rfc3339(),
        ],
    )
    .map_err(|e| EventSourcedError::Store(e.to_string()))?;
    Ok(entry)
}

/// Read and verify the full chain from a connection.
pub fn verify_receipt_chain(conn: &Connection) -> Result<(), EventSourcedError> {
    let mut statement = conn
        .prepare(
            "SELECT seq, command_id, command_type, stream_id, result_event_ids, \
             payload_hash, prev_hash, hash, accepted_at FROM receipt_chain ORDER BY seq",
        )
        .map_err(|e| EventSourcedError::Store(e.to_string()))?;
    let rows = statement
        .query_map([], |row| {
            let ids: String = row.get(4)?;
            let accepted: String = row.get(8)?;
            Ok(ChainEntry {
                seq: row.get(0)?,
                command_id: row.get(1)?,
                command_type: row.get(2)?,
                stream_id: row.get(3)?,
                result_event_ids: serde_json::from_str(&ids).unwrap_or_default(),
                payload_hash: row.get(5)?,
                prev_hash: row.get(6)?,
                hash: row.get(7)?,
                accepted_at: DateTime::parse_from_rfc3339(&accepted)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now()),
            })
        })
        .map_err(|e| EventSourcedError::Store(e.to_string()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| EventSourcedError::Store(e.to_string()))?;
    ChainEntry::verify_chain(&rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event_sourced::command::CommandId;
    use crate::event_sourced::event::EventId;
    use serde_json::json;

    fn receipt(command_id: &str, payload: serde_json::Value) -> CommandReceipt {
        CommandReceipt::accepted(
            CommandId::parse(command_id).unwrap(),
            "move_card".into(),
            "card:eval-1".into(),
            vec![EventId::new()],
            payload,
            Utc::now(),
        )
    }

    #[test]
    fn chain_links_and_detects_tampering() {
        let a = ChainEntry::new(1, &receipt("11111111-1111-4111-8111-111111111111", json!({"column":"doing"})), GENESIS_HASH);
        assert!(a.verify(GENESIS_HASH));
        let b = ChainEntry::new(2, &receipt("22222222-2222-4222-8222-222222222222", json!({"column":"done"})), &a.hash);
        assert!(b.verify(&a.hash));
        assert!(ChainEntry::verify_chain(&[a.clone(), b.clone()]).is_ok());

        let mut tampered = b.clone();
        tampered.command_type = "delete_card".into();
        assert!(!tampered.verify(&a.hash));
        assert!(ChainEntry::verify_chain(&[a.clone(), tampered]).is_err());

        let mut broken = b.clone();
        broken.prev_hash = GENESIS_HASH.into();
        assert!(ChainEntry::verify_chain(&[a, broken]).is_err());
    }

    #[test]
    fn sqlite_commits_chain_receipts_in_order() {
        use crate::event_sourced::event::NewEvent;
        use crate::event_sourced::{CommitBatch, EventSink, SqliteEventStore};

        let store = SqliteEventStore::in_memory().unwrap();
        let ids = [
            "11111111-1111-4111-8111-111111111111",
            "22222222-2222-4222-8222-222222222222",
            "33333333-3333-4333-8333-333333333333",
        ];
        for (index, id) in ids.iter().enumerate() {
            let batch = CommitBatch::new(
                "card:eval".into(),
                vec![NewEvent::new(
                    "card_created",
                    json!({ "n": index }),
                    Utc::now(),
                )],
            )
            .with_receipt(receipt(id, json!({ "n": index })));
            store.commit(&batch).unwrap();
        }
        store.verify_receipt_chain().unwrap();
    }
}
