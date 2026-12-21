//! Shared server state (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

#[derive(Clone)]
pub(crate) struct ChatRuntime {
    pub(crate) pid: Option<u32>,
    pub(crate) turn_id: String,
    pub(crate) provider: String,
}

pub(crate) struct ActiveVoiceRecording {
    pub(crate) child: std::process::Child,
    pub(crate) wav_path: std::path::PathBuf,
    pub(crate) started_at: Instant,
}

#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) board_name: Option<String>,
    pub(crate) host: String,
    pub(crate) token: Option<String>,
    pub(crate) tx: broadcast::Sender<String>,
    pub(crate) thread_tx: broadcast::Sender<barkcli_core::threads::ThreadEvent>,
    pub(crate) code_cache: Arc<Mutex<Option<CodeCache>>>,
    pub(crate) review_queue_cache: Arc<ReviewQueueCache>,
    /// One live read-only chat turn per thread. Chat turns run in the project
    /// root, not a worktree, so they must be stopped explicitly.
    pub(crate) chat: Arc<StdMutex<HashMap<String, ChatRuntime>>>,
    /// Active voice recording process if microphone dictation is active.
    pub(crate) voice_recording: Arc<StdMutex<Option<ActiveVoiceRecording>>>,
    /// Monotonic process start time; feeds `uptime_seconds` on `/api/ping`.
    pub(crate) started_at: Instant,
}

impl AppState {
    /// Evict cached review queue snapshots for the active project and schedule
    /// an immediate background refresh.
    pub(crate) fn invalidate_review_queue_current_project(&self) {
        let root = project_root_or_cwd();
        self.review_queue_cache.invalidate_project(&root);
    }
}

pub(crate) struct CodeCache {
    pub(crate) root: String,
    pub(crate) built_at: Instant,
    pub(crate) index: Arc<SymbolIndex>,
}
