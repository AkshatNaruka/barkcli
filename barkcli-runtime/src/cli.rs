//! `barkcli agent run` / `barkcli agent export` (spec §4.8 headless mode).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;

use barkcli_kernel::budget::{BudgetLimits, Price};
use barkcli_kernel::bus::Bus;
use barkcli_kernel::cancel::{CancelCause, CancelScope};
use barkcli_kernel::event::{TurnEndReason, Usage};
use barkcli_kernel::log::EventLog;
use barkcli_kernel::retry::RetryPolicy;
use barkcli_kernel::writer::LogWriter;

use crate::model::Effort;
use crate::provider::anthropic::{AnthropicProvider, Dialect};
use crate::provider::openai::{Flavor, OpenAiProvider};
use crate::sandbox::{OsSandbox, SandboxPolicy};
use crate::session::{NativeSession, SessionConfig, Toolset};

const USAGE: &str = "usage: barkcli agent run [--cwd DIR] [--model M] [--effort off|low|high|max]
                         [--provider deepseek|anthropic|deepseek-chat|openai|openrouter|ollama]
                         [--base-url URL] [--api-key-env VAR] [--max-usd N] [--max-tokens N] [--db PATH]
                         [--writable DIR]... [--network] [--no-sandbox] [--headless]
                         [--continue SESSION | --handoff SESSION] \"<task>\"
       barkcli agent export --session ID [--db PATH]";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentArgs {
    pub cwd: Option<PathBuf>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub provider: Option<String>,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub api_key_env: Option<String>,
    pub max_usd: Option<f64>,
    pub max_tokens: Option<u32>,
    pub db: Option<PathBuf>,
    pub writable: Vec<PathBuf>,
    pub network: bool,
    pub no_sandbox: bool,
    /// Append a new turn to this existing session.
    pub continue_session: Option<String>,
    /// Start a fresh session seeded from this one (summary + task + plan).
    pub handoff_from: Option<String>,
    pub task: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentSummary {
    pub session: String,
    pub reason: String,
    pub steps: u32,
    pub usage: Usage,
    pub cost_usd: f64,
    /// cached / (cached + uncached) input tokens, from provider usage fields.
    pub cache_hit_rate: f64,
    /// Project-memory entries loaded into this session's frozen snapshot.
    pub memory_ids: Vec<String>,
    /// Entries skipped because their anchors no longer exist.
    pub stale_memory_ids: Vec<String>,
    pub final_text: String,
    /// OS sandbox active for tool execution: `seatbelt`, `bwrap` or `none`.
    pub sandbox: String,
    /// Human-readable sandbox badge (`sandboxed · macOS seatbelt`, ...).
    pub sandbox_badge: String,
}

pub fn parse_args(argv: &[String]) -> Result<AgentArgs, String> {
    let mut a = AgentArgs::default();
    let mut task: Vec<String> = Vec::new();
    let mut i = 0;
    let value = |i: &mut usize, flag: &str| -> Result<String, String> {
        *i += 1;
        argv.get(*i).cloned().ok_or_else(|| format!("{flag} needs a value\n{USAGE}"))
    };
    while i < argv.len() {
        let arg = argv[i].as_str();
        match arg {
            "--cwd" => a.cwd = Some(PathBuf::from(value(&mut i, arg)?)),
            "--model" => a.model = Some(value(&mut i, arg)?),
            "--effort" => {
                let v = value(&mut i, arg)?;
                if Effort::parse(&v).is_none() {
                    return Err(format!("--effort must be off|low|high|max, got '{v}'"));
                }
                a.effort = Some(v);
            }
            "--provider" => a.provider = Some(value(&mut i, arg)?),
            "--base-url" => a.base_url = Some(value(&mut i, arg)?),
            "--api-key-env" => a.api_key_env = Some(value(&mut i, arg)?),
            "--max-usd" => a.max_usd = Some(value(&mut i, arg)?.parse().map_err(|_| "--max-usd must be a number".to_string())?),
            "--max-tokens" => a.max_tokens = Some(value(&mut i, arg)?.parse().map_err(|_| "--max-tokens must be an integer".to_string())?),
            "--db" => a.db = Some(PathBuf::from(value(&mut i, arg)?)),
            "--writable" => a.writable.push(PathBuf::from(value(&mut i, arg)?)),
            "--network" => a.network = true,
            "--no-sandbox" => a.no_sandbox = true,
            "--continue" => a.continue_session = Some(value(&mut i, arg)?),
            "--handoff" => a.handoff_from = Some(value(&mut i, arg)?),
            "--headless" => {}
            "-h" | "--help" => return Err(USAGE.to_string()),
            other if other.starts_with("--") => return Err(format!("unknown flag {other}\n{USAGE}")),
            other => task.push(other.to_string()),
        }
        i += 1;
    }
    a.task = task.join(" ");
    if a.task.trim().is_empty() {
        return Err(format!("a task is required\n{USAGE}"));
    }
    Ok(a)
}

