//! Background-indexed, single-flight-coalesced in-memory cache for
//! `GET /api/review/queue`.
//!
//! Snapshots are keyed by `(project_root, board_name, include_doing)` and
//! validated against a lightweight filesystem/git-ref metadata fingerprint plus
//! a short TTL. Rebuilds always run on Tokio's blocking pool and never hold the
//! cache lock across `build_queue` or disk I/O.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use barkcli_core::commands::review_queue::{build_queue, QueueItem};
use barkcli_core::models::Board;
use tokio::sync::{watch, Notify};

use crate::recent_projects::{project_root_or_cwd, read_desktop_recent_project_roots};

/// Default TTL for cached review queue snapshots. Acts as a safety net for
/// external git operations in non-active recent projects.
pub(crate) const DEFAULT_REVIEW_QUEUE_TTL: Duration = Duration::from_secs(30);

/// Cache key for a precomputed review queue snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ReviewQueueKey {
    pub(crate) project_root: PathBuf,
    pub(crate) board_name: String,
    pub(crate) include_doing: bool,
}

/// Cached review queue snapshot for a single `(project_root, board_name, include_doing)`.
#[derive(Clone)]
pub(crate) struct ReviewQueueEntry {
    pub(crate) items: Arc<Vec<QueueItem>>,
    pub(crate) fingerprint: u64,
    pub(crate) built_at: Instant,
}

type InFlightKey = (PathBuf, String);
type InFlightResult = Result<Arc<Vec<QueueItem>>, String>;
type InFlightRx = watch::Receiver<Option<InFlightResult>>;

#[derive(Default)]
struct ReviewQueueCacheInner {
    entries: HashMap<ReviewQueueKey, ReviewQueueEntry>,
    in_flight: HashMap<InFlightKey, InFlightRx>,
    project_epochs: HashMap<PathBuf, u64>,
}

/// Shared, thread-safe review queue cache stored on `AppState`.
pub(crate) struct ReviewQueueCache {
    inner: StdMutex<ReviewQueueCacheInner>,
    ttl: Duration,
    refresh_notify: Arc<Notify>,
    build_count: AtomicU64,
    #[cfg(test)]
    root_build_counts: StdMutex<HashMap<PathBuf, u64>>,
}

impl ReviewQueueCache {
    pub(crate) fn new() -> Self {
        Self::with_ttl(DEFAULT_REVIEW_QUEUE_TTL)
    }

    pub(crate) fn with_ttl(ttl: Duration) -> Self {
        Self {
            inner: StdMutex::new(ReviewQueueCacheInner::default()),
            ttl,
            refresh_notify: Arc::new(Notify::new()),
            build_count: AtomicU64::new(0),
            #[cfg(test)]
            root_build_counts: StdMutex::new(HashMap::new()),
        }
    }

    pub(crate) fn refresh_notify(&self) -> Arc<Notify> {
        self.refresh_notify.clone()
    }

    #[cfg(test)]
    pub(crate) fn build_count(&self) -> u64 {
        self.build_count.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(crate) fn build_count_for(&self, root: &Path) -> u64 {
        let canonical = canonicalize_or_self(root);
        self.root_build_counts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&canonical)
            .copied()
            .unwrap_or(0)
    }

