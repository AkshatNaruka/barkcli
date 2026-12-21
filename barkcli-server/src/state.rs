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
    pub(crate) code_cache: Arc<CodeCacheState>,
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

pub(crate) const CODE_CACHE_TTL_SECS: u64 = 5;

pub(crate) struct CodeCacheState {
    pub(crate) cache: StdMutex<Option<CodeCache>>,
    pub(crate) rebuild_lock: Mutex<()>,
}

impl CodeCacheState {
    pub(crate) fn new() -> Self {
        Self {
            cache: StdMutex::new(None),
            rebuild_lock: Mutex::new(()),
        }
    }

    pub(crate) fn get_fresh(&self, root: &str) -> Option<Arc<SymbolIndex>> {
        let guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .as_ref()
            .filter(|c| c.root == root && c.built_at.elapsed().as_secs() <= CODE_CACHE_TTL_SECS)
            .map(|c| c.index.clone())
    }

    pub(crate) async fn get_or_rebuild(&self, root: &str) -> Result<Arc<SymbolIndex>, ServerError> {
        self.get_or_rebuild_with(root, |path| SymbolIndex::build(&path))
            .await
    }

    pub(crate) async fn get_or_rebuild_with<F>(
        &self,
        root: &str,
        build: F,
    ) -> Result<Arc<SymbolIndex>, ServerError>
    where
        F: FnOnce(std::path::PathBuf) -> SymbolIndex + Send + 'static,
    {
        if let Some(index) = self.get_fresh(root) {
            return Ok(index);
        }

        let _rebuild_guard = self.rebuild_lock.lock().await;

        // Re-check under the short StdMutex lock in case another task rebuilt
        // the index for this root while we waited for `rebuild_lock`.
        if let Some(index) = self.get_fresh(root) {
            return Ok(index);
        }

        let root_path = std::path::PathBuf::from(root);
        let index = tokio::task::spawn_blocking(move || Arc::new(build(root_path)))
            .await
            .map_err(|e| ServerError::internal(e.to_string()))?;

        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(CodeCache {
            root: root.to_string(),
            built_at: Instant::now(),
            index: index.clone(),
        });
        Ok(index)
    }
}

pub(crate) struct CodeCache {
    pub(crate) root: String,
    pub(crate) built_at: Instant,
    pub(crate) index: Arc<SymbolIndex>,
}
