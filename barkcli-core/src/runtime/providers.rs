use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use anyhow::{anyhow, Context, Result};
use serde_json::Value;

use super::event::{RunOutcome, RuntimeEvent, StartRun};
use super::provider::{
    EventSink, ProviderAdapter, ProviderCapabilities, ProviderStatus, RunHandle,
};

fn is_installed(command: &str) -> bool {
    #[cfg(windows)]
    let lookup = "where";
    #[cfg(not(windows))]
    let lookup = "which";
    Command::new(lookup)
        .arg(command)
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

fn version_of(command: &str) -> Option<String> {
    let output = Command::new(command).arg("--version").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text.lines().next().unwrap_or(&text).to_string())
    }
}

fn json_command(command: &str, args: &[&str]) -> Option<Value> {
    let output = Command::new(command).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    serde_json::from_slice(&output.stdout).ok()
}

/// Reads the real local credential state. `None` means we genuinely cannot
/// tell (command missing, older CLI, malformed output) rather than "ready".
fn auth_state(id: &str) -> Option<bool> {
    match id {
        "opencode" => {
            if let Some(value) = json_command("opencode", &["auth", "list", "--format", "json"]) {
                if let Some(authenticated) = parse_opencode_auth(&value) {
                    if authenticated {
                        return Some(true);
                    }
                }
            }
            // `auth list` can fail when the local service cannot bind a port.
            // Fall back to the credential store and environment the CLI uses.
            let home = std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"));
            if let Some(home) = home {
                let path = Path::new(&home)
                    .join(".local")
                    .join("share")
                    .join("opencode")
                    .join("auth.json");
                if let Ok(data) = std::fs::read(&path) {
                    if let Ok(value) = serde_json::from_slice::<Value>(&data) {
                        if value.as_object().is_some_and(|entries| !entries.is_empty()) {
                            return Some(true);
                        }
                    }
                }
            }
            let has_env = ["ANTHROPIC_API_KEY", "OPENAI_API_KEY", "OPENROUTER_API_KEY"]
                .iter()
                .any(|key| std::env::var_os(key).is_some_and(|value| !value.is_empty()));
            Some(has_env)
        }
        "claude-code" => {
            let value = json_command("claude", &["auth", "status"])?;
            parse_claude_auth(&value)
        }
        "codex" => {
            let home = std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))?;
            let path = Path::new(&home).join(".codex").join("auth.json");
            let size = std::fs::metadata(&path).ok().map(|meta| meta.len())?;
            Some(size > 2)
        }
        "human" => Some(true),
        _ => None,
    }
}

/// Public auth hint used by run failure messages so the UI can tell the user
/// exactly how to fix an authentication failure instead of offering code fixes.
pub fn auth_hint_for(id: &str) -> Option<String> {
    auth_metadata(id).1
}

fn auth_metadata(id: &str) -> (Option<String>, Option<String>) {
    match id {
        "opencode" => (
            Some("opencode auth login".into()),
            Some("Run `opencode auth login` and choose a provider.".into()),
        ),
        "claude-code" => (
            Some("claude auth login".into()),
            Some("Run `claude auth login`, or set ANTHROPIC_API_KEY.".into()),
        ),
        "codex" => (
            Some("codex login".into()),
            Some("Run `codex login` to create ~/.codex/auth.json.".into()),
        ),
        "cursor" => (
            Some("cursor-agent login".into()),
            Some("Install Cursor and sign in; Bark detects `cursor-agent`.".into()),
        ),
        "grok-build" => (
            Some("grok auth login".into()),
            Some("Install the Grok Build CLI and sign in.".into()),
        ),
        "antigravity" => (
            Some("antigravity auth login".into()),
            Some("Install the Antigravity CLI and sign in.".into()),
        ),
        "kimi" => (
            Some("kimi auth login".into()),
            Some("Install Kimi Code and sign in.".into()),
        ),
        "muse-code" => (
            Some("muse auth login".into()),
            Some("Install Muse Code and sign in.".into()),
        ),
        _ => (None, None),
    }
}

fn status_for(
    id: &'static str,
    name: &'static str,
    command: &'static str,
    capabilities: ProviderCapabilities,
    detail: Option<String>,
) -> ProviderStatus {
    let available = is_installed(command);
    let (auth_command, auth_hint) = auth_metadata(id);
    let settings = crate::settings::load();
    let keys: &[&str] = match id {
        "claude-code" | "claude" => &["ANTHROPIC_API_KEY"],
        "codex" | "openai" => &["OPENAI_API_KEY"],
        // OpenCode runs whichever provider the user configured, so any stored
        // provider key makes it usable.
        "opencode" => &[
            "ANTHROPIC_API_KEY",
            "OPENAI_API_KEY",
            "OPENROUTER_API_KEY",
            "GEMINI_API_KEY",
        ],
        _ => &[],
    };
    let stored_key = keys.iter().any(|key| settings.has_secret(key));
    let (authenticated, auth_source) = match auth_state(id) {
        Some(true) => (Some(true), Some("cli".to_string())),
        case => {
            if stored_key {
                (Some(true), Some("env".to_string()))
            } else {
                (case, Some("none".to_string()))
            }
        }
    };
    let status = ProviderStatus {
        id: id.to_string(),
        name: name.to_string(),
        available,
        runnable: true,
        version: if available { version_of(command) } else { None },
        command: command.to_string(),
        detail,
        authenticated: if available { authenticated } else { None },
        auth_source,
        auth_command,
        auth_hint,
        selectable: false,
        blocked_reason: None,
        capabilities,
    };
    status.finalize()
}

fn opencode_models() -> Vec<String> {
    let output = match Command::new("opencode").arg("models").output() {
        Ok(output) if output.status.success() => output,
        _ => return Vec::new(),
    };
    let mut models = parse_model_lines(&String::from_utf8_lossy(&output.stdout));
    // Prioritize high-availability free & standard models at the front
    let priority = [
        "opencode/pulse-alpha-free",
        "opencode/crouton-alpha-free",
        "opencode/flint-40b-free",
        "opencode/nemotron-3.5-lightning-free",
        "openai/gpt-4o",
        "anthropic/claude-sonnet-4-6",
    ];
    for p in priority.iter().rev() {
        if let Some(pos) = models.iter().position(|m| m == p) {
            let m = models.remove(pos);
            models.insert(0, m);
        }
    }
    models
}

/// Parse the newline-delimited model ids a CLI prints. Blank lines, comments,
/// and duplicates are ignored; an empty result means free-form models.
fn parse_model_lines(stdout: &str) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    for line in stdout.lines() {
        let line = line.trim();
        if !line.is_empty() && !line.starts_with('#') {
            seen.insert(line.to_string());
        }
    }
    seen.into_iter().collect()
}

fn parse_opencode_auth(value: &Value) -> Option<bool> {
    value
        .as_array()
        .map(|entries| !entries.is_empty())
}

fn parse_claude_auth(value: &Value) -> Option<bool> {
    value
        .get("loggedIn")
        .or_else(|| value.get("logged_in"))
        .and_then(Value::as_bool)
}

fn opencode_capabilities() -> ProviderCapabilities {
    ProviderCapabilities {
        resume: true,
        stream_json: true,
        tool_events: true,
        approvals: false,
        questions: false,
        fork: true,
        usage: false,
        skills: true,
        mcp: true,
        headless: true,
        live_input: false,
    }
}