pub fn default_db() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("barkcli").join("events.sqlite")
}

fn reason_str(r: &TurnEndReason) -> String {
    match r {
        TurnEndReason::Completed => "completed".into(),
        TurnEndReason::Aborted { .. } => "aborted".into(),
        TurnEndReason::Blocked => "blocked".into(),
        TurnEndReason::Error { message } => format!("error: {message}"),
        TurnEndReason::MaxTokens => "max_tokens".into(),
        TurnEndReason::Budget => "budget".into(),
        TurnEndReason::Interrupted => "interrupted".into(),
    }
}

fn context_config(cfg: &barkcli_kernel::config::ResolvedConfig) -> crate::context::ContextConfig {
    let mut c = crate::context::ContextConfig::default();
    // Clamp to sane ranges: config may come from an untrusted project.
    let get = |k: &str| cfg.get(k).and_then(|v| v.as_integer()).and_then(|v| usize::try_from(v).ok()).map(|v| v.min(10_000_000));
    if let Some(v) = get("context.mask_trigger_tokens") { c.mask_trigger_tokens = v; }
    if let Some(v) = get("context.keep_recent_steps") { c.keep_recent_steps = v; }
    if let Some(v) = get("context.compact_trigger_tokens") { c.compact_trigger_tokens = v; }
    if let Some(v) = get("context.min_steps_between_epochs") { c.min_steps_between_epochs = v; }
    c
}

/// List prices used for the cost estimate (unverified; see evidence §6).
fn price_for(model: &str) -> Option<Price> {
    match model {
        m if m.contains("v4-flash") || m == "deepseek-flash" => Some(Price { usd_per_m_uncached: 0.15, usd_per_m_cached: 0.003, usd_per_m_output: 0.60 }),
        m if m.contains("v4-pro") => Some(Price { usd_per_m_uncached: 0.66, usd_per_m_cached: 0.022, usd_per_m_output: 1.98 }),
        _ => None,
    }
}

/// Run with Ctrl-C wired to cancellation.
pub async fn run_agent(a: AgentArgs) -> Result<AgentSummary, String> {
    let scope = CancelScope::root();
    let ctrl = scope.clone();
    let watcher = tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            ctrl.cancel(CancelCause::User);
        }
    });
    let out = run_agent_with(a, scope).await;
    watcher.abort();
    out
}

/// A long-lived event-log writer shared by many runs (e.g. ACP sessions), so
/// concurrent runs never contend for the exclusive writer lock.
#[derive(Clone)]
pub struct SharedLog {
    pub db: PathBuf,
    pub writer: LogWriter,
}

impl SharedLog {
    pub async fn open(db: PathBuf) -> Result<(SharedLog, std::thread::JoinHandle<()>), String> {
        let (writer, handle) = open_writer(db.clone()).await?;
        Ok((SharedLog { db, writer }, handle))
    }
}

async fn open_writer(db: PathBuf) -> Result<(LogWriter, std::thread::JoinHandle<()>), String> {
    if let Some(parent) = db.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    // EventLog::open may wait for a finishing writer: keep it off the async worker.
    let path = db.clone();
    let log = tokio::task::spawn_blocking(move || EventLog::open(&path))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("event log {}: {e}", db.display()))?;
    let projections: Vec<Box<dyn barkcli_kernel::projection::Projection>> = vec![Box::new(barkcli_kernel::projection::FtsProjection)];
    LogWriter::spawn(log, projections, Bus::new(256)).map_err(|e| e.to_string())
}

