//! `barkcli chat "<message>" [--provider P] [--model M] [--thread ID]` —
//! a read-only chat turn from the terminal.
//!
//! Same path as the web app's chat: the provider CLI runs in plan/read-only
//! mode in the project root (never a worktree), the reply streams to stdout,
//! and the provider session is saved so the next turn on the same thread
//! resumes it.

use std::io::Write;
use std::path::Path;
use std::sync::mpsc;
use std::sync::Arc;

use anyhow::{anyhow, Result};

use crate::runtime::chat::{self, ChatRequest, ChatSession};
use crate::runtime::event::RuntimeEvent;
use crate::runtime::provider::{EventSink, ProviderRegistry};

/// Result of one chat turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatTurnOutcome {
    pub reply: String,
    pub exit_code: i32,
}

pub fn run_chat(args: &[String]) -> Result<()> {
    let mut provider = None;
    let mut model = None;
    let mut thread = "terminal".to_string();
    let mut text = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--provider" | "-p" => {
                i += 1;
                provider = args.get(i).cloned();
            }
            "--model" | "-m" => {
                i += 1;
                model = args.get(i).cloned();
            }
            "--thread" | "-t" => {
                i += 1;
                thread = args.get(i).cloned().unwrap_or(thread);
            }
            other => text.push(other.to_string()),
        }
        i += 1;
    }
    let text = text.join(" ");
    if text.trim().is_empty() {
        anyhow::bail!("usage: barkcli chat \"<message>\" [--provider claude-code|codex|opencode] [--model M] [--thread ID]");
    }
    let registry = ProviderRegistry::standard();
    let provider = match provider {
        Some(p) => p,
        None => default_provider(&registry)?,
    };
    let root = crate::repo::project_root()?;
    let board_dir = crate::storage::board_dir::find_board_dir()?;
    let mut out = std::io::stdout();
    let outcome = chat_turn(&registry, &root, &board_dir, &provider, model, &thread, &text, &mut out)?;
    if outcome.exit_code != 0 {
        anyhow::bail!("{provider} exited with code {}", outcome.exit_code);
    }
    Ok(())
}

/// Accepts provider ids and the common alias `claude`.
fn canonical(provider: &str) -> &str {
    match provider {
        "claude" => "claude-code",
        other => other,
    }
}

fn runnable_ids(registry: &ProviderRegistry) -> Vec<String> {
    registry
        .statuses()
        .into_iter()
        .filter(|s| s.runnable && s.id != "human")
        .map(|s| s.id)
        .collect()
}

fn default_provider(registry: &ProviderRegistry) -> Result<String> {
    registry
        .statuses()
        .into_iter()
        .find(|s| s.runnable && s.available && s.id != "human")
        .map(|s| s.id)
        .ok_or_else(|| anyhow!("no agent CLI found; install Claude Code, Codex or OpenCode, or pass --provider"))
}

/// Run one read-only chat turn and stream it to `out`.
#[allow(clippy::too_many_arguments)]
pub fn chat_turn(
    registry: &ProviderRegistry,
    root: &Path,
    board_dir: &Path,
    provider: &str,
    model: Option<String>,
    thread: &str,
    text: &str,
    out: &mut dyn Write,
) -> Result<ChatTurnOutcome> {
    let provider = canonical(provider);
    let runnable = runnable_ids(registry);
    let adapter = registry
        .get(provider)
        .filter(|_| runnable.iter().any(|id| id == provider))
        .ok_or_else(|| anyhow!("'{provider}' cannot run chat turns; runnable providers: {}", runnable.join(", ")))?;
    let request = ChatRequest {
        card_id: thread.to_string(),
        text: text.to_string(),
        provider: provider.to_string(),
        model,
        files: Vec::new(),
        board_name: None,
        planning: false,
    };
    let previous = chat::read_session_at(board_dir, thread).ok().flatten();
    let mut prepared = chat::prepare_chat_in_root(root, &request)?;
    if let Some(prev) = previous.filter(|s| s.matches(provider)) {
        prepared.start.provider_session_id = Some(prev.session_id.clone());
    }

    let (tx, rx) = mpsc::channel::<RuntimeEvent>();
    let tx = std::sync::Mutex::new(tx);
    let sink: EventSink = Arc::new(move |event| {
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(event);
        }
    });
    let handle = adapter.start(prepared.start.clone(), sink)?;
    let waiter = std::thread::spawn(move || handle.wait());

    let mut reply = String::new();
    let mut streamed = false;
    for event in rx {
        match event {
            RuntimeEvent::Assistant { text, partial } => {
                if partial {
                    streamed = true;
                    reply.push_str(&text);
                    let _ = write!(out, "{text}");
                } else if !streamed {
                    reply.push_str(&text);
                    let _ = writeln!(out, "{text}");
                }
            }
            RuntimeEvent::ToolCall { name, .. } => {
                let _ = writeln!(out, "\n· {name}");
            }
            RuntimeEvent::Session { id } => {
                let session = ChatSession { provider: provider.to_string(), model: prepared.session.model.clone(), session_id: id };
                let _ = chat::write_session_at(board_dir, thread, &session);
            }
            RuntimeEvent::Failed { message, .. } => {
                let _ = writeln!(out, "\nerror: {message}");
            }
            _ => {}
        }
    }
    if streamed {
        let _ = writeln!(out);
    }
    let outcome = waiter.join().map_err(|_| anyhow!("provider thread panicked"))??;
    Ok(ChatTurnOutcome { reply, exit_code: outcome.exit_code })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::provider::FakeProvider;

    fn tmp() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("bark-chat-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(d.join(".board")).unwrap();
        d
    }

    #[test]
    fn chat_cli_runs_a_read_only_turn() {
        let root = tmp();
        let registry = ProviderRegistry::new(vec![Arc::new(FakeProvider::new())]);
        let mut out = Vec::new();
        let outcome = chat_turn(&registry, &root, &root.join(".board"), "fake", None, "terminal", "What does main do?", &mut out).unwrap();
        let printed = String::from_utf8(out).unwrap();
        assert_eq!(outcome.exit_code, 0);
        assert!(printed.contains("Fake provider received the task"), "{printed}");
        assert_eq!(outcome.reply.trim(), printed.trim());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn chat_cli_rejects_unknown_provider() {
        let root = tmp();
        let registry = ProviderRegistry::new(vec![Arc::new(FakeProvider::new())]);
        let mut out = Vec::new();
        let err = chat_turn(&registry, &root, &root.join(".board"), "cursor", None, "terminal", "hi", &mut out).unwrap_err().to_string();
        assert!(err.contains("'cursor' cannot run chat turns"), "{err}");
        assert!(err.contains("fake"), "lists runnable providers: {err}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn chat_turns_use_read_only_plan_mode() {
        assert_eq!(chat::CHAT_PERMISSION_MODE, "plan");
    }
}
