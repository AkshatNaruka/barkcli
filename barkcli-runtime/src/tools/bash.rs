//! Persistent bash tool (spec §4.3; evidence: Terminal-Bench needs an
//! interactive-style shell; mini-swe-agent bounds output head+tail).
//!
//! One `bash --noprofile --norc` per session, in its own process group and
//! inside the OS sandbox. `cd`/`export` persist between calls. Each command
//! runs with stdin from /dev/null and is delimited by a random sentinel that
//! carries `$?`. Timeout, cancellation, or the call being dropped kills the
//! whole process group; the next call starts a fresh shell.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

use barkcli_kernel::cancel::CancelScope;
use barkcli_kernel::tool::{BoxFut, Tool};

use super::NativeTool;
use crate::model::ToolSpec;
use crate::sandbox::OsSandbox;

pub const KEEP_EACH: usize = 5_000;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_TIMEOUT: Duration = Duration::from_secs(4 * 3600);
/// A partial line longer than this is flushed to the bounded buffer, so a
/// single huge line without a newline cannot grow memory without limit.
const MAX_PENDING: usize = 8 * 1024;
/// Only these variables reach the sandboxed shell; secrets such as API keys
/// and tokens are never inherited.
const MKTEMP_SHIM: &str = r#"() { local a; for a in "$@"; do case "$a" in /*) command mktemp "$@"; return;; esac; done; command mktemp -p "$TMPDIR" "$@"; }"#;

const ENV_ALLOWLIST: &[&str] = &["PATH", "HOME", "USER", "LOGNAME", "LANG", "LC_ALL", "LC_CTYPE", "TMPDIR", "SHELL", "TZ"];

fn clamp_timeout(secs: Option<u64>) -> Duration {
    secs.map(Duration::from_secs).map(|d| d.min(MAX_TIMEOUT)).unwrap_or(DEFAULT_TIMEOUT)
}

struct Shell {
    child: Child,
    stdin: ChildStdin,
    out: BufReader<ChildStdout>,
    pgid: Option<i32>,
}

/// The shell's whole process group (including background jobs like
/// `npm run dev &`) dies with the session.
impl Drop for Shell {
    fn drop(&mut self) {
        kill_group(self.pgid);
    }
}

/// Kills the process group on drop unless disarmed.
struct KillGuard {
    pgid: Option<i32>,
    armed: bool,
}

impl Drop for KillGuard {
    fn drop(&mut self) {
        if self.armed {
            kill_group(self.pgid);
        }
    }
}

#[cfg(unix)]
fn kill_group(pgid: Option<i32>) {
    if let Some(pgid) = pgid {
        // SAFETY: kill(2) on our own child's process group (created with
        // process_group(0)); no memory is touched.
        unsafe {
            libc::kill(-pgid, libc::SIGKILL);
        }
    }
}

#[cfg(not(unix))]
fn kill_group(_pgid: Option<i32>) {}

/// Keeps the first and last `keep` bytes of a stream.
struct Bounded {
    keep: usize,
    head: String,
    tail: String,
    total: usize,
}

impl Bounded {
    fn new(keep: usize) -> Self {
        Self { keep, head: String::new(), tail: String::new(), total: 0 }
    }

    fn push(&mut self, s: &str) {
        self.total += s.len();
        if self.head.len() < self.keep {
            let room = self.keep - self.head.len();
            let mut cut = room.min(s.len());
            while cut > 0 && !s.is_char_boundary(cut) {
                cut -= 1;
            }
            self.head.push_str(&s[..cut]);
            self.tail.push_str(&s[cut..]);
        } else {
            self.tail.push_str(s);
        }
        if self.tail.len() > self.keep * 2 {
            let mut start = self.tail.len() - self.keep;
            while start < self.tail.len() && !self.tail.is_char_boundary(start) {
                start += 1;
            }
            self.tail.drain(..start);
        }
    }

