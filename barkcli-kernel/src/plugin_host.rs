//! Out-of-process plugins over newline-delimited JSON-RPC 2.0 on stdio
//! (spec §3.5; evidence §3: Nushell/LSP/MCP precedent, ACP-style versioning).
//! stdout is reserved for protocol; stderr is inherited for logs.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::error::{KernelError, Result};

pub const PLUGIN_PROTOCOL_MAJOR: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PluginInfo {
    pub name: String,
    pub protocol_major: u32,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

#[derive(Deserialize)]
struct HelloResponse {
    result: Option<PluginInfo>,
    error: Option<serde_json::Value>,
}

pub struct PluginProcess {
    child: Child,
    /// Process-group id captured at spawn; stays valid after the leader is reaped.
    pgid: Option<u32>,
    stdin: Option<ChildStdin>,
    _stdout: BufReader<ChildStdout>,
    info: PluginInfo,
}

fn plugin_err(msg: impl Into<String>) -> KernelError {
    KernelError::Plugin(msg.into())
}

#[cfg(unix)]
fn kill_group(pid: Option<u32>) {
    if let Some(pid) = pid.and_then(|p| i32::try_from(p).ok()) {
        // SAFETY: kill(2) with a negative pid signals the process group created
        // by `process_group(0)` for this child; it touches no memory we own.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
}

#[cfg(not(unix))]
fn kill_group(_pid: Option<u32>) {}

impl PluginProcess {
    pub async fn spawn(
        program: &Path,
        args: &[String],
        host_capabilities: &[&str],
        handshake_timeout: Duration,
    ) -> Result<Self> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = cmd.spawn()?;
        let mut stdin = child.stdin.take().ok_or_else(|| plugin_err("no stdin"))?;
        let mut stdout = BufReader::new(child.stdout.take().ok_or_else(|| plugin_err("no stdout"))?);

        let hello = serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "hello",
            "params": { "protocol_major": PLUGIN_PROTOCOL_MAJOR, "capabilities": host_capabilities }
        });
        let pid = child.id();
        let handshake = async {
            stdin.write_all(format!("{hello}\n").as_bytes()).await?;
            stdin.flush().await?;
            let mut line = String::new();
            if stdout.read_line(&mut line).await? == 0 {
                return Err(plugin_err("plugin exited before answering hello"));
            }
            let resp: HelloResponse = serde_json::from_str(line.trim())
                .map_err(|_| plugin_err(format!("non-JSON line on stdout during handshake: {:?}", line.trim())))?;
            if let Some(error) = resp.error {
                return Err(plugin_err(format!("plugin rejected hello: {error}")));
            }
            let info = resp.result.ok_or_else(|| plugin_err("hello response has no result"))?;
            if info.protocol_major != PLUGIN_PROTOCOL_MAJOR {
                return Err(plugin_err(format!(
                    "incompatible protocol major: plugin {} speaks {}, host speaks {}",
                    info.name, info.protocol_major, PLUGIN_PROTOCOL_MAJOR
                )));
            }
            Ok(info)
        };
        let info = match tokio::time::timeout(handshake_timeout, handshake).await {
            Ok(Ok(info)) => info,
            Ok(Err(e)) => {
                kill_group(pid);
                return Err(e);
            }
            Err(_) => {
                kill_group(pid);
                return Err(plugin_err(format!("handshake timed out after {handshake_timeout:?}")));
            }
        };
        Ok(Self { child, pgid: pid, stdin: Some(stdin), _stdout: stdout, info })
    }

    pub fn info(&self) -> &PluginInfo {
        &self.info
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// Polite shutdown: `goodbye`, close stdin, wait `grace`, then kill the group.
    pub async fn shutdown(mut self, grace: Duration) {
        if let Some(mut stdin) = self.stdin.take() {
            let bye = serde_json::json!({"jsonrpc": "2.0", "method": "goodbye"});
            let _ = stdin.write_all(format!("{bye}\n").as_bytes()).await;
            let _ = stdin.flush().await;
        }
        let exited = tokio::time::timeout(grace, self.child.wait()).await.is_ok();
        // Always signal the group: the leader exiting does not end its children.
        kill_group(self.pgid.take());
        if !exited {
            let _ = self.child.wait().await;
        }
    }
}

impl Drop for PluginProcess {
    fn drop(&mut self) {
        kill_group(self.pgid.take());
    }
}
