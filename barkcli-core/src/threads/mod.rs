use std::fs::{create_dir_all, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::agent::liveness::BoardLiveness;
use crate::models::Card;
use crate::storage::board_dir::ensure_board_dir;
use crate::storage::board_file::read_board;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThreadEventKind {
    User,
    Assistant,
    PlanProposed,
    PlanApproved,
    PlanRejected,
    TaskSpawned,
    AgentOutput,
    Gate,
    Merge,
    Steer,
    RunQueued,
    RunStarted,
    RunStatus,
    AssistantDelta,
    ToolCall,
    FileChange,
    ApprovalRequested,
    ApprovalResolved,
    Question,
    Answer,
    ContextCompiled,
    ContextCompacted,
    Handoff,
    Review,
    RunCompleted,
    RunFailed,
    RunInterrupted,
    Usage,
    Checkpoint,
    Diff,
    Log,
    #[serde(untagged)]
    Custom(String),
}

impl ThreadEventKind {
    pub fn as_str(&self) -> &str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::PlanProposed => "plan_proposed",
            Self::PlanApproved => "plan_approved",
            Self::PlanRejected => "plan_rejected",
            Self::TaskSpawned => "task_spawned",
            Self::AgentOutput => "agent_output",
            Self::Gate => "gate",
            Self::Merge => "merge",
            Self::Steer => "steer",
            Self::RunQueued => "run_queued",
            Self::RunStarted => "run_started",
            Self::RunStatus => "run_status",
            Self::AssistantDelta => "assistant_delta",
            Self::ToolCall => "tool_call",
            Self::FileChange => "file_change",
            Self::ApprovalRequested => "approval_requested",
            Self::ApprovalResolved => "approval_resolved",
            Self::Question => "question",
            Self::Answer => "answer",
            Self::ContextCompiled => "context_compiled",
            Self::ContextCompacted => "context_compacted",
            Self::Handoff => "handoff",
            Self::Review => "review",
            Self::RunCompleted => "run_completed",
            Self::RunFailed => "run_failed",
            Self::RunInterrupted => "run_interrupted",
            Self::Usage => "usage",
            Self::Checkpoint => "checkpoint",
            Self::Diff => "diff",
            Self::Log => "log",
            Self::Custom(s) => s.as_str(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreadEvent {
    pub id: String,
    pub card_id: String,
    /// Thread identity. Defaults to `card_id` for older events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    /// Monotonic per-thread sequence. `0` means the event predates v2.
    #[serde(default)]
    pub seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_event_id: Option<String>,
    pub kind: ThreadEventKind,
    pub author: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    pub created_at: String,
}

impl ThreadEvent {
    pub fn new(
        card_id: impl Into<String>,
        kind: ThreadEventKind,
        author: impl Into<String>,
        text: impl Into<String>,
        data: Option<serde_json::Value>,
    ) -> Self {
        let cid = card_id.into();
        let now = Utc::now();
        // Millisecond timestamps collide when a provider emits a burst of
        // events (started + first tool call). Keep the readable prefix and add
        // an entropy suffix so ids stay unique within one process.
        let id = format!(
            "evt_{}_{}_{}",
            now.timestamp_millis(),
            crate::util::slug::to_slug(&cid),
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        );
        Self {
            id,
            card_id: cid.clone(),
            thread_id: Some(cid),
            seq: 0,
            run_id: None,
            turn_id: None,
            parent_event_id: None,
            kind,
            author: author.into(),
            text: text.into(),
            data,
            created_at: now.to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreadSummary {
    pub id: String,
    pub title: String,
    pub status_group: String,
    pub event_count: usize,
    pub last_event: Option<ThreadEvent>,
    pub updated_at: String,
    pub column: String,
    pub backend: Option<String>,
    /// Newest evidence of agent life for this card (heartbeat, lease, note).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<String>,
    /// Kept at the top of the navigator until unpinned.
    #[serde(default)]
    pub pinned: bool,
    /// Project root directory associated with this thread (per-thread project binding).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root: Option<String>,
    /// Display name of the project associated with this thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    /// Board file (without extension) that owns this thread's card. Lets the
    /// navigator target the correct board even across projects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
    /// Workspace strategy for this thread: "root", "worktree", or "scratch".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_strategy: Option<String>,
}

/// Persisted per-thread summary sidecar stored at `.board/threads/<slug>.meta.json`.
/// Stores event-derived fields only; card labels and fallback roots are resolved at read time.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ThreadSummaryMeta {
    pub event_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_event: Option<ThreadEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_strategy: Option<String>,
    pub jsonl_len: u64,
}

fn apply_event_project_metadata(
    ev: &ThreadEvent,
    project_root: &mut Option<String>,
    project_name: &mut Option<String>,
    workspace_strategy: &mut Option<String>,
) {
    if let Some(data) = &ev.data {
        if project_root.is_none() {
            *project_root = data
                .get("project_root")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_string());
        }
        if project_name.is_none() {
            *project_name = data
                .get("project_name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_string());
        }
        if workspace_strategy.is_none() {
            *workspace_strategy = data
                .get("workspace_strategy")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_string());
        }
    }
}

fn resolve_thread_project_metadata(
    card: Option<&Card>,
    mut project_root: Option<String>,
    mut project_name: Option<String>,
    mut workspace_strategy: Option<String>,
    fallback_root: Option<&std::path::Path>,
) -> (Option<String>, Option<String>, Option<String>) {
    if let Some(c) = card {
        for label in &c.labels {
            if project_name.is_none() {
                if let Some(name) = label.strip_prefix("project:") {
                    if !name.trim().is_empty() {
                        project_name = Some(name.to_string());
                    }
                }
            }
            if workspace_strategy.is_none() {
                if let Some(ws) = label.strip_prefix("workspace:") {
                    if !ws.trim().is_empty() {
                        workspace_strategy = Some(ws.to_string());
                    }
                }
            }
        }
    }

    if project_root.is_none() && workspace_strategy.as_deref() != Some("scratch") {
        if let Some(root) = fallback_root {
            project_root = Some(root.display().to_string());
        }
    }

    if project_name.is_none() {
        if workspace_strategy.as_deref() == Some("scratch") && project_root.is_none() {
            project_name = Some("Scratch".to_string());
        } else if let Some(ref root_str) = project_root {
            let p = std::path::Path::new(root_str);
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                project_name = Some(name.to_string());
            }
        }
    }

    (project_root, project_name, workspace_strategy)
}

/// Extract `(project_root, project_name, workspace_strategy)` from thread events and card labels,
/// falling back to `fallback_root`.
pub fn extract_thread_project_metadata(
    card: Option<&Card>,
    events: &[ThreadEvent],
    fallback_root: Option<&std::path::Path>,
) -> (Option<String>, Option<String>, Option<String>) {
    let mut project_root: Option<String> = None;
    let mut project_name: Option<String> = None;
    let mut workspace_strategy: Option<String> = None;

    for ev in events {
        apply_event_project_metadata(
            ev,
            &mut project_root,
            &mut project_name,
            &mut workspace_strategy,
        );
        if project_root.is_some() && project_name.is_some() && workspace_strategy.is_some() {
            break;
        }
    }

    resolve_thread_project_metadata(
        card,
        project_root,
        project_name,
        workspace_strategy,
        fallback_root,
    )
}

pub fn threads_dir() -> Result<PathBuf> {
    let board_dir = ensure_board_dir()?;
    let path = board_dir.join("threads");
    if !path.exists() {
        create_dir_all(&path).context("failed to create threads directory")?;
    }
    Ok(path)
}

pub fn thread_path(card_id: &str) -> Result<PathBuf> {
    let dir = threads_dir()?;
    let safe_name = crate::util::slug::to_slug(card_id);
    Ok(dir.join(format!("{}.jsonl", safe_name)))
}

/// Remove a thread's conversation file, its lock sidecar, and its summary sidecar.
/// Run records are intentionally retained as audit evidence; this only deletes the transcript.
pub fn delete_thread_file(card_id: &str) -> Result<bool> {
    let dir = threads_dir()?;
    let safe_name = crate::util::slug::to_slug(card_id);
    let path = dir.join(format!("{}.jsonl", safe_name));
    let existed = path.exists();
    if existed {
        std::fs::remove_file(&path)
            .with_context(|| format!("failed to delete thread file {:?}", path))?;
    }
    let _ = std::fs::remove_file(path.with_extension("jsonl.lock"));
    let _ = std::fs::remove_file(dir.join(format!("{}.meta.json", safe_name)));
    Ok(existed)
}

/// Remove a thread conversation file that lives inside an explicit project
/// root (used when deleting a thread from another checkout).
pub fn delete_thread_file_at(root: &std::path::Path, card_id: &str) -> Result<bool> {
    let dir = root.join(".board").join("threads");
    let safe_name = crate::util::slug::to_slug(card_id);
    let path = dir.join(format!("{}.jsonl", safe_name));
    let existed = path.exists();
    if existed {
        std::fs::remove_file(&path)
            .with_context(|| format!("failed to delete thread file {:?}", path))?;
    }
    let _ = std::fs::remove_file(path.with_extension("jsonl.lock"));
    let _ = std::fs::remove_file(dir.join(format!("{}.meta.json", safe_name)));
    Ok(existed)
}

const TAIL_CHUNK_SIZE: usize = 8 * 1024;

#[derive(Deserialize)]
struct SeqOnly {
    #[serde(default)]
    seq: u64,
}

fn parse_seq_line(line: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(line).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    serde_json::from_str::<SeqOnly>(trimmed).ok().map(|s| s.seq)
}

fn scan_max_seq_from_path(path: &std::path::Path) -> Result<u64> {
    let file = File::open(path).with_context(|| format!("failed to open {:?}", path))?;
    let mut reader = BufReader::new(file);
    let mut buf = Vec::new();
    let mut max_seq = 0u64;
    loop {
        buf.clear();
        let n = reader.read_until(b'\n', &mut buf)?;
        if n == 0 {
            break;
        }
        if let Some(seq) = parse_seq_line(&buf) {
            if seq > max_seq {
                max_seq = seq;
            }
        }
    }
    Ok(max_seq)
}

/// Read the sequence number of the last valid JSONL event in `path` by seeking
/// backwards from EOF in 8 KiB chunks. Falls back to a lightweight `SeqOnly`
/// scan if the last valid line has `seq == 0` so `max(seq)` semantics are
/// preserved for legacy files.
pub fn read_last_seq_from_path(path: &std::path::Path) -> Result<u64> {
    if !path.exists() {
        return Ok(0);
    }
    let mut file = File::open(path).with_context(|| format!("failed to open {:?}", path))?;
    let file_len = file
        .metadata()
        .with_context(|| format!("failed to stat {:?}", path))?
        .len();
    if file_len == 0 {
        return Ok(0);
    }

    let mut offset = file_len;
    let mut carry: Vec<u8> = Vec::new();

    while offset > 0 {
        let start = offset.saturating_sub(TAIL_CHUNK_SIZE as u64);
        let chunk_len = (offset - start) as usize;
        let mut buf = vec![0u8; chunk_len];
        file.seek(SeekFrom::Start(start))
            .with_context(|| format!("failed to seek {:?}", path))?;
        file.read_exact(&mut buf)
            .with_context(|| format!("failed to read {:?}", path))?;
        if !carry.is_empty() {
            buf.extend_from_slice(&carry);
            carry.clear();
        }

        let mut end = buf.len();
        while let Some(nl_pos) = buf[..end].iter().rposition(|&b| b == b'\n') {
            let line = &buf[nl_pos + 1..end];
            if let Some(seq) = parse_seq_line(line) {
                return if seq == 0 {
                    scan_max_seq_from_path(path)
                } else {
                    Ok(seq)
                };
            }
            end = nl_pos;
        }

        if start == 0 {
            if let Some(seq) = parse_seq_line(&buf[..end]) {
                return if seq == 0 {
                    scan_max_seq_from_path(path)
                } else {
                    Ok(seq)
                };
            }
            return Ok(0);
        }

        carry = buf[..end].to_vec();
        offset = start;
    }

    Ok(0)
}

/// Read the last valid sequence number for `card_id` inside `dir`.
pub fn read_last_seq_from_dir(dir: &std::path::Path, card_id: &str) -> Result<u64> {
    let safe_name = crate::util::slug::to_slug(card_id);
    let path = dir.join(format!("{}.jsonl", safe_name));
    read_last_seq_from_path(&path)
}

pub fn append_event_to_dir(dir: &std::path::Path, card_id: &str, event: &ThreadEvent) -> Result<()> {
    append_event_to_dir_returning(dir, card_id, event).map(|_| ())
}

static SIDECAR_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn write_thread_summary_meta_atomic(
    dir: &std::path::Path,
    safe_name: &str,
    meta: &ThreadSummaryMeta,
) -> Result<()> {
    let seq = SIDECAR_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = dir.join(format!(
        ".{}.meta.json.tmp.{}.{}",
        safe_name,
        std::process::id(),
        seq
    ));
    let meta_path = dir.join(format!("{}.meta.json", safe_name));
    let bytes = serde_json::to_vec(meta).context("failed to serialize thread summary sidecar")?;
    let write_res = (|| -> Result<()> {
        let mut tmp_file = File::create(&tmp_path)
            .with_context(|| format!("failed to create temp sidecar {:?}", tmp_path))?;
        tmp_file
            .write_all(&bytes)
            .with_context(|| format!("failed to write temp sidecar {:?}", tmp_path))?;
        drop(tmp_file);
        std::fs::rename(&tmp_path, &meta_path).with_context(|| {
            format!("failed to rename sidecar {:?} -> {:?}", tmp_path, meta_path)
        })?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    write_res
}

fn scan_thread_summary_from_path(
    path: &std::path::Path,
    expected_len: u64,
) -> Result<(ThreadSummaryMeta, bool)> {
    let file = File::open(path).with_context(|| format!("failed to open {:?}", path))?;
    let mut reader = BufReader::new(file);
    let mut buf = Vec::new();
    let mut meta = ThreadSummaryMeta::default();

    loop {
        buf.clear();
        let n = reader.read_until(b'\n', &mut buf)?;
        if n == 0 {
            break;
        }
        let Ok(text) = std::str::from_utf8(&buf) else {
            continue;
        };
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(ev) = serde_json::from_str::<ThreadEvent>(trimmed) {
            meta.event_count += 1;
            apply_event_project_metadata(
                &ev,
                &mut meta.project_root,
                &mut meta.project_name,
                &mut meta.workspace_strategy,
            );
            meta.last_event = Some(ev);
        }
    }

    let end_len = reader
        .get_ref()
        .metadata()
        .map(|m| m.len())
        .unwrap_or(expected_len);
    meta.jsonl_len = end_len;
    Ok((meta, end_len == expected_len))
}

/// Read the per-thread summary sidecar for `card_id` in `dir`, validating its
/// `jsonl_len` against the current `.jsonl` file metadata.
///
/// On a hit, returns in `O(1)` time without opening `<slug>.jsonl`.
/// On a miss or length mismatch, falls back to streaming `<slug>.jsonl` and
/// best-effort backfills `<slug>.meta.json` (ignoring write errors on read-only
/// filesystems).
pub fn read_thread_summary_from_dir(
    dir: &std::path::Path,
    card_id: &str,
) -> Result<ThreadSummaryMeta> {
    let safe_name = crate::util::slug::to_slug(card_id);
    let jsonl_path = dir.join(format!("{}.jsonl", safe_name));
    let jsonl_meta = match std::fs::metadata(&jsonl_path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ThreadSummaryMeta::default());
        }
        Err(e) => {
            return Err(e).with_context(|| format!("failed to stat {:?}", jsonl_path));
        }
    };
    let current_len = jsonl_meta.len();
    let meta_path = dir.join(format!("{}.meta.json", safe_name));

    if let Ok(bytes) = std::fs::read(&meta_path) {
        if let Ok(meta) = serde_json::from_slice::<ThreadSummaryMeta>(&bytes) {
            if meta.jsonl_len == current_len {
                return Ok(meta);
            }
        }
    }

    let (meta, stable) = scan_thread_summary_from_path(&jsonl_path, current_len)?;
    if stable {
        let _ = write_thread_summary_meta_atomic(dir, &safe_name, &meta);
    }
    Ok(meta)
}

/// Append under the thread file lock and return the event as persisted, with
/// its assigned monotonic sequence number. Also updates `<slug>.meta.json`
/// atomically inside the same lock.
pub fn append_event_to_dir_returning(
    dir: &std::path::Path,
    card_id: &str,
    event: &ThreadEvent,
) -> Result<ThreadEvent> {
    if !dir.exists() {
        create_dir_all(dir).context("failed to create directory")?;
    }
    let safe_name = crate::util::slug::to_slug(card_id);
    let path = dir.join(format!("{}.jsonl", safe_name));
    let meta_path = dir.join(format!("{}.meta.json", safe_name));
    crate::util::lock::with_lock(&path, || {
        let mut event = event.clone();
        if event.thread_id.is_none() {
            event.thread_id = Some(card_id.to_string());
        }
        if event.seq == 0 {
            event.seq = read_last_seq_from_path(&path).unwrap_or(0) + 1;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("failed to open thread file {:?}", path))?;
        let prev_len = file.metadata().map(|m| m.len()).unwrap_or(0);
        let line = serde_json::to_string(&event).context("failed to serialize thread event")?;
        writeln!(file, "{}", line).context("failed to append thread event")?;
        let new_len = file
            .metadata()
            .map(|m| m.len())
            .unwrap_or(prev_len + line.len() as u64 + 1);

        let updated_meta = if prev_len == 0 {
            let mut meta = ThreadSummaryMeta {
                event_count: 1,
                last_event: Some(event.clone()),
                project_root: None,
                project_name: None,
                workspace_strategy: None,
                jsonl_len: new_len,
            };
            apply_event_project_metadata(
                &event,
                &mut meta.project_root,
                &mut meta.project_name,
                &mut meta.workspace_strategy,
            );
            Some(meta)
        } else if let Some(mut existing) = std::fs::read(&meta_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<ThreadSummaryMeta>(&bytes).ok())
            .filter(|m| m.jsonl_len == prev_len)
        {
            existing.event_count += 1;
            apply_event_project_metadata(
                &event,
                &mut existing.project_root,
                &mut existing.project_name,
                &mut existing.workspace_strategy,
            );
            existing.last_event = Some(event.clone());
            existing.jsonl_len = new_len;
            Some(existing)
        } else {
            scan_thread_summary_from_path(&path, new_len)
                .ok()
                .map(|(meta, _)| meta)
        };

        if let Some(meta) = updated_meta {
            let _ = write_thread_summary_meta_atomic(dir, &safe_name, &meta);
        }

        Ok(event)
    })
}

pub fn read_events_from_dir(dir: &std::path::Path, card_id: &str) -> Result<Vec<ThreadEvent>> {
    let safe_name = crate::util::slug::to_slug(card_id);
    let path = dir.join(format!("{}.jsonl", safe_name));
    if !path.exists() {
        return Ok(Vec::new());
    }
    let file = File::open(&path).with_context(|| format!("failed to open {:?}", path))?;
    let reader = BufReader::new(file);
    let mut events = Vec::new();
    for line in reader.lines() {
        let l = line?;
        let trimmed = l.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(ev) = serde_json::from_str::<ThreadEvent>(trimmed) {
            events.push(ev);
        }
    }
    Ok(events)
}

pub fn append_event(card_id: &str, event: &ThreadEvent) -> Result<()> {
    let dir = threads_dir()?;
    append_event_to_dir(&dir, card_id, event)
}

pub fn read_events(card_id: &str) -> Result<Vec<ThreadEvent>> {
    let dir = threads_dir()?;
    read_events_from_dir(&dir, card_id)
}

pub fn load_or_init_thread(board_name: &str, card: &Card) -> Result<Vec<ThreadEvent>> {
    let mut events = read_events(&card.id)?;
    if events.is_empty() {
        let initial_text = match &card.description {
            Some(d) if !d.trim().is_empty() => d.clone(),
            _ => card.title.clone(),
        };
        let user_event = ThreadEvent::new(
            &card.id,
            ThreadEventKind::User,
            "you",
            initial_text,
            Some(serde_json::json!({
                "title": card.title,
                "priority": card.priority,
                "column": card.column,
                "labels": card.labels,
            })),
        );
        append_event(&card.id, &user_event)?;
        events.push(user_event);

        if let Ok(st) = crate::agent::autopilot::AutopilotState::load(board_name).proposals.get(&card.id).cloned().ok_or(()) {
            let plan_event = ThreadEvent::new(
                &card.id,
                ThreadEventKind::PlanProposed,
                "barkcli",
                format!("Proposed plan with {} child tasks", st.children.len()),
                Some(serde_json::to_value(&st).unwrap_or_default()),
            );
            append_event(&card.id, &plan_event)?;
            events.push(plan_event);
        }
    }
    Ok(events)
}

/// Root-scoped variant of [`load_or_init_thread`] for threads that live in a
/// different checkout than the one currently open.
pub fn load_or_init_thread_at(
    root: &std::path::Path,
    board_name: &str,
    card: &Card,
) -> Result<Vec<ThreadEvent>> {
    let dir = root.join(".board").join("threads");
    let mut events = read_events_from_dir(&dir, &card.id)?;
    if events.is_empty() {
        let initial_text = match &card.description {
            Some(d) if !d.trim().is_empty() => d.clone(),
            _ => card.title.clone(),
        };
        let user_event = ThreadEvent::new(
            &card.id,
            ThreadEventKind::User,
            "you",
            initial_text,
            Some(serde_json::json!({
                "title": card.title,
                "priority": card.priority,
                "column": card.column,
                "labels": card.labels,
            })),
        );
        append_event_to_dir(&dir, &card.id, &user_event)?;
        events.push(user_event);

        let autopilot_path = root
            .join(".board")
            .join("orchestration")
            .join(format!("{}_autopilot.json", board_name));
        if let Ok(content) = std::fs::read_to_string(&autopilot_path) {
            if let Ok(state) = serde_json::from_str::<serde_json::Value>(&content) {
                if let Some(children) = state
                    .get("proposals")
                    .and_then(|p| p.get(&card.id))
                    .and_then(|c| c.get("children"))
                    .and_then(|c| c.as_array())
                    .cloned()
                {
                    if !children.is_empty() {
                        let plan_event = ThreadEvent::new(
                            &card.id,
                            ThreadEventKind::PlanProposed,
                            "barkcli",
                            format!("Proposed plan with {} child tasks", children.len()),
                            Some(serde_json::json!({ "children": children })),
                        );
                        append_event_to_dir(&dir, &card.id, &plan_event)?;
                        events.push(plan_event);
                    }
                }
            }
        }
    }
    Ok(events)
}

/// Thread classification with pre-built liveness and autopilot snapshots
/// (preferred: one snapshot of each per board read instead of one per card).
pub fn classify_status_group_with_autopilot(
    card: &Card,
    live: &BoardLiveness,
    autopilot: &crate::agent::autopilot::AutopilotState,
) -> String {
    let col = card.column.to_lowercase();
    if col == "done" {
        return "settled".to_string();
    }
    if autopilot.proposals.contains_key(&card.id) {
        return "needs_you".to_string();
    }
    if col == "doing" {
        // A `doing` card is only "running" while an agent is demonstrably
        // alive. Crashed agents used to leave cards looking busy forever.
        return match live.card_running(&card.id) {
            Some(true) => "running".to_string(),
            Some(false) => "stalled".to_string(),
            None => {
                let age = Utc::now().signed_duration_since(card.updated_at);
                if age < Duration::minutes(crate::agent::liveness::STALL_AFTER_MINUTES) {
                    "running".to_string()
                } else {
                    "stalled".to_string()
                }
            }
        };
    }
    "features".to_string()
}

/// Thread classification with a pre-built liveness snapshot (preferred: one
/// snapshot per board read instead of one per card).
pub fn classify_status_group_with(
    card: &Card,
    board_name: &str,
    live: &BoardLiveness,
) -> String {
    if card.column.eq_ignore_ascii_case("done") {
        return "settled".to_string();
    }
    let st = crate::agent::autopilot::AutopilotState::load(board_name);
    classify_status_group_with_autopilot(card, live, &st)
}

/// Classify a single card (loads its own liveness snapshot).
pub fn classify_status_group(card: &Card, board_name: &str) -> String {
    let live = BoardLiveness::load(board_name);
    classify_status_group_with(card, board_name, &live)
}

fn list_threads_with_sources(
    board: &crate::models::Board,
    board_name: &str,
    threads_dir: Option<&std::path::Path>,
    default_root: Option<&std::path::Path>,
    live: &BoardLiveness,
    mut load_autopilot: impl FnMut(&str) -> crate::agent::autopilot::AutopilotState,
) -> Vec<ThreadSummary> {
    let autopilot = load_autopilot(board_name);
    let mut summaries = Vec::new();
    // `doctor` flags duplicate ids, but a malformed board must not leak two
    // rows with the same React key into the navigator.
    let mut seen = std::collections::HashSet::new();
    for card in &board.cards {
        if !seen.insert(card.id.as_str()) {
            continue;
        }
        let summary = threads_dir
            .and_then(|d| read_thread_summary_from_dir(d, &card.id).ok())
            .unwrap_or_default();
        let last_event = summary.last_event;
        let count = summary.event_count;
        let status_group = classify_status_group_with_autopilot(card, live, &autopilot);
        let backend = card.assignee.clone().or_else(|| {
            card.labels
                .iter()
                .find(|l| l.starts_with("agent:"))
                .map(|l| l.trim_start_matches("agent:").to_string())
        });
        let (project_root, project_name, workspace_strategy) = resolve_thread_project_metadata(
            Some(card),
            summary.project_root,
            summary.project_name,
            summary.workspace_strategy,
            default_root,
        );
        summaries.push(ThreadSummary {
            id: card.id.clone(),
            title: card.title.clone(),
            status_group,
            event_count: count,
            last_event,
            updated_at: card.updated_at.to_rfc3339(),
            column: card.column.clone(),
            backend,
            last_seen: live
                .card_last_seen(&card.id)
                .map(|t| t.to_rfc3339())
                .or_else(|| Some(card.updated_at.to_rfc3339())),
            pinned: card.pinned,
            project_root,
            project_name,
            board: Some(board_name.to_string()),
            workspace_strategy,
        });
    }

    sort_thread_summaries(&mut summaries);
    summaries
}

pub fn list_threads(board_name: &str) -> Result<Vec<ThreadSummary>> {
    let board = read_board(board_name)?;
    let live = BoardLiveness::load(board_name);
    let default_root = crate::storage::board_dir::find_project_root().ok();
    let dir = threads_dir().ok();
    Ok(list_threads_with_sources(
        &board,
        board_name,
        dir.as_deref(),
        default_root.as_deref(),
        &live,
        crate::agent::autopilot::AutopilotState::load,
    ))
}

/// Sort thread summaries cleanly by pinned status, status priority, and updated_at.
pub fn sort_thread_summaries(summaries: &mut [ThreadSummary]) {
    summaries.sort_by(|a, b| {
        let prio = |sg: &str| match sg {
            "needs_you" => 0,
            "stalled" => 1,
            "running" => 2,
            "features" => 3,
            "settled" => 4,
            _ => 5,
        };
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| prio(&a.status_group).cmp(&prio(&b.status_group)))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
    });
}

/// List threads stored inside a specific `project_root` directory across its `.board` files.
pub fn list_threads_in_project(project_root: &std::path::Path) -> Result<Vec<ThreadSummary>> {
    let mut board_paths = Vec::new();
    if let Ok(entries) = std::fs::read_dir(project_root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("board") {
                board_paths.push(path);
            }
        }
    }
    board_paths.sort();
    let threads_dir = project_root.join(".board").join("threads");
    let mut summaries = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for bp in board_paths {
        let Ok(content) = std::fs::read_to_string(&bp) else {
            continue;
        };
        let Ok(board) = serde_yaml::from_str::<crate::models::Board>(&content) else {
            continue;
        };
        let board_name = bp
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("board")
            .to_string();
        for card in &board.cards {
            if !seen.insert(card.id.clone()) {
                continue;
            }
            let summary = read_thread_summary_from_dir(&threads_dir, &card.id).unwrap_or_default();
            let last_event = summary.last_event;
            let count = summary.event_count;
            let col = card.column.to_lowercase();
            let status_group = if col == "done" {
                "settled".to_string()
            } else if col == "doing" {
                let age = Utc::now().signed_duration_since(card.updated_at);
                if age < Duration::minutes(crate::agent::liveness::STALL_AFTER_MINUTES) {
                    "running".to_string()
                } else {
                    "stalled".to_string()
                }
            } else {
                "features".to_string()
            };
            let backend = card.assignee.clone().or_else(|| {
                card.labels
                    .iter()
                    .find(|l| l.starts_with("agent:"))
                    .map(|l| l.trim_start_matches("agent:").to_string())
            });
            let (project_root_str, project_name, workspace_strategy) =
                resolve_thread_project_metadata(
                    Some(card),
                    summary.project_root,
                    summary.project_name,
                    summary.workspace_strategy,
                    Some(project_root),
                );
            summaries.push(ThreadSummary {
                id: card.id.clone(),
                title: card.title.clone(),
                status_group,
                event_count: count,
                last_event,
                updated_at: card.updated_at.to_rfc3339(),
                column: card.column.clone(),
                backend,
                last_seen: Some(card.updated_at.to_rfc3339()),
                pinned: card.pinned,
                project_root: project_root_str,
                project_name,
                board: Some(board_name.clone()),
                workspace_strategy,
            });
        }
    }

    sort_thread_summaries(&mut summaries);
    Ok(summaries)
}

/// Count unique thread cards across `.board` files inside `project_root` without
/// opening any `.jsonl` transcript files or `.board/threads/` directory.
pub fn count_threads_in_project(project_root: &std::path::Path) -> Result<usize> {
    let mut board_paths = Vec::new();
    if let Ok(entries) = std::fs::read_dir(project_root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("board") {
                board_paths.push(path);
            }
        }
    }
    board_paths.sort();

    let mut seen = std::collections::HashSet::new();
    for bp in board_paths {
        let Ok(content) = std::fs::read_to_string(&bp) else {
            continue;
        };
        let Ok(board) = serde_yaml::from_str::<crate::models::Board>(&content) else {
            continue;
        };
        for card in &board.cards {
            seen.insert(card.id.clone());
        }
    }

    Ok(seen.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doing_card_without_a_live_agent_is_stalled() {
        let mut card = Card::new("stalled-card", "Long gone", "doing");
        card.updated_at = Utc::now() - Duration::hours(3);
        let live = BoardLiveness::default();
        assert_eq!(
            classify_status_group_with(&card, "test-board", &live),
            "stalled"
        );
    }

    #[test]
    fn freshly_moved_doing_card_gets_a_grace_window() {
        let card = Card::new("fresh-card", "Just started", "doing");
        let live = BoardLiveness::default();
        assert_eq!(
            classify_status_group_with(&card, "test-board", &live),
            "running"
        );
    }

    #[test]
    fn done_cards_are_settled_regardless_of_liveness() {
        let mut card = Card::new("done-card", "Shipped", "doing");
        card.column = "done".into();
        card.updated_at = Utc::now() - Duration::days(2);
        let live = BoardLiveness::default();
        assert_eq!(
            classify_status_group_with(&card, "test-board", &live),
            "settled"
        );
    }

    #[test]
    fn thread_event_serialization_roundtrip() {
        let event = ThreadEvent::new(
            "auth_flow",
            ThreadEventKind::User,
            "tester",
            "Add google oauth login support",
            Some(serde_json::json!({ "scope": "auth" })),
        );
        let serialized = serde_json::to_string(&event).unwrap();
        let deserialized: ThreadEvent = serde_json::from_str(&serialized).unwrap();
        assert_eq!(deserialized.card_id, "auth_flow");
        assert_eq!(deserialized.author, "tester");
        assert_eq!(deserialized.kind, ThreadEventKind::User);
    }

    #[test]
    fn thread_append_and_replay_preserves_order() {
        let dir = std::env::temp_dir().join(format!("bark_test_threads_{}", uuid::Uuid::new_v4()));
        let card_id = "test_feature_card";

        let ev1 = ThreadEvent::new(card_id, ThreadEventKind::User, "alice", "Build stripe webhook", None);
        let ev2 = ThreadEvent::new(card_id, ThreadEventKind::Assistant, "barkcli", "I will plan this task", None);
        let ev3 = ThreadEvent::new(card_id, ThreadEventKind::Gate, "barkcli", "cargo test ok", Some(serde_json::json!({ "passed": true })));

        append_event_to_dir(&dir, card_id, &ev1).unwrap();
        append_event_to_dir(&dir, card_id, &ev2).unwrap();
        append_event_to_dir(&dir, card_id, &ev3).unwrap();

        let loaded = read_events_from_dir(&dir, card_id).unwrap();
        assert_eq!(loaded.len(), 3);
        assert_eq!(loaded[0].kind, ThreadEventKind::User);
        assert_eq!(loaded[0].text, "Build stripe webhook");
        assert_eq!(loaded[1].kind, ThreadEventKind::Assistant);
        assert_eq!(loaded[1].text, "I will plan this task");
        assert_eq!(loaded[2].kind, ThreadEventKind::Gate);
        assert_eq!(loaded[2].text, "cargo test ok");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn thread_all_event_kinds_roundtrip() {
        let kinds = vec![
            ThreadEventKind::User,
            ThreadEventKind::Assistant,
            ThreadEventKind::PlanProposed,
            ThreadEventKind::PlanApproved,
            ThreadEventKind::TaskSpawned,
            ThreadEventKind::AgentOutput,
            ThreadEventKind::Gate,
            ThreadEventKind::Merge,
            ThreadEventKind::Steer,
        ];

        for kind in kinds {
            let ev = ThreadEvent::new("card1", kind.clone(), "barkcli", "event text", None);
            let s = serde_json::to_string(&ev).unwrap();
            let parsed: ThreadEvent = serde_json::from_str(&s).unwrap();
            assert_eq!(parsed.kind, kind);
        }
    }

    #[test]
    fn read_last_seq_handles_missing_and_empty_files() {
        let dir = std::env::temp_dir().join(format!("bark_test_seq_empty_{}", uuid::Uuid::new_v4()));
        create_dir_all(&dir).unwrap();
        let missing = dir.join("missing.jsonl");
        assert_eq!(read_last_seq_from_path(&missing).unwrap(), 0);

        let empty = dir.join("empty.jsonl");
        File::create(&empty).unwrap();
        assert_eq!(read_last_seq_from_path(&empty).unwrap(), 0);

        let ev = ThreadEvent::new("empty", ThreadEventKind::User, "alice", "first", None);
        let persisted = append_event_to_dir_returning(&dir, "empty", &ev).unwrap();
        assert_eq!(persisted.seq, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn append_assigns_monotonic_sequence_numbers() {
        let dir = std::env::temp_dir().join(format!("bark_test_seq_mono_{}", uuid::Uuid::new_v4()));
        let card_id = "mono_card";
        for expected in 1..=10u64 {
            let ev = ThreadEvent::new(card_id, ThreadEventKind::Log, "barkcli", format!("msg {expected}"), None);
            let persisted = append_event_to_dir_returning(&dir, card_id, &ev).unwrap();
            assert_eq!(persisted.seq, expected);
        }
        assert_eq!(read_last_seq_from_dir(&dir, card_id).unwrap(), 10);
        let loaded = read_events_from_dir(&dir, card_id).unwrap();
        let seqs: Vec<u64> = loaded.iter().map(|e| e.seq).collect();
        assert_eq!(seqs, (1..=10).collect::<Vec<_>>());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_last_seq_skips_trailing_corrupt_and_blank_lines() {
        let dir = std::env::temp_dir().join(format!("bark_test_seq_corrupt_{}", uuid::Uuid::new_v4()));
        let card_id = "corrupt-card";
        for i in 1..=3 {
            let ev = ThreadEvent::new(card_id, ThreadEventKind::Log, "barkcli", format!("ok {i}"), None);
            append_event_to_dir_returning(&dir, card_id, &ev).unwrap();
        }
        let path = dir.join(format!("{}.jsonl", crate::util::slug::to_slug(card_id)));
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(f).unwrap();
        writeln!(f, "   \t  ").unwrap();
        writeln!(f, "{{\"id\":\"truncated\",\"seq\":").unwrap();
        f.write_all(b"\xff\xfeinvalid_utf8\n\n").unwrap();

        assert_eq!(read_last_seq_from_path(&path).unwrap(), 3);

        let next = append_event_to_dir_returning(
            &dir,
            card_id,
            &ThreadEvent::new(card_id, ThreadEventKind::Log, "barkcli", "after corrupt", None),
        )
        .unwrap();
        assert_eq!(next.seq, 4);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_last_seq_handles_lines_exceeding_8kib() {
        let dir = std::env::temp_dir().join(format!("bark_test_seq_large_{}", uuid::Uuid::new_v4()));
        let card_id = "large-card";
        let big_text = "x".repeat(20 * 1024);

        // First line > 8 KiB (at BOF)
        let ev1 = ThreadEvent::new(card_id, ThreadEventKind::AgentOutput, "agent", &big_text, None);
        let p1 = append_event_to_dir_returning(&dir, card_id, &ev1).unwrap();
        assert_eq!(p1.seq, 1);

        // Second line > 8 KiB (preceded by another > 8 KiB line)
        let ev2 = ThreadEvent::new(card_id, ThreadEventKind::AgentOutput, "agent", &big_text, None);
        let p2 = append_event_to_dir_returning(&dir, card_id, &ev2).unwrap();
        assert_eq!(p2.seq, 2);

        // Append a corrupt line after the > 8 KiB line to verify multi-chunk skip
        let path = dir.join(format!("{}.jsonl", crate::util::slug::to_slug(card_id)));
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(f, "{{\"partial_crash\": true").unwrap();

        assert_eq!(read_last_seq_from_path(&path).unwrap(), 2);

        let ev3 = ThreadEvent::new(card_id, ThreadEventKind::Log, "agent", "small", None);
        let p3 = append_event_to_dir_returning(&dir, card_id, &ev3).unwrap();
        assert_eq!(p3.seq, 3);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_last_seq_handles_legacy_zero_seq_files() {
        let dir = std::env::temp_dir().join(format!("bark_test_seq_legacy_{}", uuid::Uuid::new_v4()));
        create_dir_all(&dir).unwrap();

        // Case 1: All legacy events with seq == 0 (or omitted seq)
        let legacy_card = "legacy-all-zero";
        let legacy_path = dir.join(format!("{}.jsonl", crate::util::slug::to_slug(legacy_card)));
        {
            let mut f = File::create(&legacy_path).unwrap();
            let ev1 = ThreadEvent::new(legacy_card, ThreadEventKind::User, "alice", "v1", None);
            let ev2 = ThreadEvent::new(legacy_card, ThreadEventKind::Assistant, "bot", "v1 reply", None);
            writeln!(f, "{}", serde_json::to_string(&ev1).unwrap()).unwrap();
            writeln!(f, "{}", serde_json::to_string(&ev2).unwrap()).unwrap();
        }
        assert_eq!(read_last_seq_from_path(&legacy_path).unwrap(), 0);
        let appended = append_event_to_dir_returning(
            &dir,
            legacy_card,
            &ThreadEvent::new(legacy_card, ThreadEventKind::User, "alice", "v2", None),
        )
        .unwrap();
        assert_eq!(appended.seq, 1);

        // Case 2: Nonzero seq followed by a trailing seq == 0 line must still return max(seq)
        let mixed_card = "legacy-mixed";
        let mixed_path = dir.join(format!("{}.jsonl", crate::util::slug::to_slug(mixed_card)));
        {
            let mut f = File::create(&mixed_path).unwrap();
            let mut ev1 = ThreadEvent::new(mixed_card, ThreadEventKind::User, "alice", "seq 5", None);
            ev1.seq = 5;
            let ev2 = ThreadEvent::new(mixed_card, ThreadEventKind::Log, "old", "seq 0", None);
            writeln!(f, "{}", serde_json::to_string(&ev1).unwrap()).unwrap();
            writeln!(f, "{}", serde_json::to_string(&ev2).unwrap()).unwrap();
        }
        assert_eq!(read_last_seq_from_path(&mixed_path).unwrap(), 5);
        let appended = append_event_to_dir_returning(
            &dir,
            mixed_card,
            &ThreadEvent::new(mixed_card, ThreadEventKind::Log, "new", "next", None),
        )
        .unwrap();
        assert_eq!(appended.seq, 6);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn benchmark_append_1000_events_tail_vs_full_parse() {
        use std::time::Instant;

        const EVENT_COUNT: u64 = 1_000;
        let dir = std::env::temp_dir().join(format!("bark_test_seq_bench_{}", uuid::Uuid::new_v4()));
        create_dir_all(&dir).unwrap();

        let payload = Some(serde_json::json!({
            "tool": "shell",
            "output": "stdout line for realistic event size benchmark"
        }));

        // Tail-read implementation (current append_event_to_dir_returning)
        let tail_start = Instant::now();
        for i in 1..=EVENT_COUNT {
            let ev = ThreadEvent::new(
                "tail-bench",
                ThreadEventKind::AgentOutput,
                "agent",
                format!("event payload {i}"),
                payload.clone(),
            );
            let persisted = append_event_to_dir_returning(&dir, "tail-bench", &ev).unwrap();
            assert_eq!(persisted.seq, i);
        }
        let tail_elapsed = tail_start.elapsed();

        // Baseline full-parse implementation (re-reads & deserializes all events each append)
        let baseline_card = "baseline-bench";
        let baseline_path = dir.join(format!("{}.jsonl", crate::util::slug::to_slug(baseline_card)));
        let baseline_start = Instant::now();
        for i in 1..=EVENT_COUNT {
            let mut ev = ThreadEvent::new(
                baseline_card,
                ThreadEventKind::AgentOutput,
                "agent",
                format!("event payload {i}"),
                payload.clone(),
            );
            crate::util::lock::with_lock(&baseline_path, || {
                let existing = read_events_from_dir(&dir, baseline_card).unwrap_or_default();
                ev.seq = existing.iter().map(|e| e.seq).max().unwrap_or(0) + 1;
                let mut file = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&baseline_path)?;
                let line = serde_json::to_string(&ev)?;
                writeln!(file, "{}", line)?;
                Ok(())
            })
            .unwrap();
            assert_eq!(ev.seq, i);
        }
        let baseline_elapsed = baseline_start.elapsed();

        eprintln!(
            "1,000-event append benchmark: tail_read={:?}, baseline_full_parse={:?} (speedup={:.2}x)",
            tail_elapsed,
            baseline_elapsed,
            baseline_elapsed.as_secs_f64() / tail_elapsed.as_secs_f64().max(1e-9)
        );
        assert!(
            tail_elapsed < baseline_elapsed,
            "expected tail read ({tail_elapsed:?}) to be faster than full-parse baseline ({baseline_elapsed:?})"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sidecar_written_on_append_and_matches_full_event_replay() {
        let dir = std::env::temp_dir().join(format!("bark_test_sidecar_eq_{}", uuid::Uuid::new_v4()));
        let card_id = "card-sidecar-eq";

        let ev1 = ThreadEvent::new(
            card_id,
            ThreadEventKind::User,
            "alice",
            "first event",
            Some(serde_json::json!({
                "project_root": "/tmp/first-root",
                "workspace_strategy": "worktree"
            })),
        );
        let ev2 = ThreadEvent::new(
            card_id,
            ThreadEventKind::Assistant,
            "agent",
            "second event",
            Some(serde_json::json!({
                "project_root": "/tmp/second-root-ignored",
                "project_name": "FirstNamedProject",
                "workspace_strategy": "scratch"
            })),
        );
        let ev3 = ThreadEvent::new(
            card_id,
            ThreadEventKind::RunCompleted,
            "agent",
            "done",
            None,
        );

        append_event_to_dir_returning(&dir, card_id, &ev1).unwrap();
        append_event_to_dir_returning(&dir, card_id, &ev2).unwrap();
        let p3 = append_event_to_dir_returning(&dir, card_id, &ev3).unwrap();

        let slug = crate::util::slug::to_slug(card_id);
        let jsonl_path = dir.join(format!("{}.jsonl", slug));
        let meta_path = dir.join(format!("{}.meta.json", slug));
        assert!(meta_path.exists(), "sidecar .meta.json should be created on append");

        let summary = read_thread_summary_from_dir(&dir, card_id).unwrap();
        let events = read_events_from_dir(&dir, card_id).unwrap();
        assert_eq!(summary.event_count, events.len());
        assert_eq!(summary.event_count, 3);
        assert_eq!(summary.jsonl_len, std::fs::metadata(&jsonl_path).unwrap().len());
        assert_eq!(summary.last_event.as_ref().unwrap().id, p3.id);
        assert_eq!(summary.last_event.as_ref().unwrap().seq, 3);
        assert_eq!(summary.project_root.as_deref(), Some("/tmp/first-root"));
        assert_eq!(summary.project_name.as_deref(), Some("FirstNamedProject"));
        assert_eq!(summary.workspace_strategy.as_deref(), Some("worktree"));

        let mut card = Card::new(card_id, "Sidecar Test", "doing");
        card.labels = vec!["project:LabelProject".into(), "workspace:root".into()];
        let fallback = std::path::Path::new("/tmp/fallback");
        assert_eq!(
            resolve_thread_project_metadata(
                Some(&card),
                summary.project_root,
                summary.project_name,
                summary.workspace_strategy,
                Some(fallback),
            ),
            extract_thread_project_metadata(Some(&card), &events, Some(fallback))
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn warm_sidecar_read_does_not_open_jsonl() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("bark_test_sidecar_warm_{}", uuid::Uuid::new_v4()));
        let threads_dir = root.join(".board").join("threads");
        create_dir_all(&threads_dir).unwrap();

        let card_id = "warm-card";
        let mut board = crate::models::Board::new("Warm Board");
        board.cards.push(Card::new(card_id, "Warm Card", "todo"));
        std::fs::write(root.join("tasks.board"), serde_yaml::to_string(&board).unwrap()).unwrap();

        let ev = ThreadEvent::new(card_id, ThreadEventKind::User, "alice", "hello warm", None);
        let persisted = append_event_to_dir_returning(&threads_dir, card_id, &ev).unwrap();

        let slug = crate::util::slug::to_slug(card_id);
        let jsonl_path = threads_dir.join(format!("{}.jsonl", slug));

        // Remove read permissions from .jsonl; stat() still works on parent dir,
        // while File::open() would fail with PermissionDenied.
        std::fs::set_permissions(&jsonl_path, std::fs::Permissions::from_mode(0o000)).unwrap();

        let summary = read_thread_summary_from_dir(&threads_dir, card_id).unwrap();
        assert_eq!(summary.event_count, 1);
        assert_eq!(summary.last_event.as_ref().unwrap().id, persisted.id);

        let listed = list_threads_in_project(&root).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].event_count, 1);
        assert_eq!(listed[0].last_event.as_ref().unwrap().id, persisted.id);

        // Restore permissions so cleanup succeeds
        std::fs::set_permissions(&jsonl_path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sidecar_fallback_on_delete_corrupt_append_and_truncate() {
        let dir = std::env::temp_dir().join(format!("bark_test_sidecar_rebuild_{}", uuid::Uuid::new_v4()));
        let card_id = "rebuild-card";
        let slug = crate::util::slug::to_slug(card_id);
        let jsonl_path = dir.join(format!("{}.jsonl", slug));
        let meta_path = dir.join(format!("{}.meta.json", slug));

        let ev1 = ThreadEvent::new(
            card_id,
            ThreadEventKind::User,
            "alice",
            "line 1",
            Some(serde_json::json!({ "project_name": "ProjA" })),
        );
        let ev2 = ThreadEvent::new(card_id, ThreadEventKind::Assistant, "bot", "line 2", None);
        let p1 = append_event_to_dir_returning(&dir, card_id, &ev1).unwrap();
        let p2 = append_event_to_dir_returning(&dir, card_id, &ev2).unwrap();

        // 1. Delete .meta.json -> rebuilds on read
        std::fs::remove_file(&meta_path).unwrap();
        let s = read_thread_summary_from_dir(&dir, card_id).unwrap();
        assert_eq!(s.event_count, 2);
        assert_eq!(s.last_event.as_ref().unwrap().id, p2.id);
        assert_eq!(s.project_name.as_deref(), Some("ProjA"));
        assert!(meta_path.exists(), "sidecar should be backfilled after miss");

        // 2. Corrupt .meta.json -> rebuilds on read
        std::fs::write(&meta_path, b"{not valid json").unwrap();
        let s = read_thread_summary_from_dir(&dir, card_id).unwrap();
        assert_eq!(s.event_count, 2);
        assert_eq!(s.last_event.as_ref().unwrap().id, p2.id);

        // 3. External append to .jsonl -> jsonl_len mismatch triggers rebuild
        let mut ev3 = ThreadEvent::new(card_id, ThreadEventKind::Log, "ext", "external line 3", None);
        ev3.seq = 3;
        {
            let mut f = OpenOptions::new().append(true).open(&jsonl_path).unwrap();
            writeln!(f, "{}", serde_json::to_string(&ev3).unwrap()).unwrap();
        }
        let s = read_thread_summary_from_dir(&dir, card_id).unwrap();
        assert_eq!(s.event_count, 3);
        assert_eq!(s.last_event.as_ref().unwrap().id, ev3.id);
        assert_eq!(s.jsonl_len, std::fs::metadata(&jsonl_path).unwrap().len());

        // 4. External truncate of .jsonl to first line -> jsonl_len mismatch triggers rebuild
        let first_line = format!("{}\n", serde_json::to_string(&p1).unwrap());
        std::fs::write(&jsonl_path, &first_line).unwrap();
        let s = read_thread_summary_from_dir(&dir, card_id).unwrap();
        assert_eq!(s.event_count, 1);
        assert_eq!(s.last_event.as_ref().unwrap().id, p1.id);
        assert_eq!(s.jsonl_len, first_line.len() as u64);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn sidecar_backfill_tolerates_read_only_directory() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("bark_test_sidecar_ro_{}", uuid::Uuid::new_v4()));
        create_dir_all(&dir).unwrap();
        let card_id = "ro-card";
        let slug = crate::util::slug::to_slug(card_id);
        let jsonl_path = dir.join(format!("{}.jsonl", slug));
        let meta_path = dir.join(format!("{}.meta.json", slug));

        let ev = ThreadEvent::new(card_id, ThreadEventKind::User, "alice", "read-only test", None);
        std::fs::write(&jsonl_path, format!("{}\n", serde_json::to_string(&ev).unwrap())).unwrap();

        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let summary = read_thread_summary_from_dir(&dir, card_id).unwrap();
        assert_eq!(summary.event_count, 1);
        assert_eq!(summary.last_event.as_ref().unwrap().id, ev.id);
        assert!(!meta_path.exists());

        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_thread_file_at_removes_jsonl_lock_and_meta() {
        let root = std::env::temp_dir().join(format!("bark_test_del_at_{}", uuid::Uuid::new_v4()));
        let threads_dir = root.join(".board").join("threads");
        let card_id = "delete-me";
        let ev = ThreadEvent::new(card_id, ThreadEventKind::User, "alice", "bye", None);
        append_event_to_dir_returning(&threads_dir, card_id, &ev).unwrap();

        let slug = crate::util::slug::to_slug(card_id);
        let jsonl = threads_dir.join(format!("{}.jsonl", slug));
        let lock = threads_dir.join(format!("{}.jsonl.lock", slug));
        let meta = threads_dir.join(format!("{}.meta.json", slug));
        assert!(jsonl.exists());
        assert!(lock.exists());
        assert!(meta.exists());

        assert!(delete_thread_file_at(&root, card_id).unwrap());
        assert!(!jsonl.exists());
        assert!(!lock.exists());
        assert!(!meta.exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn count_threads_in_project_counts_unique_cards_without_threads_dir() {
        let root = std::env::temp_dir().join(format!("bark_test_count_proj_{}", uuid::Uuid::new_v4()));
        create_dir_all(&root).unwrap();

        let mut b1 = crate::models::Board::new("Board One");
        b1.cards.push(Card::new("card-1", "One", "todo"));
        b1.cards.push(Card::new("card-2", "Two", "doing"));
        b1.cards.push(Card::new("card-2", "Two Dup", "doing"));
        std::fs::write(root.join("alpha.board"), serde_yaml::to_string(&b1).unwrap()).unwrap();

        let mut b2 = crate::models::Board::new("Board Two");
        b2.cards.push(Card::new("card-2", "Two Cross-Board Dup", "todo"));
        b2.cards.push(Card::new("card-3", "Three", "done"));
        std::fs::write(root.join("beta.board"), serde_yaml::to_string(&b2).unwrap()).unwrap();

        // Malformed board file should be skipped gracefully
        std::fs::write(root.join("broken.board"), "not: [valid: yaml").unwrap();

        assert!(!root.join(".board").join("threads").exists());
        assert_eq!(count_threads_in_project(&root).unwrap(), 3);
        assert_eq!(list_threads_in_project(&root).unwrap().len(), 3);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn list_threads_loads_autopilot_once_and_matches_full_replay() {
        let root = std::env::temp_dir().join(format!("bark_test_list_ap_{}", uuid::Uuid::new_v4()));
        let threads_dir = root.join(".board").join("threads");
        create_dir_all(&threads_dir).unwrap();

        let mut board = crate::models::Board::new("Tasks");
        for i in 0..8 {
            let cid = format!("card-{i}");
            let col = if i % 3 == 0 { "done" } else { "todo" };
            board.cards.push(Card::new(&cid, format!("Card {i}"), col));
            let ev = ThreadEvent::new(
                &cid,
                ThreadEventKind::User,
                "alice",
                format!("msg {i}"),
                Some(serde_json::json!({ "project_name": "BenchProj" })),
            );
            append_event_to_dir_returning(&threads_dir, &cid, &ev).unwrap();
        }

        let mut autopilot = crate::agent::autopilot::AutopilotState {
            board_name: "tasks".to_string(),
            ..Default::default()
        };
        autopilot.proposals.insert(
            "card-1".to_string(),
            crate::agent::autopilot::PlanProposal {
                card_id: "card-1".to_string(),
                card_title: "Card 1".to_string(),
                proposed_at: Utc::now(),
                proposed_by: "agent".to_string(),
                requirements: Vec::new(),
                children: Vec::new(),
                estimated_total_effort: 1,
                risk_level: "low".to_string(),
                rationale: "test".to_string(),
                summary: None,
                research: Vec::new(),
                risks: Vec::new(),
                target_files: Vec::new(),
            },
        );

        let live = BoardLiveness::default();
        let mut load_calls = 0usize;
        let summaries = list_threads_with_sources(
            &board,
            "tasks",
            Some(&threads_dir),
            Some(&root),
            &live,
            |_| {
                load_calls += 1;
                autopilot.clone()
            },
        );

        assert_eq!(
            load_calls, 1,
            "list_threads must load AutopilotState once per board, not once per card"
        );
        assert_eq!(summaries.len(), 8);

        let card1 = summaries.iter().find(|s| s.id == "card-1").unwrap();
        assert_eq!(card1.status_group, "needs_you");

        for s in &summaries {
            let replayed = read_events_from_dir(&threads_dir, &s.id).unwrap();
            let card = board.cards.iter().find(|c| c.id == s.id).unwrap();
            let (exp_root, exp_name, exp_ws) =
                extract_thread_project_metadata(Some(card), &replayed, Some(&root));
            assert_eq!(s.event_count, replayed.len());
            assert_eq!(
                s.last_event.as_ref().map(|e| &e.id),
                replayed.last().map(|e| &e.id)
            );
            assert_eq!(s.project_root, exp_root);
            assert_eq!(s.project_name, exp_name);
            assert_eq!(s.workspace_strategy, exp_ws);
        }

        let _ = std::fs::remove_dir_all(&root);
    }
}