/// Reads model slugs from T3 Code cache files when present on the host system.
pub fn t3_cached_models(provider_id: &str) -> Vec<String> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from);
    let home = match home {
        Some(h) => h,
        None => return Vec::new(),
    };
    let cache_dir = home.join(".t3").join("caches");
    if !cache_dir.exists() {
        return Vec::new();
    }

    let filenames = match provider_id {
        "claude-code" | "claude" => vec!["claudeAgent.json", "claude.json"],
        "codex" => vec!["codex.json"],
        "opencode" => vec!["opencode.json"],
        "antigravity" => vec!["antigravity.json"],
        "cursor" => vec!["cursor.json"],
        "grok-build" | "grok" => vec!["grok.json"],
        "kimi" => vec!["kimi.json"],
        "muse-code" | "muse" => vec!["muse.json"],
        _ => vec![],
    };

    let mut results = Vec::new();
    for fname in filenames {
        let p = cache_dir.join(fname);
        if let Ok(bytes) = std::fs::read(&p) {
            if let Ok(val) = serde_json::from_slice::<Value>(&bytes) {
                if let Some(models) = val.get("models").and_then(Value::as_array) {
                    for m in models {
                        if let Some(slug) = m.get("slug").and_then(Value::as_str) {
                            let slug = slug.trim();
                            if !slug.is_empty() && !results.contains(&slug.to_string()) {
                                results.push(slug.to_string());
                            }
                        }
                    }
                }
            }
        }
    }
    results
}

fn claude_models() -> Vec<String> {
    let mut models = Vec::new();
    for m in t3_cached_models("claude-code") {
        if !models.contains(&m) {
            models.push(m);
        }
    }
    let standard = [
        "claude-opus-5-5",
        "claude-sonnet-5-5",
        "claude-3-7-sonnet",
        "claude-3-5-sonnet",
        "claude-haiku-5.5",
        "claude-opus-4-6",
        "gpt-4o",
    ];
    for m in standard {
        let s = m.to_string();
        if !models.contains(&s) {
            models.push(s);
        }
    }
    models
}

fn codex_models() -> Vec<String> {
    let mut models = Vec::new();
    let home = std::env::var_os("CODEX_HOME").map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".codex")));
    let catalog = home.and_then(|home| std::fs::read(home.join("models_cache.json")).ok())
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    if let Some(arr) = catalog.as_ref().and_then(|value| value.get("models")).and_then(Value::as_array) {
        for model in arr {
            if model.get("visibility").and_then(Value::as_str) != Some("hide") {
                if let Some(slug) = model.get("slug").and_then(Value::as_str) {
                    let s = slug.trim().to_string();
                    if !s.is_empty() && !models.contains(&s) {
                        models.push(s);
                    }
                }
            }
        }
    }
    for m in t3_cached_models("codex") {
        if !models.contains(&m) {
            models.push(m);
        }
    }
    let standard = [
        "gpt-6.2-sol",
        "gpt-5.3-codex",
        "gpt-5",
        "gpt-4.5-preview",
        "gpt-4o",
        "o3",
        "o3-mini",
        "o1",
    ];
    for m in standard {
        let s = m.to_string();
        if !models.contains(&s) {
            models.push(s);
        }
    }
    models
}

fn claude_capabilities() -> ProviderCapabilities {
    ProviderCapabilities {
        resume: true,
        stream_json: true,
        tool_events: true,
        approvals: false,
        questions: false,
        fork: true,
        usage: true,
        skills: true,
        mcp: true,
        headless: true,
        // Started with `--input-format stream-json` and a piped stdin; see
        // runtime::live for the protocol and when input closes.
        live_input: true,
    }
}

fn codex_capabilities() -> ProviderCapabilities {
    ProviderCapabilities {
        // Each build gets a fresh worktree with the saved thread context.
        // Do not advertise native resume until the adapter forwards it.
        resume: false,
        stream_json: true,
        tool_events: true,
        approvals: false,
        questions: false,
        fork: false,
        usage: true,
        skills: true,
        mcp: true,
        headless: true,
        live_input: false,
    }
}

fn opencode_session_id(run_id: &str) -> String {
    // OpenCode validates session IDs and requires the `ses` prefix.
    format!("ses_bark_{}", run_id.trim_start_matches("run_"))
}

pub struct OpencodeProvider;
impl OpencodeProvider {
    pub fn new() -> Self {
        Self
    }
}

impl Default for OpencodeProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl ProviderAdapter for OpencodeProvider {
    fn id(&self) -> &'static str {
        "opencode"
    }
    fn name(&self) -> &'static str {
        "OpenCode"
    }
    fn command(&self) -> &'static str {
        "opencode"
    }
    fn probe(&self) -> ProviderStatus {
        status_for(
            self.id(),
            self.name(),
            self.command(),
            self.capabilities(),
            Some("Run `opencode auth login` if the probe fails.".into()),
        )
    }
    fn capabilities(&self) -> ProviderCapabilities {
        opencode_capabilities()
    }
    fn models(&self) -> Vec<String> {
        opencode_models()
    }
    fn start(&self, req: StartRun, sink: EventSink) -> Result<Box<dyn RunHandle>> {
        let cmd = opencode_command(&req);
        spawn_cli(cmd, req, sink)
    }
}

/// `opencode run` reads the message from stdin when it is not a TTY and no
/// positional message is given, so the prompt never appears in `ps`/argv
/// (which also avoids ARG_MAX limits for large prompts).
fn opencode_command(req: &StartRun) -> Command {
    let mut cmd = Command::new("opencode");
    cmd.arg("run").arg("--format").arg("json");
    if let Some(model) = req.model.as_deref().filter(|m| !m.is_empty()) {
        cmd.arg("--model").arg(model);
    }
    if let Some(session) = req
        .provider_session_id
        .as_deref()
        .filter(|s| !s.trim().is_empty() && !s.starts_with("ses_bark_"))
    {
        cmd.arg("--session").arg(session);
    }
    if req.permission_mode == "plan" {
        // Read-only conversation. OpenCode's built-in plan agent has no
        // edit permissions, which is exactly what an Ask turn needs.
        cmd.arg("--agent").arg("plan");
    } else if req.permission_mode == "auto" || req.permission_mode == "full" {
        cmd.arg("--auto");
    }
    cmd
}

pub struct ClaudeProvider;
impl ClaudeProvider {
    pub fn new() -> Self {
        Self
    }
}

impl Default for ClaudeProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl ProviderAdapter for ClaudeProvider {
    fn id(&self) -> &'static str {
        "claude-code"
    }
    fn name(&self) -> &'static str {
        "Claude Code"
    }
    fn command(&self) -> &'static str {
        "claude"
    }
    fn probe(&self) -> ProviderStatus {
        status_for(
            self.id(),
            self.name(),
            self.command(),
            self.capabilities(),
            Some("Run `claude` once to authenticate if the probe fails.".into()),
        )
    }
    fn capabilities(&self) -> ProviderCapabilities {
        claude_capabilities()
    }
    fn models(&self) -> Vec<String> {
        claude_models()
    }
    fn start(&self, req: StartRun, sink: EventSink) -> Result<Box<dyn RunHandle>> {
        let cmd = claude_command(&req);
        spawn_cli_live(cmd, req, sink)
    }
}