    #[cfg(test)]
    pub(crate) fn cached_project_roots(&self) -> HashSet<PathBuf> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .entries
            .keys()
            .map(|k| k.project_root.clone())
            .collect()
    }

    /// Evict cached entries for `project_root`, bump its epoch so any
    /// in-flight build won't write back stale data, and wake the background
    /// refresher.
    pub(crate) fn invalidate_project(&self, project_root: &Path) {
        let canonical = canonicalize_or_self(project_root);
        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.entries.retain(|k, _| k.project_root != canonical);
            let epoch = guard.project_epochs.entry(canonical).or_insert(0);
            *epoch = epoch.wrapping_add(1);
        }
        self.refresh_notify.notify_one();
    }

    /// Evict all cached entries and wake the background refresher.
    #[allow(dead_code)]
    pub(crate) fn invalidate_all(&self) {
        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.entries.clear();
            for epoch in guard.project_epochs.values_mut() {
                *epoch = epoch.wrapping_add(1);
            }
        }
        self.refresh_notify.notify_one();
    }

    /// Bound memory usage by retaining only entries belonging to `allowed_roots`.
    pub(crate) fn retain_projects(&self, allowed_roots: &[PathBuf]) {
        let allowed: HashSet<PathBuf> = allowed_roots
            .iter()
            .map(|r| canonicalize_or_self(r))
            .collect();
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.entries.retain(|k, _| allowed.contains(&k.project_root));
        guard.project_epochs.retain(|root, _| allowed.contains(root));
    }

    /// Read a warm, matching snapshot from memory without touching disk.
    fn get_fresh(
        &self,
        canonical_root: &Path,
        board_name: &str,
        include_doing: bool,
        fingerprint: u64,
    ) -> Option<Arc<Vec<QueueItem>>> {
        let key = ReviewQueueKey {
            project_root: canonical_root.to_path_buf(),
            board_name: board_name.to_string(),
            include_doing,
        };
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.entries.get(&key)?;
        if entry.fingerprint == fingerprint && entry.built_at.elapsed() <= self.ttl {
            Some(entry.items.clone())
        } else {
            None
        }
    }

    /// Return the cached queue for `(project_root, board_name, include_doing)`
    /// if fresh; otherwise coalesce concurrent callers onto a single blocking
    /// `build_queue(..., true)` execution and populate both `include_doing=true`
    /// and `include_doing=false` snapshots.
    pub(crate) async fn get_or_build_board_queue(
        self: &Arc<Self>,
        project_root: &Path,
        board_name: &str,
        include_doing: bool,
        fingerprint: u64,
    ) -> Result<Arc<Vec<QueueItem>>, String> {
        let canonical = canonicalize_or_self(project_root);

        if let Some(items) = self.get_fresh(&canonical, board_name, include_doing, fingerprint) {
            return Ok(items);
        }

        let in_flight_key = (canonical.clone(), board_name.to_string());
        let (mut rx, leader_tx, start_epoch) = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let key = ReviewQueueKey {
                project_root: canonical.clone(),
                board_name: board_name.to_string(),
                include_doing,
            };
            if let Some(entry) = guard.entries.get(&key) {
                if entry.fingerprint == fingerprint && entry.built_at.elapsed() <= self.ttl {
                    return Ok(entry.items.clone());
                }
            }
            if let Some(existing_rx) = guard.in_flight.get(&in_flight_key) {
                (existing_rx.clone(), None, 0)
            } else {
                let (tx, rx) = watch::channel(None);
                guard.in_flight.insert(in_flight_key.clone(), rx.clone());
                let epoch = guard.project_epochs.get(&canonical).copied().unwrap_or(0);
                (rx, Some(tx), epoch)
            }
        };

        if let Some(tx) = leader_tx {
            let cache = Arc::clone(self);
            let root_for_build = canonical.clone();
            let board_for_build = board_name.to_string();
            let key_for_cleanup = in_flight_key;

            // Run in a detached task so cancelling one waiting HTTP request
            // never strands other coalesced waiters or leaks `in_flight`.
            tokio::spawn(async move {
                let build_root = root_for_build.clone();
                let build_board = board_for_build.clone();
                let cache_for_count = Arc::clone(&cache);
                let count_root = build_root.clone();
                let built: InFlightResult = tokio::task::spawn_blocking(move || {
                    cache_for_count.build_count.fetch_add(1, Ordering::SeqCst);
                    #[cfg(test)]
                    {
                        let mut counts = cache_for_count
                            .root_build_counts
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        *counts.entry(count_root).or_insert(0) += 1;
                    }
                    #[cfg(not(test))]
                    let _ = count_root;
                    build_board_queue_blocking(&build_root, &build_board)
                })
                .await
                .map_err(|e| format!("review queue worker panicked: {}", e))
                .and_then(|res| res);

                {
                    let mut guard = cache.inner.lock().unwrap_or_else(|e| e.into_inner());
                    guard.in_flight.remove(&key_for_cleanup);
                    let current_epoch = guard
                        .project_epochs
                        .get(&root_for_build)
                        .copied()
                        .unwrap_or(0);
                    if current_epoch == start_epoch {
                        if let Ok(ref all_items) = built {
                            let now = Instant::now();
                            let review_only: Arc<Vec<QueueItem>> = Arc::new(
                                all_items
                                    .iter()
                                    .filter(|item| item.column == "review")
                                    .cloned()
                                    .collect(),
                            );
                            guard.entries.insert(
                                ReviewQueueKey {
                                    project_root: root_for_build.clone(),
                                    board_name: board_for_build.clone(),
                                    include_doing: true,
                                },
                                ReviewQueueEntry {
                                    items: Arc::clone(all_items),
                                    fingerprint,
                                    built_at: now,
                                },
                            );
                            guard.entries.insert(
                                ReviewQueueKey {
                                    project_root: root_for_build,
                                    board_name: board_for_build,
                                    include_doing: false,
                                },
                                ReviewQueueEntry {
                                    items: review_only,
                                    fingerprint,
                                    built_at: now,
                                },
                            );
                        }
                    }
                }

                let _ = tx.send(Some(built));
            });
        }

        // Wait for the leader to publish its result.
        let all_items = loop {
            if let Some(res) = rx.borrow().clone() {
                break res?;
            }
            if rx.changed().await.is_err() {
                return Err("review queue rebuild channel closed".to_string());
            }
        };

        if include_doing {
            Ok(all_items)
        } else {
            if let Some(cached) = self.get_fresh(&canonical, board_name, false, fingerprint) {
                return Ok(cached);
            }
            Ok(Arc::new(
                all_items
                    .iter()
                    .filter(|item| item.column == "review")
                    .cloned()
                    .collect(),
            ))
        }
    }

    /// Warm or refresh all dirty boards across the current project and desktop
    /// recent projects. Evicts any cached roots no longer in the allowed set.
    pub(crate) async fn refresh_known_projects(self: &Arc<Self>) {
        let project_snapshots = tokio::task::spawn_blocking(|| {
            let roots = collect_allowed_project_roots();
            roots
                .into_iter()
                .map(|root| {
                    let (fingerprint, boards) = compute_project_fingerprint(&root);
                    (root, fingerprint, boards)
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();

        let allowed_roots: Vec<PathBuf> = project_snapshots
            .iter()
            .map(|(root, _, _)| root.clone())
            .collect();
        self.retain_projects(&allowed_roots);

        for (root, fingerprint, boards) in project_snapshots {
            for board_name in boards {
                if self
                    .get_fresh(&root, &board_name, true, fingerprint)
                    .is_some()
                {
                    continue;
                }
                let _ = self
                    .get_or_build_board_queue(&root, &board_name, true, fingerprint)
                    .await;
            }
        }
    }
}

pub(crate) fn canonicalize_or_self(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Collect the canonicalized, deduplicated list of project roots bounded to the
/// current project plus desktop recent projects.
pub(crate) fn collect_allowed_project_roots() -> Vec<PathBuf> {
    let current = canonicalize_or_self(&project_root_or_cwd());
    let mut roots = vec![current];
    for root in read_desktop_recent_project_roots() {
        let canonical = canonicalize_or_self(&root);
        if !roots.iter().any(|known| known == &canonical) {
            roots.push(canonical);
        }
    }
    roots
}

/// Compute a lightweight staleness fingerprint for `root` using `.board` file
/// metadata, `.board/receipts` metadata, `.board/tasks` metadata, and git ref
/// metadata/pointers. Also returns the sorted list of board names at `root`.
///
/// Never parses YAML/JSON or spawns `git`.
pub(crate) fn compute_project_fingerprint(root: &Path) -> (u64, Vec<String>) {
    let mut hasher = DefaultHasher::new();
    let mut board_names = Vec::new();

    // 1. Root *.board files
    if let Ok(entries) = std::fs::read_dir(root) {
        let mut board_paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|ext| ext.to_str()) == Some("board"))
            .collect();
        board_paths.sort();
        for path in board_paths {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                board_names.push(stem.to_string());
            }
            hash_file_meta(&path, &mut hasher, false);
        }
    }

    // 2. .board/receipts directory and receipt JSON files
    let receipts_dir = root.join(".board").join("receipts");
    hash_dir_files(&receipts_dir, Some("json"), true, &mut hasher);

    // 3. .board/tasks JSON files (used by build_queue for session/branch resolution).
    // Do not hash the tasks directory's own mtime because `TaskQueue::load`
    // acquires/releases a lockfile inside `.board/tasks` during reads.
    let tasks_dir = root.join(".board").join("tasks");
    hash_dir_files(&tasks_dir, Some("json"), false, &mut hasher);

    // 4. Git refs (HEAD, packed-refs, refs/heads/**)
    if let Some(git_dir) = resolve_git_dir(root) {
        hash_file_meta(&git_dir.join("HEAD"), &mut hasher, true);
        hash_file_meta(&git_dir.join("packed-refs"), &mut hasher, false);
        hash_git_refs_tree(&git_dir.join("refs").join("heads"), 0, &mut hasher);
    }

    (hasher.finish(), board_names)
}

fn build_board_queue_blocking(root: &Path, board_name: &str) -> Result<Arc<Vec<QueueItem>>, String> {
    let board_path = barkcli_core::storage::board_file::board_path_at(root, board_name)
        .map_err(|e| format!("invalid board '{}': {}", board_name, e))?;
    let content = std::fs::read_to_string(&board_path)
        .map_err(|e| format!("failed to read board '{}': {}", board_name, e))?;
    let board: Board = serde_yaml::from_str(&content)
        .map_err(|e| format!("failed to parse board '{}': {}", board_name, e))?;
    let items = build_queue(root, &board, board_name, true).map_err(|e| e.to_string())?;
    Ok(Arc::new(items))
}

fn resolve_git_dir(root: &Path) -> Option<PathBuf> {
    let dot_git = root.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    if dot_git.is_file() {
        let content = std::fs::read_to_string(&dot_git).ok()?;
        let rest = content.trim().strip_prefix("gitdir:")?.trim();
        let p = PathBuf::from(rest);
        let resolved = if p.is_absolute() { p } else { root.join(p) };
        if resolved.is_dir() {
            return Some(resolved);
        }
    }
    None
}

fn hash_dir_files(
    dir: &Path,
    ext_filter: Option<&str>,
    include_dir_meta: bool,
    hasher: &mut DefaultHasher,
) {
    if include_dir_meta {
        hash_file_meta(dir, hasher, false);
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| match ext_filter {
            Some(ext) => p.extension().and_then(|e| e.to_str()) == Some(ext),
            None => true,
        })
        .collect();
    paths.sort();
    for path in paths {
        hash_file_meta(&path, hasher, false);
    }
}

fn hash_git_refs_tree(dir: &Path, depth: u8, hasher: &mut DefaultHasher) {
    if depth > 6 {
        return;
    }
    hash_file_meta(dir, hasher, false);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            hash_git_refs_tree(&path, depth + 1, hasher);
        } else {
            // Ref files are tiny (~41 bytes); hashing their bytes ensures
            // back-to-back commits within the same filesystem mtime tick
            // always invalidate the fingerprint.
            hash_file_meta(&path, hasher, true);
        }
    }
}

fn hash_file_meta(path: &Path, hasher: &mut DefaultHasher, include_small_content: bool) {
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    path.to_string_lossy().hash(hasher);
    meta.len().hash(hasher);
    if let Ok(mtime) = meta.modified() {
        if let Ok(d) = mtime.duration_since(UNIX_EPOCH) {
            d.as_nanos().hash(hasher);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.ino().hash(hasher);
        meta.ctime().hash(hasher);
        meta.ctime_nsec().hash(hasher);
    }
    if include_small_content && meta.is_file() && meta.len() <= 256 {
        if let Ok(bytes) = std::fs::read(path) {
            bytes.hash(hasher);
        }
    }
}