    fn finish(mut self) -> String {
        if self.tail.len() > self.keep {
            let mut start = self.tail.len() - self.keep;
            while start < self.tail.len() && !self.tail.is_char_boundary(start) {
                start += 1;
            }
            self.tail.drain(..start);
        }
        let omitted = self.total - self.head.len() - self.tail.len();
        let mut out = self.head;
        if omitted > 0 {
            out.push_str(&format!("\n[... {omitted} bytes of output omitted ...]\n"));
        }
        out.push_str(&self.tail);
        out.trim_end_matches('\n').to_string()
    }
}

enum Outcome {
    Done(i32),
    ShellExited,
    TimedOut,
    Cancelled,
    Io(String),
}

pub struct BashTool {
    cwd: PathBuf,
    sandbox: Arc<OsSandbox>,
    shell: Mutex<Option<Shell>>,
    counter: AtomicU64,
    tmpdir: Option<PathBuf>,
}

impl BashTool {
    pub fn new(cwd: PathBuf, sandbox: Arc<OsSandbox>) -> Self {
        Self { cwd, sandbox, shell: Mutex::new(None), counter: AtomicU64::new(0), tmpdir: None }
    }

    /// Point the shell's `TMPDIR` at a private directory (one of the sandbox's
    /// writable roots) instead of the inherited host temp dir.
    pub fn with_tmpdir(mut self, dir: PathBuf) -> Self {
        self.tmpdir = Some(dir);
        self
    }