/// `claude` invocation for a run. The prompt is not an argument: with
/// `--input-format stream-json` it is the first user message on stdin, which
/// keeps the input channel open for steering (runtime::live).
fn claude_command(req: &StartRun) -> Command {
    let mut cmd = Command::new("claude");
    cmd.arg("--print")
        .arg("--input-format")
        .arg("stream-json")
        .arg("--output-format")
        .arg("stream-json")
        .arg("--verbose")
        .arg("--include-partial-messages");
    if let Some(model) = req.model.as_deref().filter(|m| !m.is_empty()) {
        cmd.arg("--model").arg(model);
    }
    if let Some(session) = req.provider_session_id.as_deref() {
        cmd.arg("--resume").arg(session);
    } else {
        cmd.arg("--session-id").arg(uuid::Uuid::new_v4().to_string());
    }
    let mode = match req.permission_mode.as_str() {
        "full" => "bypassPermissions",
        "plan" => "plan",
        "manual" | "supervised" => "manual",
        _ => "acceptEdits",
    };
    cmd.arg("--permission-mode").arg(mode);
    // Enabled MCP servers from Settings are written beside the settings
    // file and passed here, so the toggle changes what the agent can call.
    if let Some(path) = crate::settings::load().write_mcp_config() {
        cmd.arg("--mcp-config").arg(path);
    }
    cmd
}

pub struct CodexProvider;
impl CodexProvider {
    pub fn new() -> Self {
        Self
    }
}

impl Default for CodexProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl ProviderAdapter for CodexProvider {
    fn id(&self) -> &'static str {
        "codex"
    }
    fn name(&self) -> &'static str {
        "Codex"
    }
    fn command(&self) -> &'static str {
        "codex"
    }
    fn probe(&self) -> ProviderStatus {
        status_for(
            self.id(),
            self.name(),
            self.command(),
            self.capabilities(),
            Some("Codex support is probe-first; the installed CLI's flags are authoritative.".into()),
        )
    }
    fn capabilities(&self) -> ProviderCapabilities {
        codex_capabilities()
    }
    fn models(&self) -> Vec<String> {
        codex_models()
    }
    fn start(&self, req: StartRun, sink: EventSink) -> Result<Box<dyn RunHandle>> {
        let cmd = codex_command(&req);
        spawn_cli(cmd, req, sink)
    }
}

/// `codex exec -` reads the prompt from stdin, keeping it out of argv/`ps`
/// and avoiding ARG_MAX limits for large prompts.
fn codex_command(req: &StartRun) -> Command {
    let mut cmd = Command::new("codex");
    cmd.arg("exec").arg("--json");
    if let Some(model) = req.model.as_deref().filter(|m| !m.is_empty()) {
        cmd.arg("--model").arg(model);
    }
    // `codex exec` is read-only by default. Build runs need explicit
    // workspace-write access; chat/plan turns stay read-only.
    if req.permission_mode == "auto" || req.permission_mode == "full" {
        cmd.arg("--sandbox").arg("workspace-write");
    } else {
        cmd.arg("--sandbox").arg("read-only");
    }
    cmd.arg("-");
    cmd
}

pub struct HumanProvider;
impl HumanProvider {
    pub fn new() -> Self {
        Self
    }
}

impl Default for HumanProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl ProviderAdapter for HumanProvider {
    fn id(&self) -> &'static str {
        "human"
    }
    fn name(&self) -> &'static str {
        "Human"
    }
    fn command(&self) -> &'static str {
        "human"
    }
    fn probe(&self) -> ProviderStatus {
        ProviderStatus {
            id: self.id().to_string(),
            name: self.name().to_string(),
            available: true,
            runnable: true,
            version: None,
            command: self.command().to_string(),
            detail: Some("Manual handoff: Bark writes the prompt and waits for a human.".into()),
            authenticated: Some(true),
            auth_command: None,
            auth_hint: None,
            selectable: false,
            blocked_reason: None,
            auth_source: Some("builtin".to_string()),
            capabilities: self.capabilities(),
        }
    }
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            resume: false,
            stream_json: false,
            tool_events: false,
            approvals: false,
            questions: false,
            fork: false,
            usage: false,
            skills: false,
            mcp: false,
            headless: false,
            live_input: false,
        }
    }
    fn start(&self, _req: StartRun, _sink: EventSink) -> Result<Box<dyn RunHandle>> {
        Err(anyhow!(
            "the human backend does not stream; use the prompt-file handoff path"
        ))
    }
}

struct CliHandle {
    run_id: String,
    provider: String,
    pid: u32,
    interrupted: Arc<AtomicBool>,
    /// First structured failure seen in the stream (for example a 401 with an
    /// auth hint). Kept so a non-zero exit can report the *cause*, not just
    /// "provider exited with code 1".
    first_error: Arc<Mutex<Option<String>>>,
    join: Option<thread::JoinHandle<Result<RunOutcome>>>,
    /// Present only for providers started with a live input channel.
    live: Option<Arc<crate::runtime::live::LiveInput>>,
}

impl RunHandle for CliHandle {
    fn run_id(&self) -> &str {
        &self.run_id
    }
    fn pid(&self) -> Option<u32> {
        Some(self.pid)
    }
    fn send(&self, input: &str) -> Result<()> {
        match &self.live {
            Some(live) => live.send_user(input),
            None => live_input_unsupported(&self.provider),
        }
    }
    fn steer(&self, text: &str) -> Result<()> {
        self.send(text)
    }
    fn interrupt(&self) -> Result<()> {
        self.interrupted.store(true, Ordering::SeqCst);
        if let Some(live) = &self.live {
            live.close();
        }
        // Signal the whole process group, not just the CLI leader: agents
        // spawn children (shells, gate steps, MCP tools) that must die too.
        #[cfg(unix)]
        {
            unsafe {
                let _ = libc::kill(-(self.pid as libc::pid_t), libc::SIGTERM);
            }
            let pid = self.pid;
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(5));
                unsafe {
                    if libc::kill(-(pid as libc::pid_t), 0) == 0 {
                        let _ = libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
                    }
                }
            });
        }
        #[cfg(not(unix))]
        {
            let _ = crate::agent::backend::kill_pid(self.pid);
        }
        Ok(())
    }
    fn wait(mut self: Box<Self>) -> Result<RunOutcome> {
        match self.join.take() {
            Some(join) => join
                .join()
                .map_err(|_| anyhow!("provider thread panicked"))?,
            None => Err(anyhow!("provider already waited")),
        }
    }
}

pub(crate) fn live_input_unsupported(provider: &str) -> Result<()> {
    Err(anyhow!(
        "live input not supported by '{}': the agent was started one-shot with no input channel",
        provider
    ))
}

fn spawn_cli(cmd: Command, req: StartRun, sink: EventSink) -> Result<Box<dyn RunHandle>> {
    spawn_cli_with(cmd, req, sink, None, true)
}

/// As [`spawn_cli`], with a live stdin channel: the prompt is written as the
/// first stream-json user message and the run accepts steering until its last
/// pending message is answered (runtime::live).
fn spawn_cli_live(cmd: Command, req: StartRun, sink: EventSink) -> Result<Box<dyn RunHandle>> {
    spawn_cli_with(cmd, req, sink, Some(crate::runtime::live::IDLE_GRACE), false)
}