/// Run under a caller-owned cancellation scope, with its own writer.
pub async fn run_agent_with(a: AgentArgs, scope: CancelScope) -> Result<AgentSummary, String> {
    run_agent_shared(a, scope, None).await
}

/// Run under a caller-owned scope; `shared` reuses a long-lived writer.
pub async fn run_agent_shared(a: AgentArgs, scope: CancelScope, shared: Option<SharedLog>) -> Result<AgentSummary, String> {
    let cwd = a.cwd.clone().unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let cwd = cwd.canonicalize().map_err(|e| format!("--cwd {}: {e}", cwd.display()))?;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let cfg = barkcli_kernel::config::load(&cwd, home.as_deref(), std::env::vars(), &[]).map_err(|e| e.to_string())?;
    let cfg_str = |k: &str| cfg.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let provider_name = a.provider.clone().or_else(|| cfg_str("provider.name")).unwrap_or_else(|| "deepseek".into());
    // (kind, default base URL, API key env (None = optional), default model (None = --model required))
    enum Kind {
        Messages(Dialect),
        Chat(Flavor),
    }
    let (kind, default_url, key_env_default, default_model): (Kind, &str, Option<&str>, Option<&str>) = match provider_name.as_str() {
        "deepseek" => (Kind::Messages(Dialect::DeepSeek), "https://api.deepseek.com/anthropic", Some("DEEPSEEK_API_KEY"), Some("deepseek-v4-flash")),
        "anthropic" => (Kind::Messages(Dialect::Anthropic), "https://api.anthropic.com", Some("ANTHROPIC_API_KEY"), Some("claude-sonnet-5-5")),
        "deepseek-chat" => (Kind::Chat(Flavor::Plain), "https://api.deepseek.com", Some("DEEPSEEK_API_KEY"), Some("deepseek-v4-flash")),
        "openai" => (Kind::Chat(Flavor::OpenAi), "https://api.openai.com/v1", Some("OPENAI_API_KEY"), None),
        "openrouter" => (Kind::Chat(Flavor::OpenRouter), "https://openrouter.ai/api/v1", Some("OPENROUTER_API_KEY"), None),
        "ollama" => (Kind::Chat(Flavor::Plain), "http://localhost:11434/v1", None, None),
        other => return Err(format!("unknown provider '{other}' (deepseek|anthropic|deepseek-chat|openai|openrouter|ollama)")),
    };
    let base_url = a.base_url.clone().or_else(|| cfg_str("provider.base_url")).unwrap_or_else(|| default_url.into());
    let key_env = a.api_key_env.clone().or_else(|| cfg_str("provider.api_key_env")).or_else(|| key_env_default.map(str::to_string));
    let api_key: Option<String> = match (a.api_key.clone(), &key_env) {
        (Some(k), _) => Some(k),
        (None, Some(var)) => match std::env::var(var) {
            Ok(k) => Some(k),
            Err(_) if key_env_default.is_none() && a.api_key_env.is_none() => None,
            Err(_) => return Err(format!("no API key: set {var} (or --api-key-env VAR)")),
        },
        (None, None) => None,
    };
    let model = a
        .model
        .clone()
        .or_else(|| cfg_str("model.name"))
        .or_else(|| default_model.map(str::to_string))
        .ok_or_else(|| format!("provider '{provider_name}' needs --model (no default model is assumed)"))?;
    // Messages-API providers default to max effort; chat-completions providers
    // default to off (non-reasoning models reject reasoning parameters).
    let default_effort = if matches!(kind, Kind::Messages(_)) { Effort::Max } else { Effort::Off };
    let effort = a.effort.clone().or_else(|| cfg_str("model.effort")).and_then(|e| Effort::parse(&e)).unwrap_or(default_effort);

    let (db, writer, writer_thread) = match shared {
        Some(s) => (s.db, s.writer, None),
        None => {
            let db = a.db.clone().unwrap_or_else(default_db);
            let (writer, handle) = open_writer(db.clone()).await?;
            (db, writer, Some(handle))
        }
    };

    // The shell gets a fresh owner-only temp dir as TMPDIR and writable root;
    // the host temp dir (macOS: per-user $TMPDIR holding other apps' unix
    // sockets; Linux: /tmp) is never writable from the sandbox.
    let private_tmp = PrivateTmp::create().map_err(|e| format!("cannot create private temp dir: {e}"))?;
    let policy = agent_policy(&cwd, private_tmp.path(), &a.writable, a.network);
    let sandbox = if a.no_sandbox { OsSandbox::none(policy) } else { OsSandbox::detect(policy) };
    let sandbox_label = sandbox.label().to_string();
    let sandbox_badge = sandbox.badge();
    let spill_dir = db.parent().map(|p| p.join("spill")).unwrap_or_else(|| std::env::temp_dir().join("barkcli-spill"));
    let tools = Toolset::standard_with_tmp(cwd.clone(), Arc::new(sandbox), spill_dir, a.no_sandbox, Some(private_tmp.path().to_path_buf()));
    if a.max_usd.is_some() && price_for(&model).is_none() {
        return Err(format!("--max-usd needs a known price for model '{model}', and none is known; omit --max-usd (an 8h wall-clock limit still applies) or use a priced model"));
    }
    if a.continue_session.is_some() && a.handoff_from.is_some() {
        return Err("--continue and --handoff are mutually exclusive".into());
    }
    let session_id = a.continue_session.clone().unwrap_or_else(|| {
        format!("agent-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0))
    });
    // Taint carries over both --handoff and --continue (fails closed).
    let inherited_taint = a.handoff_from.as_deref().or(a.continue_session.as_deref()).is_some_and(|old| crate::memory::session_is_tainted(&db, old));
    let tools = tools.with_memory(db.clone(), writer.clone(), session_id.clone(), a.network || a.no_sandbox || inherited_taint);
    let config = SessionConfig {
        session_id: session_id.clone(),
        model: model.clone(),
        effort,
        max_tokens: a.max_tokens.unwrap_or(32_000),
        budget: BudgetLimits { usd: a.max_usd, total_tokens: None, wall: Some(Duration::from_secs(8 * 3600)) },
        verify_rounds: 1,
        retry: RetryPolicy::default(),
        system_prompt: crate::prompt::system_prompt(&cwd.display().to_string(), std::env::consts::OS),
        context: context_config(&cfg),
    };
    let provider: Arc<dyn crate::provider::Provider> = match kind {
        Kind::Messages(dialect) => Arc::new(AnthropicProvider::new(base_url, api_key.unwrap_or_default(), dialect)),
        Kind::Chat(flavor) => Arc::new(OpenAiProvider::new(base_url, api_key, flavor)),
    };
    let mut session = NativeSession::new(config, provider, writer, db, tools);
    if let Some(p) = price_for(&model) {
        session = session.with_price(p);
    }
    if a.continue_session.is_some() {
        session.recover().await.map_err(|e| e.to_string())?;
    }
    let prompt = match &a.handoff_from {
        Some(old) => session.handoff_prompt(old, &a.task, &scope).await.map_err(|e| e.to_string())?,
        None => a.task.clone(),
    };
    let (memory_ids, stale_memory_ids) = session.memory_disclosure();
    let out = session.run_turn(&prompt, &scope).await.map_err(|e| e.to_string());
    // Release the event-log writer lock before returning so the same log can be
    // reopened immediately (e.g. `--continue`).
    drop(session);
    if let Some(handle) = writer_thread {
        let _ = tokio::task::spawn_blocking(move || handle.join()).await;
    }
    let out = out?;
    let input = out.usage.input_cached + out.usage.input_uncached;
    let cache_hit_rate = if input == 0 { 0.0 } else { out.usage.input_cached as f64 / input as f64 };
    Ok(AgentSummary {
        session: session_id,
        reason: reason_str(&out.reason),
        steps: out.steps,
        usage: out.usage,
        cost_usd: out.cost_usd,
        cache_hit_rate,
        memory_ids,
        stale_memory_ids,
        final_text: out.final_text,
        sandbox: sandbox_label,
        sandbox_badge,
    })
}

/// Print a session's model-visible conversation as JSON.
pub fn export(argv: &[String]) -> Result<String, String> {
    let mut session = None;
    let mut db = None;
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--session" => {
                i += 1;
                session = argv.get(i).cloned();
            }
            "--db" => {
                i += 1;
                db = argv.get(i).map(PathBuf::from);
            }
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
        i += 1;
    }
    let session = session.ok_or_else(|| format!("--session is required\n{USAGE}"))?;
    let db = db.unwrap_or_else(default_db);
    let log = EventLog::open_read_only(&db).map_err(|e| format!("{}: {e}", db.display()))?;
    let events = log.read(&session, 0, usize::MAX).map_err(|e| e.to_string())?;
    if events.is_empty() {
        return Err(format!("no events for session '{session}' in {}", db.display()));
    }
    let messages = crate::history::rebuild(&events).map_err(|e| e.to_string())?;
    let out = serde_json::json!({ "session": session, "events": events.len(), "messages": messages });
    serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
}