    async fn spawn(&self) -> Result<Shell, String> {
        let argv = self.sandbox.wrap(&["/bin/bash".to_string(), "--noprofile".to_string(), "--norc".to_string()]);
        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..]).current_dir(&self.cwd).env_clear();
        for key in ENV_ALLOWLIST {
            if let Some(v) = std::env::var_os(key) {
                cmd.env(key, v);
            }
        }
        if let Some(dir) = &self.tmpdir {
            cmd.env("TMPDIR", dir);
            // macOS mktemp ignores TMPDIR (it prefers the per-user temp dir,
            // which the sandbox does not make writable). An exported bash
            // function adds `-p "$TMPDIR"` unless an absolute path was given;
            // bash children inherit it.
            if cfg!(target_os = "macos") {
                cmd.env("BASH_FUNC_mktemp%%", MKTEMP_SHIM);
            }
        }
        cmd.env("TERM", "dumb")
            .env("PAGER", "cat")
            .env("GIT_PAGER", "cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(unix)]
        // SAFETY: setsid(2) is async-signal-safe; it detaches the shell from
        // our controlling terminal (no TTY injection) and makes it the leader
        // of a new process group whose id equals its pid.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = cmd.spawn().map_err(|e| format!("failed to start bash: {e}"))?;
        let mut stdin = child.stdin.take().ok_or("bash has no stdin")?;
        let stdout = child.stdout.take().ok_or("bash has no stdout")?;
        // Route the shell's own diagnostics (e.g. syntax errors) to stdout too.
        stdin.write_all(b"exec 2>&1\n").await.map_err(|e| e.to_string())?;
        let pgid = child.id().and_then(|p| i32::try_from(p).ok());
        Ok(Shell { child, stdin, out: BufReader::new(stdout), pgid })
    }

    async fn exec(&self, command: &str, timeout: Duration, restart: bool, scope: &CancelScope) -> Result<String, String> {
        let mut slot = self.shell.lock().await;
        if restart {
            if let Some(old) = slot.take() {
                kill_group(old.pgid);
            }
        }
        if slot.is_none() {
            *slot = Some(self.spawn().await?);
        }
        let Some(shell) = slot.as_mut() else { return Err("bash unavailable".into()) };
        let n = self.counter.fetch_add(1, Ordering::Relaxed);
        let sentinel = format!("__BARKCLI_DONE_{}_{n}__", std::process::id());
        let script = format!("{{\n{command}\n}} < /dev/null 2>&1\nprintf '\\n%s %d\\n' '{sentinel}' $?\n");
        let mut guard = KillGuard { pgid: shell.pgid, armed: true };
        if let Err(e) = shell.stdin.write_all(script.as_bytes()).await {
            drop(guard);
            *slot = None;
            return Err(format!("bash pipe closed ({e}); shell restarted, retry the command"));
        }
        let mut out = Bounded::new(KEEP_EACH);
        let outcome = {
            let read = async {
                // Raw bytes: lines are decoded only when complete, so multi-byte
                // characters split across reads are never corrupted.
                let mut pending: Vec<u8> = Vec::new();
                let mut chunk = vec![0u8; 16 * 1024];
                loop {
                    let n = match shell.out.read(&mut chunk).await {
                        Ok(0) => {
                            out.push(&String::from_utf8_lossy(&pending));
                            return Outcome::ShellExited;
                        }
                        Ok(n) => n,
                        Err(e) => return Outcome::Io(e.to_string()),
                    };
                    pending.extend_from_slice(&chunk[..n]);
                    while let Some(nl) = pending.iter().position(|b| *b == b'\n') {
                        let raw: Vec<u8> = pending.drain(..=nl).collect();
                        let line = String::from_utf8_lossy(&raw);
                        if let Some(rest) = line.strip_prefix(sentinel.as_str()) {
                            return Outcome::Done(rest.trim().parse().unwrap_or(-1));
                        }
                        out.push(&line);
                    }
                    // Sentinel lines are short and newline-terminated, so a long
                    // partial line can never be one: flush it up to the last
                    // complete UTF-8 character.
                    if pending.len() > MAX_PENDING {
                        // Keep only an incomplete trailing UTF-8 sequence (≤3
                        // bytes); invalid bytes are flushed lossily, so the
                        // buffer stays ≤ MAX_PENDING + 3.
                        let keep = match std::str::from_utf8(&pending) {
                            Err(e) if e.error_len().is_none() => pending.len() - e.valid_up_to(),
                            _ => 0,
                        };
                        let cut = pending.len() - keep.min(3);
                        let raw: Vec<u8> = pending.drain(..cut).collect();
                        out.push(&String::from_utf8_lossy(&raw));
                    }
                }
            };
            tokio::select! {
                o = read => o,
                _ = tokio::time::sleep(timeout) => Outcome::TimedOut,
                _ = scope.cancelled() => Outcome::Cancelled,
            }
        };
        let text = out.finish();
        match outcome {
            Outcome::Done(code) => {
                guard.armed = false;
                let body = format!("{text}\n[exit code: {code}]");
                if code == 0 { Ok(body) } else { Err(body) }
            }
            Outcome::ShellExited => {
                let code = match tokio::time::timeout(Duration::from_secs(2), shell.child.wait()).await {
                    Ok(Ok(status)) => status.code().unwrap_or(-1),
                    _ => -1,
                };
                drop(guard);
                *slot = None;
                Err(format!("{text}\n[exit code: {code}] (the shell exited; a fresh shell starts in the workspace root on the next call)"))
            }
            Outcome::TimedOut => {
                drop(guard);
                *slot = None;
                Err(format!("{text}\n[command timed out after {}s and was killed; shell restarted in the workspace root]", timeout.as_secs()))
            }
            Outcome::Cancelled => {
                drop(guard);
                *slot = None;
                Err(format!("{text}\n[command cancelled and killed; shell restarted in the workspace root]"))
            }
            Outcome::Io(e) => {
                drop(guard);
                *slot = None;
                Err(format!("{text}\n[bash I/O error: {e}; shell restarted]"))
            }
        }
    }
}

impl Tool for BashTool {
    fn name(&self) -> &str {
        "bash"
    }