/// `live_grace: Some(g)` starts the run with a live stdin channel whose input
/// closes after `g` of silence following a result with messages unanswered.
/// `write_prompt_stdin` sends `req.prompt` to a one-shot provider's stdin and
/// closes it, so the prompt never travels in argv.
fn spawn_cli_with(
    mut cmd: Command,
    req: StartRun,
    sink: EventSink,
    live_grace: Option<std::time::Duration>,
    write_prompt_stdin: bool,
) -> Result<Box<dyn RunHandle>> {
    let live_input = live_grace.is_some();
    // Settings-driven environment: only the selected provider's keys, and a
    // small allowlist of harmless user overrides. A Claude run must never see
    // OpenAI/Gemini keys, and a project must not inject LD_PRELOAD.
    let settings = crate::settings::load();
    let provider = req.provider.to_ascii_lowercase();
    let model = req.model.as_deref().unwrap_or("").to_ascii_lowercase();
    let wanted_key = if provider.contains("claude") || model.contains("claude") {
        Some("ANTHROPIC_API_KEY")
    } else if provider.contains("codex") || provider.contains("openai") || model.contains("gpt") || model.contains("codex") {
        Some("OPENAI_API_KEY")
    } else if provider.contains("gemini") || model.contains("gemini") {
        Some("GEMINI_API_KEY")
    } else if provider.contains("openrouter") || model.contains("openrouter") {
        Some("OPENROUTER_API_KEY")
    } else {
        None
    };
    let allowed_user_key = |key: &str| {
        let upper = key.to_ascii_uppercase();
        !matches!(
            upper.as_str(),
            "PATH" | "LD_PRELOAD" | "LD_LIBRARY_PATH" | "DYLD_INSERT_LIBRARIES"
                | "DYLD_LIBRARY_PATH" | "NODE_OPTIONS" | "RUSTFLAGS" | "HOME"
        )
    };
    for (key, value) in settings.env_for_runs() {
        if key.starts_with("ANTHROPIC_API_KEY")
            || key.starts_with("OPENAI_API_KEY")
            || key.starts_with("GEMINI_API_KEY")
            || key.starts_with("OPENROUTER_API_KEY")
        {
            if wanted_key == Some(key.as_str()) {
                cmd.env(key, value);
            }
        } else if allowed_user_key(&key) {
            cmd.env(key, value);
        }
    }
    cmd.current_dir(&req.cwd)
        .stdin(if live_input || write_prompt_stdin { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let raw_log = RawLog::new(req.raw_log_path.as_deref())?;
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd
        .spawn()
        .with_context(|| format!("failed to start {}. Is it installed and authenticated?", req.provider))?;
    let pid = child.id();
    let stdin = child.stdin.take();
    let live = match (live_input, stdin) {
        (true, Some(stdin)) => {
            let live = crate::runtime::live::LiveInput::with_idle_grace(stdin, live_grace.unwrap_or(crate::runtime::live::IDLE_GRACE));
            if let Err(e) = live.send_user(&req.prompt) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.context(format!("{} did not accept the prompt on stdin", req.provider)));
            }
            crate::runtime::live::register(&req.run_id, live.clone());
            let watched = live.clone();
            let _ = thread::Builder::new().name(format!("{}-live-watch", req.run_id)).spawn(move || {
                while watched.is_open() {
                    thread::sleep(watched.watch_interval());
                    if watched.idle_after_result() {
                        watched.close();
                    }
                }
            });
            Some(live)
        }
        (false, Some(stdin)) if write_prompt_stdin => {
            let prompt = req.prompt.clone();
            let provider = req.provider.clone();
            let _ = thread::Builder::new()
                .name(format!("{}-stdin", req.run_id))
                .spawn(move || {
                    let mut stdin = stdin;
                    if let Err(e) = stdin.write_all(prompt.as_bytes()).and_then(|_| stdin.flush()) {
                        eprintln!("warning: failed writing prompt to {} stdin: {}", provider, e);
                    }
                    // Dropping stdin closes the pipe so the CLI sees EOF.
                });
            None
        }
        _ => None,
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    sink(RuntimeEvent::Started {
        provider: req.provider.clone(),
        model: req.model.clone(),
        cwd: req.cwd.clone(),
    });
    let interrupted = Arc::new(AtomicBool::new(false));
    let interrupted_for_thread = interrupted.clone();
    let first_error = Arc::new(Mutex::new(None));
    let run_id = req.run_id.clone();
    let sink_for_wait = sink.clone();

    let first_error_for_stdout = first_error.clone();
    let first_error_for_stderr = first_error.clone();
    let stdout_reader = if let Some(stdout) = stdout {
        let sink = sink.clone();
        let raw_log = raw_log.clone();
        let live = live.clone();
        thread::Builder::new()
            .name(format!("{run_id}-stdout"))
            .spawn(move || read_stream(stdout, sink, raw_log, false, live, first_error_for_stdout))
            .ok()
    } else { None };
    let stderr_reader = if let Some(stderr) = stderr {
        let sink = sink.clone();
        let raw_log = raw_log.clone();
        thread::Builder::new()
            .name(format!("{run_id}-stderr"))
            .spawn(move || read_stream(stderr, sink, raw_log, true, None, first_error_for_stderr))
            .ok()
    } else { None };

    let live_for_wait = live.clone();
    let first_error_for_wait = first_error.clone();
    let join = thread::Builder::new()
        .name(format!("{run_id}-wait"))
        .spawn(move || -> Result<RunOutcome> {
            let status = child.wait().context("failed to wait for provider");
            if let Some(live) = &live_for_wait {
                live.close();
                crate::runtime::live::unregister(&run_id);
            }
            let status = status?;
            // Drain output before publishing completion. Otherwise a fast
            // process can finish before its final reply reaches the thread.
            if let Some(reader) = stdout_reader { let _ = reader.join(); }
            if let Some(reader) = stderr_reader { let _ = reader.join(); }
            let exit_code = status.code().unwrap_or(1);
            let was_interrupted = interrupted_for_thread.load(Ordering::SeqCst);
            if was_interrupted || exit_code == 130 {
                sink_for_wait(RuntimeEvent::Interrupted);
                return Ok(RunOutcome {
                    run_id,
                    exit_code: 130,
                    session_id: None,
                    interrupted: true,
                });
            }
            if exit_code == 0 {
                sink_for_wait(RuntimeEvent::Completed {
                    exit_code,
                    session_id: None,
                });
            } else {
                // The streamed provider error is the real cause. Keep it so
                // the run record and UI can offer a recovery action instead
                // of an opaque "Build failed".
                let cause = first_error_for_wait
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clone()
                    .unwrap_or_else(|| format!("provider exited with code {exit_code}"));
                sink_for_wait(RuntimeEvent::Failed {
                    message: cause,
                    exit_code: Some(exit_code),
                });
            }
            Ok(RunOutcome {
                run_id,
                exit_code,
                session_id: None,
                interrupted: false,
            })
        })
        .map_err(|e| anyhow!("failed to spawn provider waiter: {e}"))?;

    Ok(Box::new(CliHandle {
        provider: req.provider.clone(),
        run_id: req.run_id,
        pid,
        interrupted,
        first_error,
        join: Some(join),
        live,
    }))
}

#[derive(Clone)]
struct RawLog(Option<Arc<Mutex<File>>>);

impl RawLog {
    fn new(path: Option<&str>) -> Result<Self> {
        let Some(path) = path else {
            return Ok(Self(None));
        };
        let path = Path::new(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        #[cfg(unix)]
        use std::os::unix::fs::OpenOptionsExt;
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        options.mode(0o600);
        let handle = options
            .open(path)
            .with_context(|| format!("failed to open raw provider log {}", path.display()))?;
        Ok(Self(Some(Arc::new(Mutex::new(handle)))))
    }

    fn write_line(&self, line: &str) {
        if let Some(file) = &self.0 {
            if let Ok(mut file) = file.lock() {
                // Raw provider output can contain API keys from a CLI error.
                // Keep the line for debugging, but redact secrets before disk.
                let _ = writeln!(file, "{}", crate::util::redact::redact_text(line));
            }
        }
    }
}

/// Extract a provider error from a raw stdout/stderr line before protocol
/// normalization. Some CLIs write auth failures to stderr as JSON; skipping
/// that path used to turn a clear 401 into an opaque "exited with code 1".
fn error_message_from_raw(line: &str) -> Option<String> {
    if let Ok(value) = serde_json::from_str::<Value>(line) {
        if let Some(message) = value
            .pointer("/error/message")
            .and_then(Value::as_str)
            .or_else(|| value.get("message").and_then(Value::as_str))
            .or_else(|| value.get("error").and_then(Value::as_str))
        {
            let lower = message.to_lowercase();
            if ["api key", "unauthorized", "401", "invalid_api_key", "auth", "sign in"].iter().any(|term| lower.contains(term)) {
                return Some(message.to_string());
            }
        }
    }
    let lower = line.to_lowercase();
    if ["no valid api key", "invalid_api_key", "unauthorized", "401 unauthorized"].iter().any(|term| lower.contains(term)) {
        return Some(line.trim().to_string());
    }
    None
}

fn read_stream<R: std::io::Read>(
    reader: R,
    sink: EventSink,
    raw_log: RawLog,
    is_stderr: bool,
    live: Option<Arc<crate::runtime::live::LiveInput>>,
    first_error: Arc<Mutex<Option<String>>>,
) {
    let reader = BufReader::new(reader);
    for line in reader.lines().map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        raw_log.write_line(trimmed);
        // Capture auth/API-key errors from stderr as well as the normalized
        // stdout stream. A CLI that fails before a protocol event still gives
        // us a cause the UI can act on.
        if let Some(cause) = error_message_from_raw(trimmed) {
            let mut slot = first_error
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if slot.is_none() {
                *slot = Some(cause);
            }
        }
        if is_stderr {
            sink(RuntimeEvent::Log {
                level: "stderr".into(),
                message: trimmed.to_string(),
            });
            continue;
        }
        for event in normalize_line(trimmed) {
            if let RuntimeEvent::Failed { message, .. } = &event {
                let mut slot = first_error
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if slot.is_none() {
                    *slot = Some(message.clone());
                }
            }
            sink(event);
        }
        if let Some(live) = &live {
            if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
                live.on_stdout(&value);
            }
        }
    }
}