/// Entry point for `barkcli agent run|export ...`; returns the process exit code.
pub fn main(sub: &str, argv: &[String]) -> i32 {
    let rt = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    match sub {
        "run" => match parse_args(argv) {
            Err(e) => {
                eprintln!("{e}");
                2
            }
            Ok(args) => match rt.block_on(run_agent(args)) {
                Ok(s) => {
                    eprintln!("[barkcli] {}", s.sandbox_badge);
                    println!("{}", s.final_text);
                    println!("{}", serde_json::to_string(&s).unwrap_or_default());
                    if s.reason == "completed" { 0 } else { 1 }
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    1
                }
            },
        },
        "export" => match export(argv) {
            Ok(json) => {
                println!("{json}");
                0
            }
            Err(e) => {
                eprintln!("error: {e}");
                1
            }
        },
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

/// Writable roots for the agent sandbox: the workspace, the private temp dir,
/// then any `--writable` extras. Never the host temp dir.
fn sandbox_roots(cwd: &Path, private_tmp: &Path, extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots = vec![cwd.to_path_buf(), private_tmp.to_path_buf()];
    roots.extend(extra.iter().cloned());
    roots
}

/// The agent's sandbox policy. The host temp dir is not writable at all: it
/// holds other programs' unix sockets, and write access would let one be
/// renamed into a socket-enabled root.
fn agent_policy(cwd: &Path, private_tmp: &Path, extra: &[PathBuf], network: bool) -> SandboxPolicy {
    SandboxPolicy { writable_roots: sandbox_roots(cwd, private_tmp, extra), network }
}

/// An owner-only (0700) temp directory removed when dropped.
struct PrivateTmp(PathBuf);

impl PrivateTmp {
    fn create() -> std::io::Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let path = std::env::temp_dir().join(format!("barkcli-agent-{}-{nanos}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            b.mode(0o700);
        }
        b.create(&path)?; // fails if it already exists: never reuse a dir someone else made
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for PrivateTmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_roots_use_private_tmp_not_host_temp_dir() {
        let cwd = PathBuf::from("/work/proj");
        let private = PathBuf::from("/tmp/barkcli-agent-x");
        let roots = sandbox_roots(&cwd, &private, &[PathBuf::from("/extra")]);
        assert_eq!(roots, vec![cwd, private, PathBuf::from("/extra")]);
        assert!(!roots.contains(&std::env::temp_dir()), "host temp dir must not be writable: {roots:?}");
    }

    #[test]
    fn agent_policy_never_makes_the_host_temp_dir_writable() {
        let policy = agent_policy(&PathBuf::from("/work"), &PathBuf::from("/p"), &[], false);
        assert_eq!(policy.writable_roots, vec![PathBuf::from("/work"), PathBuf::from("/p")]);
        assert!(!policy.writable_roots.contains(&std::env::temp_dir()));
    }

    #[test]
    fn private_tmp_dir_is_owner_only_and_removed_on_drop() {
        let path = {
            let dir = PrivateTmp::create().unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o700);
            }
            dir.path().to_path_buf()
        };
        assert!(!path.exists());
    }
}