    fn call<'a>(&'a self, args: &'a Value, scope: &'a CancelScope) -> BoxFut<'a, Result<String, String>> {
        Box::pin(async move {
            let command = args["command"].as_str().ok_or("bash needs a string `command`")?;
            let timeout = clamp_timeout(args["timeout_secs"].as_u64());
            let restart = args["restart"].as_bool().unwrap_or(false);
            self.exec(command, timeout, restart, scope).await
        })
    }
}

impl NativeTool for BashTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "bash".into(),
            description: "Run a shell command in a persistent bash session rooted at the workspace. cd and exported variables persist between calls. stdin is /dev/null (no interactive input). Output keeps the first and last 5000 characters. Non-zero exit codes are reported as errors. Default timeout 120s; set timeout_secs for long builds/tests; restart=true starts a fresh shell.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "command": {"type": "string", "description": "Shell command(s) to run"},
                    "timeout_secs": {"type": "integer", "minimum": 1},
                    "restart": {"type": "boolean"}
                },
                "required": ["command"]
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::{OsSandbox, SandboxPolicy};
    use barkcli_kernel::cancel::{CancelCause, CancelScope};
    use serde_json::json;
    use std::sync::Arc;

    fn tool(root: &std::path::Path) -> BashTool {
        let sb = OsSandbox::none(SandboxPolicy { writable_roots: vec![root.to_path_buf()], network: false });
        BashTool::new(root.to_path_buf(), Arc::new(sb))
    }

    #[tokio::test]
    async fn shell_tmpdir_is_the_private_dir_not_the_host_one() {
        let root = tempfile::tempdir().unwrap();
        let private = tempfile::tempdir().unwrap();
        let t = tool(root.path()).with_tmpdir(private.path().to_path_buf());
        let out = run(&t, json!({"command": "printf %s \"$TMPDIR\""})).await.unwrap();
        assert!(out.contains(&private.path().display().to_string()), "{out}");
    }

    async fn run(t: &BashTool, args: serde_json::Value) -> Result<String, String> {
        t.call(&args, &CancelScope::root()).await
    }

    #[tokio::test]
    async fn cwd_and_env_persist_between_calls() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let t = tool(dir.path());
        run(&t, json!({"command": "cd sub && export FOO=bar"})).await.unwrap();
        let out = run(&t, json!({"command": "pwd; echo $FOO"})).await.unwrap();
        assert!(out.contains("/sub"), "{out}");
        assert!(out.contains("bar"), "{out}");
    }

    #[tokio::test]
    async fn exit_code_is_reported_and_nonzero_is_error() {
        let dir = tempfile::tempdir().unwrap();
        let t = tool(dir.path());
        let ok = run(&t, json!({"command": "echo fine"})).await.unwrap();
        assert!(ok.contains("fine") && ok.contains("[exit code: 0]"), "{ok}");
        let err = run(&t, json!({"command": "echo oops >&2; exit 3"})).await.unwrap_err();
        assert!(err.contains("oops") && err.contains("[exit code: 3]"), "stderr captured + code: {err}");
        // The shell survives `exit` inside the command group being a subshell? It must still work:
        let again = run(&t, json!({"command": "echo still-here"})).await.unwrap();
        assert!(again.contains("still-here"), "{again}");
    }

    #[tokio::test]
    async fn timeout_kills_and_shell_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let t = tool(dir.path());
        let start = std::time::Instant::now();
        let err = run(&t, json!({"command": "sleep 30", "timeout_secs": 1})).await.unwrap_err();
        assert!(err.contains("timed out"), "{err}");
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
        let ok = run(&t, json!({"command": "echo back"})).await.unwrap();
        assert!(ok.contains("back"));
    }

    #[tokio::test]
    async fn cancel_kills_running_command() {
        let dir = tempfile::tempdir().unwrap();
        let t = Arc::new(tool(dir.path()));
        let scope = CancelScope::root();
        let c = scope.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            c.cancel(CancelCause::User);
        });
        let t2 = Arc::clone(&t);
        let marker = dir.path().join("late");
        let cmd = format!("sleep 5; touch '{}'", marker.display());
        let err = t2.call(&json!({"command": cmd}), &scope).await.unwrap_err();
        assert!(err.contains("cancelled"), "{err}");
        tokio::time::sleep(std::time::Duration::from_secs(6)).await;
        assert!(!marker.exists(), "the cancelled command must not keep running");
    }

    #[tokio::test]
    async fn dropping_the_call_kills_the_process_group() {
        let dir = tempfile::tempdir().unwrap();
        let t = tool(dir.path());
        let marker = dir.path().join("late2");
        let cmd = format!("sleep 3; touch '{}'", marker.display());
        let args = json!({"command": cmd});
        let scope = CancelScope::root();
        let fut = t.call(&args, &scope);
        let _ = tokio::time::timeout(std::time::Duration::from_millis(300), fut).await;
        tokio::time::sleep(std::time::Duration::from_secs(4)).await;
        assert!(!marker.exists(), "dropped call must kill its process group");
    }

    #[tokio::test]
    async fn huge_output_is_bounded_head_tail() {
        let dir = tempfile::tempdir().unwrap();
        let t = tool(dir.path());
        let out = run(&t, json!({"command": "echo START; seq 1 200000; echo END"})).await.unwrap();
        assert!(out.len() < 12_000, "len {}", out.len());
        assert!(out.contains("START") && out.contains("END") && out.contains("omitted"), "{}", &out[..200]);
    }

    #[tokio::test]
    async fn shell_has_no_controlling_terminal() {
        let dir = tempfile::tempdir().unwrap();
        let t = tool(dir.path());
        let out = run(&t, json!({"command": "(exec 3</dev/tty) 2>/dev/null && echo HAS_TTY || echo NO_TTY"})).await.unwrap();
        assert!(out.contains("NO_TTY"), "{out}");
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn works_under_the_real_os_sandbox() {
        let dir = tempfile::tempdir().unwrap();
        let sb = OsSandbox::detect(SandboxPolicy { writable_roots: vec![dir.path().to_path_buf()], network: false });
        let t = BashTool::new(dir.path().to_path_buf(), Arc::new(sb));
        let out = run(&t, json!({"command": "echo inside > a.txt && cat a.txt && git --version >/dev/null 2>&1; echo ok"})).await.unwrap();
        assert!(out.contains("inside") && out.contains("ok"), "{out}");
        let denied = run(&t, json!({"command": "echo x > /tmp/barkcli-escape-$$.txt"})).await.unwrap_err();
        assert!(denied.contains("Operation not permitted") || denied.contains("[exit code: 1]"), "{denied}");
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn host_temp_dir_is_out_of_reach_but_mktemp_works_under_the_real_sandbox() {
        use std::os::unix::net::UnixListener;
        let work = tempfile::tempdir().unwrap();
        let private = tempfile::tempdir().unwrap();
        let sb = OsSandbox::detect(SandboxPolicy {
            writable_roots: vec![work.path().to_path_buf(), private.path().to_path_buf()],
            ..Default::default()
        });
        let t = BashTool::new(work.path().to_path_buf(), Arc::new(sb)).with_tmpdir(private.path().to_path_buf());
        // Bare mktemp (and in a child bash script) lands in the private dir.
        let out = run(&t, json!({"command": "f=$(mktemp) && g=$(bash -c 'mktemp -d') && echo hi > \"$f\" && cat \"$f\" && echo \"$f $g\""})).await.unwrap();
        let p = format!("{}/tmp.", private.path().display());
        assert!(out.contains("hi") && out.matches(&*p).count() == 2, "both temp paths in the private dir: {out}");
        // A host daemon's socket in the per-user temp dir: not connectable,
        // and cannot be moved or linked into a writable root.
        let host = tempfile::Builder::new().prefix("bk").tempdir_in(std::env::temp_dir()).unwrap();
        let sock = host.path().join("s");
        let _listener = UnixListener::bind(&sock).unwrap();
        let probe = format!(
            "mv '{s}' ./moved 2>&1; ln '{s}' ./linked 2>&1; /usr/bin/python3 -c \"import socket\nfor p in ['{s}','moved','linked']:\n  try:\n    s=socket.socket(socket.AF_UNIX);s.connect(p);print('CONNECTED',p)\n  except Exception: pass\" 2>&1; true",
            s = sock.display()
        );
        let out = run(&t, json!({"command": probe})).await.unwrap_or_else(|e| e);
        assert!(!out.contains("CONNECTED"), "{out}");
        assert!(sock.exists(), "socket must not have been moved: {out}");
    }

    #[tokio::test]
    async fn secrets_are_not_inherited_by_the_shell() {
        std::env::set_var("BARKCLI_TEST_API_KEY", "sk-should-not-leak");
        std::env::set_var("GH_TOKEN", "ghp-should-not-leak");
        let dir = tempfile::tempdir().unwrap();
        let t = tool(dir.path());
        let out = run(&t, json!({"command": "env"})).await.unwrap();
        assert!(!out.contains("should-not-leak"), "{out}");
        assert!(out.contains("PATH="), "PATH must still be passed: {out}");
    }

    #[tokio::test]
    async fn a_giant_line_without_newline_stays_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let t = tool(dir.path());
        let out = run(&t, json!({"command": "head -c 3000000 /dev/zero | tr '\\0' 'a'; echo"})).await.unwrap();
        assert!(out.len() < 12_000, "len {}", out.len());
        assert!(out.contains("omitted"));
    }

    #[tokio::test]
    async fn multibyte_output_is_not_corrupted() {
        let dir = tempfile::tempdir().unwrap();
        let t = tool(dir.path());
        // 40k multibyte characters: crosses many 16 KiB read boundaries.
        let out = run(&t, json!({"command": "python3 -c \"print('é世🙂' * 3000)\" 2>/dev/null || printf 'é世🙂%.0s' $(seq 1 3000)"})).await.unwrap();
        assert!(!out.contains('\u{FFFD}'), "replacement characters in output");
    }

    #[tokio::test]
    async fn invalid_bytes_without_newlines_stay_bounded_and_fast() {
        let dir = tempfile::tempdir().unwrap();
        let t = tool(dir.path());
        let start = std::time::Instant::now();
        let out = run(&t, json!({"command": "head -c 4000000 /dev/urandom | LC_ALL=C tr -d '\\n'; echo"})).await.unwrap();
        assert!(out.len() < 40_000, "len {}", out.len());
        assert!(start.elapsed() < std::time::Duration::from_secs(30), "took {:?}", start.elapsed());
    }

    #[tokio::test]
    async fn background_processes_die_with_the_tool() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("bg.pid");
        {
            let t = tool(dir.path());
            run(&t, json!({"command": format!("sleep 300 & echo $! > '{}'", pidfile.display())})).await.unwrap();
        } // tool (and its shell) dropped here
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let pid: i32 = std::fs::read_to_string(&pidfile).unwrap().trim().parse().unwrap();
        let alive = unsafe { libc::kill(pid, 0) } == 0;
        assert!(!alive, "background process {pid} survived the session");
    }

    #[test]
    fn timeout_is_capped() {
        assert_eq!(clamp_timeout(Some(10_000_000)), MAX_TIMEOUT);
        assert_eq!(clamp_timeout(None), DEFAULT_TIMEOUT);
    }

    #[test]
    fn spec_describes_command_argument() {
        let dir = tempfile::tempdir().unwrap();
        let s = tool(dir.path()).spec();
        assert_eq!(s.name, "bash");
        assert_eq!(s.input_schema["required"][0], "command");
    }
}