/// Provider JSON protocols differ. Normalize the common shapes and preserve
/// unknown lines as logs rather than dropping evidence.
pub fn normalize_line(line: &str) -> Vec<RuntimeEvent> {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return vec![RuntimeEvent::Log {
            level: "stdout".into(),
            message: line.to_string(),
        }];
    };
    let mut events = Vec::new();
    normalize_value(&value, &mut events);
    if events.is_empty() {
        events.push(RuntimeEvent::Log {
            level: "stdout".into(),
            message: line.to_string(),
        });
    }
    events
}

fn normalize_value(value: &Value, events: &mut Vec<RuntimeEvent>) {
    let kind = value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_lowercase();

    if let Some(session_id) = session_id_of(value) {
        let subtype = value
            .get("subtype")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_lowercase();
        if kind.contains("init")
            || kind.contains("session")
            || kind.contains("thread.started")
            || kind == "system"
            || kind == "result"
            || kind == "step_start"
            || subtype == "init"
        {
            events.push(RuntimeEvent::Session { id: session_id });
        }
    }

    if let Some(usage) = value.get("usage").and_then(parse_usage) {
        events.push(usage);
    }
    if let Some(usage) = opencode_usage(value) {
        events.push(usage);
    }

    match kind.as_str() {
        "item.started" | "item.completed" => {
            if let Some(item) = value.get("item") {
                let completed = kind == "item.completed";
                match item.get("type").and_then(Value::as_str).unwrap_or_default() {
                    "agent_message" if completed => {
                        if let Some(text) = item.get("text").and_then(Value::as_str) {
                            events.push(RuntimeEvent::Assistant { text: text.into(), partial: false });
                        }
                    }
                    "command_execution" => events.push(RuntimeEvent::ToolCall {
                        name: "shell".into(),
                        input: serde_json::json!({ "command": item.get("command").and_then(Value::as_str).unwrap_or_default() }),
                        output: item.get("aggregated_output").cloned(),
                        status: if completed { "completed" } else { "running" }.into(),
                    }),
                    "file_change" if completed => {
                        if let Some(changes) = item.get("changes").and_then(Value::as_array) {
                            for change in changes {
                                if let Some(path) = change.get("path").and_then(Value::as_str) {
                                    events.push(RuntimeEvent::FileChange { path: path.into(), change: change.get("kind").and_then(Value::as_str).unwrap_or("modified").into(), additions: 0, deletions: 0 });
                                }
                            }
                        }
                    }
                    _ => {} // Unrecognized provider items remain inspectable logs.
                }
            }
        }
        "turn.failed" => events.push(RuntimeEvent::Failed {
            message: value.pointer("/error/message").and_then(Value::as_str).unwrap_or("Codex turn failed").into(), exit_code: None,
        }),
        "assistant" | "message" => {
            if let Some(message) = value.get("message") {
                normalize_message(message, events);
            } else {
                normalize_generic(value, events);
            }
        }
        "result" => {
            if let Some(result) = value.get("result").and_then(Value::as_str) {
                if !result.trim().is_empty() {
                    events.push(RuntimeEvent::Assistant {
                        text: result.to_string(),
                        partial: false,
                    });
                }
            }
            if value.get("is_error").and_then(Value::as_bool).unwrap_or(false) {
                events.push(RuntimeEvent::Failed {
                    message: value
                        .get("result")
                        .and_then(Value::as_str)
                        .unwrap_or("provider reported an error")
                        .to_string(),
                    exit_code: None,
                });
            }
        }
        "text" | "content_block_delta" => {
            if let Some(text) = value
                .get("text")
                .or_else(|| value.get("delta"))
                .or_else(|| value.pointer("/part/text"))
                .and_then(Value::as_str)
            {
                events.push(RuntimeEvent::Assistant {
                    text: text.to_string(),
                    partial: true,
                });
            }
        }
        "tool_use" | "tool_call" => {
            if let Some(event) = parse_tool(value) {
                events.push(event);
            }
        }
        "error" => {
            let message = value
                .get("message")
                .and_then(Value::as_str)
                .or_else(|| value.get("error").and_then(Value::as_str))
                .or_else(|| value.pointer("/error/message").and_then(Value::as_str))
                .unwrap_or("provider error")
                .to_string();
            events.push(RuntimeEvent::Failed {
                message,
                exit_code: None,
            });
        }
        "stream_event" => {
            if let Some(event) = value.get("event") {
                normalize_value(event, events);
            }
        }
        _ => normalize_generic(value, events),
    }
}

fn normalize_message(message: &Value, events: &mut Vec<RuntimeEvent>) {
    if let Some(text) = message.as_str() {
        if !text.trim().is_empty() {
            events.push(RuntimeEvent::Assistant {
                text: text.to_string(),
                partial: false,
            });
        }
        return;
    }
    if let Some(content) = message.get("content") {
        if let Some(text) = content.as_str() {
            if !text.trim().is_empty() {
                events.push(RuntimeEvent::Assistant {
                    text: text.to_string(),
                    partial: false,
                });
            }
        } else if let Some(blocks) = content.as_array() {
            for block in blocks {
                let block_type = block
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                match block_type {
                    "text" => {
                        if let Some(text) = block.get("text").and_then(Value::as_str) {
                            if !text.trim().is_empty() {
                                events.push(RuntimeEvent::Assistant {
                                    text: text.to_string(),
                                    partial: false,
                                });
                            }
                        }
                    }
                    "tool_use" | "tool_call" => {
                        if let Some(event) = parse_tool(block) {
                            events.push(event);
                        }
                    }
                    _ => normalize_generic(block, events),
                }
            }
        }
    } else {
        normalize_generic(message, events);
    }
}

fn normalize_generic(value: &Value, events: &mut Vec<RuntimeEvent>) {
    if let Some(text) = value
        .get("text")
        .or_else(|| value.get("delta"))
        .or_else(|| value.get("content"))
        .and_then(Value::as_str)
    {
        if !text.trim().is_empty() {
            let partial = value.get("delta").is_some()
                || value
                    .get("type")
                    .and_then(Value::as_str)
                    .map(|t| t.contains("delta"))
                    .unwrap_or(false);
            events.push(RuntimeEvent::Assistant {
                text: text.to_string(),
                partial,
            });
        }
    }
    if let Some(tool) = parse_tool(value) {
        events.push(tool);
    }
}

fn parse_tool(value: &Value) -> Option<RuntimeEvent> {
    let part = value.get("part");
    let name = value
        .get("name")
        .or_else(|| value.get("tool"))
        .or_else(|| value.get("tool_name"))
        .or_else(|| part.and_then(|part| part.get("tool")))
        .or_else(|| part.and_then(|part| part.get("name")))
        .and_then(Value::as_str)?;
    let input = value
        .get("input")
        .or_else(|| value.get("arguments"))
        .or_else(|| part.and_then(|part| part.pointer("/state/input")))
        .cloned()
        .unwrap_or(Value::Null);
    let output = value
        .get("output")
        .or_else(|| value.get("result"))
        .or_else(|| part.and_then(|part| part.pointer("/state/output")))
        .cloned();
    let status = value
        .get("status")
        .and_then(Value::as_str)
        .or_else(|| part.and_then(|part| part.pointer("/state/status")).and_then(Value::as_str))
        .unwrap_or("completed");
    Some(RuntimeEvent::ToolCall {
        name: name.to_string(),
        input,
        output,
        status: status.to_string(),
    })
}

/// OpenCode 2 reports usage on `step_finish.part.tokens`.
fn opencode_usage(value: &Value) -> Option<RuntimeEvent> {
    let part = value.get("part")?;
    let tokens = part.get("tokens")?;
    Some(RuntimeEvent::Usage {
        input_tokens: tokens
            .get("input")
            .or_else(|| tokens.get("input_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
        output_tokens: tokens
            .get("output")
            .or_else(|| tokens.get("output_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
        cached_input_tokens: tokens
            .pointer("/cache/read")
            .and_then(Value::as_u64),
        cost_usd: part.get("cost").and_then(Value::as_f64),
    })
}

fn parse_usage(value: &Value) -> Option<RuntimeEvent> {
    let input = value
        .get("input_tokens")
        .or_else(|| value.get("prompt_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let output = value
        .get("output_tokens")
        .or_else(|| value.get("completion_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cached = value
        .get("cache_read_input_tokens")
        .or_else(|| value.get("cached_input_tokens"))
        .and_then(Value::as_u64);
    let cost = value
        .get("total_cost_usd")
        .or_else(|| value.get("cost_usd"))
        .and_then(Value::as_f64);
    if input == 0 && output == 0 && cached.is_none() && cost.is_none() {
        return None;
    }
    Some(RuntimeEvent::Usage {
        input_tokens: input,
        output_tokens: output,
        cached_input_tokens: cached,
        cost_usd: cost,
    })
}

fn session_id_of(value: &Value) -> Option<String> {
    let direct = value
        .get("session_id")
        .or_else(|| value.get("sessionId"))
        .or_else(|| value.get("sessionID"))
        .or_else(|| value.get("thread_id"))
        .and_then(Value::as_str);
    let nested = value
        .pointer("/properties/sessionID")
        .or_else(|| value.pointer("/properties/session_id"))
        .or_else(|| value.pointer("/properties/sessionId"))
        .or_else(|| value.pointer("/session/id"))
        .and_then(Value::as_str);
    direct
        .or(nested)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}


/// A provider Bark can detect and list models for, but cannot yet drive
/// headlessly. Reporting it honestly keeps the Settings/Team views accurate
/// without pretending to support a run we cannot verify.
pub struct ProbeOnlyProvider {
    id: &'static str,
    name: &'static str,
    command: &'static str,
    auth_command: Option<&'static str>,
    auth_hint: Option<&'static str>,
    models: Vec<String>,
}

impl ProbeOnlyProvider {
    pub fn new(
        id: &'static str,
        name: &'static str,
        command: &'static str,
        auth_command: Option<&'static str>,
        auth_hint: Option<&'static str>,
        models: Vec<String>,
    ) -> Self {
        Self {
            id,
            name,
            command,
            auth_command,
            auth_hint,
            models,
        }
    }
}

impl ProviderAdapter for ProbeOnlyProvider {
    fn id(&self) -> &'static str {
        self.id
    }
    fn name(&self) -> &'static str {
        self.name
    }
    fn command(&self) -> &'static str {
        self.command
    }
    fn probe(&self) -> ProviderStatus {
        let mut status = status_for(
            self.id,
            self.name,
            self.command,
            self.capabilities(),
            Some("Detected, not runnable yet — runs are not automated for this CLI.".into()),
        );
        status.runnable = false;
        if status.auth_command.is_none() {
            status.auth_command = self.auth_command.map(str::to_string);
        }
        if status.auth_hint.is_none() {
            status.auth_hint = self.auth_hint.map(str::to_string);
        }
        status.finalize()
    }
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            ..ProviderCapabilities::default()
        }
    }
    fn models(&self) -> Vec<String> {
        let mut models = self.models.clone();
        for m in t3_cached_models(self.id) {
            if !models.contains(&m) {
                models.push(m);
            }
        }
        models
    }
    fn start(&self, _req: StartRun, _sink: EventSink) -> Result<Box<dyn RunHandle>> {
        Err(anyhow!(
            "{} is detected but not yet runnable through Bark. Use its CLI directly or contribute an adapter.",
            self.name
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_live_input_error_is_explicit() {
        let err = super::live_input_unsupported("claude").unwrap_err();
        let msg = err.to_string();
        assert!(msg.starts_with("live input not supported"), "got: {msg}");
        assert!(msg.contains("claude"));
    }

    #[test]
    fn only_claude_advertises_live_input() {
        for adapter in crate::runtime::provider::ProviderRegistry::standard().all() {
            let expected = adapter.id() == "claude-code";
            assert_eq!(adapter.capabilities().live_input, expected, "{} live_input", adapter.id());
        }
    }

    #[test]
    fn claude_starts_with_stream_json_input_and_no_positional_prompt() {
        let req = StartRun {
            run_id: "run_args".into(), thread_id: "t".into(), card_id: "c".into(),
            prompt: "do the thing".into(), cwd: "/tmp".into(), provider: "claude-code".into(),
            model: None, role: None, agent_id: None, permission_mode: "auto".into(),
            provider_session_id: None, raw_log_path: None,
        };
        let cmd = claude_command(&req);
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let joined = args.join(" ");
        assert!(joined.contains("--print --input-format stream-json --output-format stream-json"), "{joined}");
        assert!(!args.iter().any(|a| a == "do the thing"), "prompt goes over stdin: {joined}");
    }

    #[test]
    fn opencode_and_codex_prompts_stay_out_of_argv() {
        let req = StartRun {
            run_id: "run_prompt_stdin".into(), thread_id: "t".into(), card_id: "c".into(),
            prompt: "secret prompt that must not be in argv".into(), cwd: "/tmp".into(),
            provider: "opencode".into(), model: None, role: None, agent_id: None,
            permission_mode: "auto".into(), provider_session_id: None, raw_log_path: None,
        };
        for (name, cmd) in [("opencode", opencode_command(&req)), ("codex", codex_command(&req))] {
            let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
            assert!(!args.iter().any(|a| a.contains("secret prompt")), "{name} argv leaks prompt: {args:?}");
        }
        let codex_args: Vec<String> = codex_command(&req).get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(codex_args.iter().any(|a| a == "-"), "codex reads prompt from stdin via '-'");
    }

    /// A fake `claude`: echoes each stdin JSON line, answers the first message
    /// slowly (a window to steer), and emits a `result` naming the message
    /// uuids it answered; exits on stdin EOF.
    #[cfg(unix)]
    fn fake_live_claude(dir: &std::path::Path) -> std::path::PathBuf {
        let script = dir.join("fake-claude.py");
        std::fs::write(&script, r#"import sys, json, time
first = True
for line in sys.stdin:
    msg = json.loads(line)
    print(json.dumps({"type": "echo", "got": msg}), flush=True)
    if first:
        time.sleep(0.8)
        first = False
    print(json.dumps({"type": "result", "subtype": "success", "user_message_uuids": [msg.get("uuid")]}), flush=True)
print(json.dumps({"type": "echo", "eof": True}), flush=True)
"#).unwrap();
        script
    }

    #[cfg(unix)]
    #[test]
    fn live_input_delivers_steering_and_closes_after_the_last_result() {
        let dir = std::env::temp_dir().join(format!("bark-live-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = fake_live_claude(&dir);
        let raw = dir.join("raw.log");
        let mut command = Command::new("python3");
        command.arg(&script);
        let request = StartRun {
            run_id: format!("run_live_{}", uuid::Uuid::new_v4()), thread_id: "t".into(), card_id: "c".into(),
            prompt: "first task".into(), cwd: dir.to_string_lossy().into_owned(),
            provider: "claude-code".into(), model: None, role: None, agent_id: None,
            permission_mode: "auto".into(), provider_session_id: None,
            raw_log_path: Some(raw.to_string_lossy().into_owned()),
        };
        let run_id = request.run_id.clone();
        let sink: EventSink = Arc::new(|_| {});
        let handle = spawn_cli_live(command, request, sink).unwrap();
        handle.steer("steer: also add tests").unwrap();
        assert!(crate::runtime::live::steer(&run_id, "via registry").is_ok());
        let outcome = handle.wait().unwrap();
        assert_eq!(outcome.exit_code, 0, "process exits once stdin closes");
        let log = std::fs::read_to_string(&raw).unwrap();
        for text in ["first task", "steer: also add tests", "via registry"] {
            assert!(log.contains(text), "{text} delivered as a stream-json user message: {log}");
        }
        assert!(log.contains("\"role\": \"user\""), "{log}");
        assert!(log.contains("\"eof\": true"), "stdin was closed after the last result");
        let after = crate::runtime::live::steer(&run_id, "too late").unwrap_err().to_string();
        assert!(after.contains("not accepting live input"), "{after}");
        std::fs::remove_dir_all(dir).ok();
    }

    /// Review (M4b): a steered message that gets no result (e.g. blocked by a
    /// UserPromptSubmit hook) must not keep stdin open forever.
    #[cfg(unix)]
    #[test]
    fn unanswered_steer_does_not_hang_the_run() {
        let dir = std::env::temp_dir().join(format!("bark-live-hang-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("fake.py");
        std::fs::write(&script, r#"import sys, json, time
first = True
for line in sys.stdin:
    msg = json.loads(line)
    if first:
        time.sleep(0.5)
        print(json.dumps({"type": "result", "subtype": "success", "user_message_uuids": [msg.get("uuid")]}), flush=True)
        first = False
    # later messages: swallowed, never answered
"#).unwrap();
        let mut command = Command::new("python3");
        command.arg(&script);
        let request = StartRun {
            run_id: format!("run_hang_{}", uuid::Uuid::new_v4()), thread_id: "t".into(), card_id: "c".into(),
            prompt: "first".into(), cwd: dir.to_string_lossy().into_owned(), provider: "claude-code".into(),
            model: None, role: None, agent_id: None, permission_mode: "auto".into(),
            provider_session_id: None, raw_log_path: None,
        };
        let handle = spawn_cli_with(command, request, Arc::new(|_| {}), Some(std::time::Duration::from_millis(400)), false).unwrap();
        handle.steer("this one is never answered").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(handle.wait().map(|o| o.exit_code));
        });
        let exit = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("run hung with an unanswered steer");
        assert_eq!(exit.unwrap(), 0);
        std::fs::remove_dir_all(dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn one_shot_cli_runs_still_refuse_live_input() {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "sleep 0.2"]);
        let request = StartRun {
            run_id: "cli-oneshot".into(), thread_id: "t".into(), card_id: "c".into(),
            prompt: "x".into(), cwd: std::env::temp_dir().to_string_lossy().into_owned(),
            provider: "codex".into(), model: None, role: None, agent_id: None,
            permission_mode: "auto".into(), provider_session_id: None, raw_log_path: None,
        };
        let handle = spawn_cli(command, request, Arc::new(|_| {})).unwrap();
        assert!(handle.steer("hi").unwrap_err().to_string().starts_with("live input not supported"));
        handle.wait().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn cli_marks_running_and_drains_reply_before_completion() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let captured = events.clone();
        let sink: EventSink = Arc::new(move |event| captured.lock().unwrap().push(event));
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"Finished\"}}'"]);
        let request = StartRun {
            run_id: "cli-lifecycle".into(), thread_id: "thread".into(), card_id: "card".into(),
            prompt: "test".into(), cwd: std::env::temp_dir().to_string_lossy().into_owned(),
            provider: "codex".into(), model: Some("selected-model".into()), role: None,
            agent_id: None, permission_mode: "auto".into(), provider_session_id: None,
            raw_log_path: None,
        };
        assert_eq!(spawn_cli(command, request, sink).unwrap().wait().unwrap().exit_code, 0);
        let events = events.lock().unwrap();
        assert!(matches!(events.first(), Some(RuntimeEvent::Started { provider, model: Some(model), .. }) if provider == "codex" && model == "selected-model"));
        assert!(matches!(events.get(1), Some(RuntimeEvent::Assistant { text, .. }) if text == "Finished"));
        assert!(matches!(events.last(), Some(RuntimeEvent::Completed { exit_code: 0, .. })));
    }

    #[cfg(unix)]
    #[test]
    fn cli_stop_interrupts_the_process_instead_of_completing() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let captured = events.clone();
        let sink: EventSink = Arc::new(move |event| captured.lock().unwrap().push(event));
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "exec sleep 10"]);
        let request = StartRun {
            run_id: "cli-stop".into(), thread_id: "thread".into(), card_id: "card".into(),
            prompt: "test".into(), cwd: std::env::temp_dir().to_string_lossy().into_owned(),
            provider: "codex".into(), model: None, role: None, agent_id: None,
            permission_mode: "auto".into(), provider_session_id: None, raw_log_path: None,
        };
        let handle = spawn_cli(command, request, sink).unwrap();
        handle.interrupt().unwrap();
        let outcome = handle.wait().unwrap();
        assert!(outcome.interrupted);
        assert_eq!(outcome.exit_code, 130);
        let events = events.lock().unwrap();
        assert!(matches!(events.last(), Some(RuntimeEvent::Interrupted)));
        assert!(!events.iter().any(|event| matches!(event, RuntimeEvent::Completed { .. })));
    }

    #[test]
    fn normalizes_codex_exec_conversation_and_commands() {
        let started = normalize_line(r#"{"type":"thread.started","thread_id":"session-1"}"#);
        assert!(matches!(&started[0], RuntimeEvent::Session { id } if id == "session-1"));
        let reply = normalize_line(r#"{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"Created hello.txt."}}"#);
        assert!(matches!(&reply[0], RuntimeEvent::Assistant { text, partial: false } if text == "Created hello.txt."));
        let command = normalize_line(r#"{"type":"item.completed","item":{"id":"item_2","type":"command_execution","command":"npm test","aggregated_output":"passed","exit_code":0,"status":"completed"}}"#);
        assert!(matches!(&command[0], RuntimeEvent::ToolCall { name, output: Some(output), .. } if name == "shell" && output == "passed"));
    }

    #[test]
    fn opencode_session_ids_are_valid() {
        let id = opencode_session_id("run_abc123");
        assert_eq!(id, "ses_bark_abc123");
        assert!(id.starts_with("ses"));
    }

    #[test]
    fn normalizes_claude_assistant_text() {
        let events = normalize_line(
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"hello"}]}}"#,
        );
        assert!(matches!(
            events.first(),
            Some(RuntimeEvent::Assistant { text, .. }) if text == "hello"
        ));
    }

    #[test]
    fn normalizes_tool_use() {
        let events = normalize_line(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"ls"}}]}}"#,
        );
        assert!(matches!(
            events.first(),
            Some(RuntimeEvent::ToolCall { name, .. }) if name == "Bash"
        ));
    }

    #[test]
    fn normalizes_opencode_text_tool_and_usage() {
        let text = normalize_line(
            r#"{"type":"text","sessionID":"ses_1","part":{"text":"hello from opencode"}}"#,
        );
        assert!(text.iter().any(|event| matches!(
            event,
            RuntimeEvent::Assistant { text, partial: true } if text == "hello from opencode"
        )));
        let session = normalize_line(r#"{"type":"step_start","sessionID":"ses_1","part":{}}"#);
        assert!(session
            .iter()
            .any(|event| matches!(event, RuntimeEvent::Session { id } if id == "ses_1")));

        let tool = normalize_line(
            r#"{"type":"tool_use","sessionID":"ses_1","part":{"tool":"read","state":{"status":"completed","input":{"path":"src"},"output":"ok"}}}"#,
        );
        assert!(tool.iter().any(|event| matches!(
            event,
            RuntimeEvent::ToolCall { name, status, .. } if name == "read" && status == "completed"
        )));

        let usage = normalize_line(
            r#"{"type":"step_finish","part":{"tokens":{"input":10,"output":4,"cache":{"read":2}},"cost":0.01}}"#,
        );
        assert!(usage.iter().any(|event| matches!(
            event,
            RuntimeEvent::Usage { input_tokens: 10, output_tokens: 4, cached_input_tokens: Some(2), .. }
        )));
    }

    #[test]
    fn normalizes_nested_provider_error() {
        let events = normalize_line(
            r#"{"type":"error","error":{"message":"invalid x-api-key"}}"#,
        );
        assert!(matches!(
            events.first(),
            Some(RuntimeEvent::Failed { message, .. }) if message == "invalid x-api-key"
        ));
    }

    #[test]
    fn unknown_line_is_preserved_as_log() {
        let events = normalize_line("not json");
        assert!(matches!(events.first(), Some(RuntimeEvent::Log { .. })));
    }

    #[test]
    fn normalizes_usage() {
        let events = normalize_line(r#"{"type":"result","usage":{"input_tokens":3,"output_tokens":4}}"#);
        assert!(events.iter().any(|e| matches!(e, RuntimeEvent::Usage { input_tokens: 3, output_tokens: 4, .. })));
    }

    #[test]
    fn extracts_provider_session_ids() {
        let events = normalize_line(
            r#"{"type":"system","subtype":"init","session_id":"sess-123","tools":[]}"#,
        );
        assert!(events
            .iter()
            .any(|event| matches!(event, RuntimeEvent::Session { id } if id == "sess-123")));
        let events = normalize_line(
            r#"{"type":"session.created","properties":{"sessionID":"ses_opencode"}}"#,
        );
        assert!(events
            .iter()
            .any(|event| matches!(event, RuntimeEvent::Session { id } if id == "ses_opencode")));
    }

    #[test]
    fn model_lines_are_trimmed_deduped_and_sorted() {
        let models = parse_model_lines("openai/gpt-5\n\n anthropic/claude-opus-4-5 \nopenai/gpt-5\n# comment\n");
        assert_eq!(
            models,
            vec!["anthropic/claude-opus-4-5", "openai/gpt-5"]
        );
    }

    #[test]
    fn model_lines_empty_means_free_form() {
        assert!(parse_model_lines("").is_empty());
        assert!(parse_model_lines("\n# only comments\n").is_empty());
    }

    #[test]
    fn auth_parsers_do_not_invent_credentials() {
        assert_eq!(parse_opencode_auth(&serde_json::json!([])), Some(false));
        assert_eq!(
            parse_opencode_auth(&serde_json::json!([{"provider": "anthropic"}])),
            Some(true)
        );
        assert_eq!(parse_opencode_auth(&serde_json::json!({})), None);

        assert_eq!(parse_claude_auth(&serde_json::json!({"loggedIn": true})), Some(true));
        assert_eq!(
            parse_claude_auth(&serde_json::json!({"loggedIn": false})),
            Some(false)
        );
        assert_eq!(parse_claude_auth(&serde_json::json!({"status": "ok"})), None);
    }

    /// B1.3: probe-only adapters must never be runnable through the canonical
    /// start path (truthful capability reporting; UI/registry must not execute).
    #[test]
    fn probe_only_provider_cannot_start_runs() {
        use std::sync::Arc;
        use crate::runtime::event::{RuntimeEvent, StartRun};
        let provider = ProbeOnlyProvider::new(
            "aider",
            "Aider",
            "aider",
            None,
            None,
            vec!["model-a".into()],
        );
        let status = provider.probe();
        assert!(!provider.capabilities().headless, "probe-only must not claim headless");
        let sink: EventSink = Arc::new(|_e: RuntimeEvent| {});
        let req = StartRun {
            run_id: "r1".into(),
            thread_id: "t1".into(),
            card_id: "c1".into(),
            prompt: "do".into(),
            cwd: ".".into(),
            provider: "aider".into(),
            model: None,
            role: None,
            agent_id: None,
            permission_mode: "auto".into(),
            provider_session_id: None,
            raw_log_path: None,
        };
        let err = provider
            .start(req, sink)
            .err()
            .expect("probe-only start must fail");
        let msg = err.to_string();
        assert!(msg.contains("not yet runnable") || msg.contains("Aider"), "unexpected: {msg}");
        assert!(status.detail.as_deref().unwrap_or("").contains("Probe-only") || !provider.capabilities().headless);
    }

    #[test]
    fn auth_error_on_stderr_is_recognized_as_a_cause() {
        let line = r#"{"type":"error","error":{"type":"provider.auth","message":"No valid API key found. Send Authorization: Bearer thk_live_… with your full key.","status":401}}"#;
        let cause = error_message_from_raw(line).expect("auth error must be captured");
        assert!(cause.contains("No valid API key"));
        assert!(error_message_from_raw("assistant: the auth docs are useful").is_none());
    }

    #[test]
    #[cfg(unix)]
    fn raw_log_is_0600_and_secrets_are_redacted() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("bark-rawlog-{}", uuid::Uuid::new_v4()));
        let log = RawLog::new(Some(path.to_string_lossy().as_ref())).unwrap();
        log.write_line("Authorization: Bearer sk-abcdefghijklmnopqrstuvwxyz1234");
        drop(log);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("sk-abcdefghijklmnopqrstuvwxyz1234"));
        std::fs::remove_file(path).ok();
    }
}
