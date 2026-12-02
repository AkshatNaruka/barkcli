//! Deadline-bounded subprocess execution with process-group isolation and
//! bounded output capture.
//!
//! All gate/verify/provider subprocesses that enforce timeouts should go
//! through [`exec_with_deadline`] so that:
//! - Every child runs in its own Unix process group (`process_group(0)`),
//!   preventing orphaned grandchildren when a step times out.
//! - Stdout and stderr are streamed concurrently on bounded buffers so a noisy
//!   subprocess cannot deadlock on full OS pipes or exhaust memory.
//! - On deadline expiry, the entire process group receives `SIGTERM`, waits up
//!   to `kill_grace`, and is then escalated to `SIGKILL` to guarantee zero
//!   surviving descendants.
//! - Dropping the internal guard kills and reaps any un-reaped process group.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Default per-stream capture limit (1 MiB). Excess bytes are still drained so
/// the subprocess never blocks on a full pipe, and `ExecResult::truncated` is
/// set to `true`.
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 1024 * 1024;

/// Default grace period between `SIGTERM` and `SIGKILL` on timeout.
pub const DEFAULT_KILL_GRACE: Duration = Duration::from_secs(5);

/// Options controlling [`exec_with_deadline`].
#[derive(Debug, Clone)]
pub struct ExecOptions {
    pub cwd: PathBuf,
    pub timeout: Duration,
    pub kill_grace: Duration,
    pub max_output_bytes: usize,
    pub env: Vec<(String, String)>,
}

impl ExecOptions {
    pub fn new(cwd: impl Into<PathBuf>, timeout: Duration) -> Self {
        Self {
            cwd: cwd.into(),
            timeout,
            kill_grace: DEFAULT_KILL_GRACE,
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
            env: Vec::new(),
        }
    }
}

/// Terminal outcome of a subprocess invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecOutcome {
    Exited { code: Option<i32>, success: bool },
    TimedOut,
    ToolMissing(String),
    SpawnError(String),
}

/// Captured result of [`exec_with_deadline`].
#[derive(Debug, Clone)]
pub struct ExecResult {
    pub outcome: ExecOutcome,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u64,
    pub truncated: bool,
}

impl ExecResult {
    /// Combined stdout + stderr text.
    pub fn combined_output(&self) -> String {
        if self.stderr.is_empty() {
            self.stdout.clone()
        } else if self.stdout.is_empty() {
            self.stderr.clone()
        } else {
            let mut combined = String::with_capacity(self.stdout.len() + self.stderr.len() + 1);
            combined.push_str(&self.stdout);
            if !combined.ends_with('\n') {
                combined.push('\n');
            }
            combined.push_str(&self.stderr);
            combined
        }
    }

    /// Last `max_lines` lines of combined stdout + stderr.
    pub fn combined_tail(&self, max_lines: usize) -> Vec<String> {
        let combined = self.combined_output();
        let lines: Vec<String> = combined.lines().map(|l| l.to_string()).collect();
        if lines.len() > max_lines {
            lines[lines.len() - max_lines..].to_vec()
        } else {
            lines
        }
    }
}

struct ChildGuard {
    child: Child,
    pgid: u32,
    reaped: bool,
}

impl ChildGuard {
    fn new(child: Child) -> Self {
        let pgid = child.id();
        Self {
            child,
            pgid,
            reaped: false,
        }
    }

    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        let status = self.child.try_wait()?;
        if status.is_some() {
            self.reaped = true;
        }
        Ok(status)
    }

    fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        let status = self.child.wait()?;
        self.reaped = true;
        Ok(status)
    }

    fn signal_group_term(&self) {
        #[cfg(unix)]
        unsafe {
            let _ = libc::kill(-(self.pgid as libc::pid_t), libc::SIGTERM);
        }
        #[cfg(not(unix))]
        {
            let _ = self.pgid;
        }
    }

    fn signal_group_kill(&mut self) {
        #[cfg(unix)]
        unsafe {
            let _ = libc::kill(-(self.pgid as libc::pid_t), libc::SIGKILL);
        }
        if !self.reaped {
            let _ = self.child.kill();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if !self.reaped {
            self.signal_group_kill();
            let _ = self.child.wait();
            self.reaped = true;
        }
    }
}

fn spawn_bounded_reader<R: Read + Send + 'static>(
    mut reader: R,
    limit: usize,
) -> thread::JoinHandle<(Vec<u8>, bool)> {
    thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 8192];
        let mut truncated = false;
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if buf.len() < limit {
                        let remaining = limit - buf.len();
                        let take = remaining.min(n);
                        buf.extend_from_slice(&chunk[..take]);
                        if take < n {
                            truncated = true;
                        }
                    } else {
                        truncated = true;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        (buf, truncated)
    })
}

/// Execute `program` with `args` in `opts.cwd`, enforcing `opts.timeout` and
/// bounded output capture.
pub fn exec_with_deadline(
    program: &str,
    args: &[String],
    opts: &ExecOptions,
) -> ExecResult {
    let start = Instant::now();
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(&opts.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    for (k, v) in &opts.env {
        cmd.env(k, v);
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let msg = format!("{}: {}", program, e);
            let outcome = if e.kind() == std::io::ErrorKind::NotFound {
                ExecOutcome::ToolMissing(msg)
            } else {
                ExecOutcome::SpawnError(msg)
            };
            return ExecResult {
                outcome,
                stdout: String::new(),
                stderr: String::new(),
                duration_ms: start.elapsed().as_millis() as u64,
                truncated: false,
            };
        }
    };

    let stdout_handle = child
        .stdout
        .take()
        .map(|s| spawn_bounded_reader(s, opts.max_output_bytes));
    let stderr_handle = child
        .stderr
        .take()
        .map(|s| spawn_bounded_reader(s, opts.max_output_bytes));

    let mut guard = ChildGuard::new(child);
    let deadline = start + opts.timeout;
    let poll_interval = Duration::from_millis(25);

    let outcome = loop {
        match guard.try_wait() {
            Ok(Some(status)) => {
                break ExecOutcome::Exited {
                    code: status.code(),
                    success: status.success(),
                };
            }
            Ok(None) => {
                let now = Instant::now();
                if now >= deadline {
                    // Escalate: SIGTERM the whole process group, wait up to
                    // kill_grace, then SIGKILL the entire group so no
                    // descendants survive or hold stdout/stderr pipes open.
                    guard.signal_group_term();
                    let grace_deadline = Instant::now() + opts.kill_grace;
                    while Instant::now() < grace_deadline {
                        if let Ok(Some(_)) = guard.try_wait() {
                            break;
                        }
                        thread::sleep(poll_interval);
                    }
                    // Always SIGKILL the entire process group even if the
                    // leader already exited, in case grandchildren survived.
                    guard.signal_group_kill();
                    if !guard.reaped {
                        let _ = guard.wait();
                    }
                    break ExecOutcome::TimedOut;
                }
                let sleep_for = (deadline - now).min(poll_interval);
                thread::sleep(sleep_for);
            }
            Err(e) => {
                guard.signal_group_kill();
                break ExecOutcome::SpawnError(format!("wait error: {}", e));
            }
        }
    };

    let (stdout_bytes, stdout_trunc) = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let (stderr_bytes, stderr_trunc) = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    ExecResult {
        outcome,
        stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
        stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
        duration_ms: start.elapsed().as_millis() as u64,
        truncated: stdout_trunc || stderr_trunc,
    }
}

/// Convenience helper to run a shell command string (`sh -c <cmd>`) with a deadline.
pub fn exec_shell_with_deadline(
    command: &str,
    cwd: &Path,
    timeout: Duration,
) -> ExecResult {
    let args = vec!["-c".to_string(), command.to_string()];
    let opts = ExecOptions::new(cwd, timeout);
    exec_with_deadline("sh", &args, &opts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_command_and_captures_output() {
        let opts = ExecOptions::new(std::env::temp_dir(), Duration::from_secs(5));
        let res = exec_with_deadline("echo", &["hello-exec".into()], &opts);
        assert_eq!(
            res.outcome,
            ExecOutcome::Exited {
                code: Some(0),
                success: true
            }
        );
        assert_eq!(res.stdout.trim(), "hello-exec");
        assert!(!res.truncated);
    }

    #[test]
    fn reports_tool_missing_for_nonexistent_binary() {
        let opts = ExecOptions::new(std::env::temp_dir(), Duration::from_secs(5));
        let res = exec_with_deadline("barkcli_nonexistent_binary_xyz_999", &[], &opts);
        assert!(matches!(res.outcome, ExecOutcome::ToolMissing(_)));
    }

    #[test]
    fn bounds_large_output_without_deadlock() {
        let mut opts = ExecOptions::new(std::env::temp_dir(), Duration::from_secs(10));
        opts.max_output_bytes = 256;
        let res = exec_with_deadline(
            "sh",
            &[
                "-c".into(),
                "i=0; while [ $i -lt 500 ]; do echo 0123456789abcdef; i=$((i+1)); done".into(),
            ],
            &opts,
        );
        assert_eq!(
            res.outcome,
            ExecOutcome::Exited {
                code: Some(0),
                success: true
            }
        );
        assert!(res.truncated);
        assert!(res.stdout.len() <= 256);
    }

    #[cfg(unix)]
    #[test]
    fn timeout_kills_process_group_with_zero_surviving_descendants() {
        let pid_file = std::env::temp_dir()
            .join(format!("bark-exec-grandchild-{}.pid", uuid::Uuid::new_v4()));
        let script = format!(
            "sleep 60 & echo $! > '{}' ; wait",
            pid_file.display()
        );
        let mut opts = ExecOptions::new(std::env::temp_dir(), Duration::from_millis(400));
        opts.kill_grace = Duration::from_millis(300);

        let started = Instant::now();
        let res = exec_with_deadline("sh", &["-c".into(), script], &opts);
        let elapsed = started.elapsed();

        assert_eq!(res.outcome, ExecOutcome::TimedOut);
        assert!(
            elapsed < Duration::from_secs(5),
            "timeout took too long: {:?}",
            elapsed
        );

        if let Ok(contents) = std::fs::read_to_string(&pid_file) {
            if let Ok(child_pid) = contents.trim().parse::<i32>() {
                // Give the OS a moment to finalize process termination.
                thread::sleep(Duration::from_millis(50));
                let alive = unsafe { libc::kill(child_pid, 0) == 0 };
                assert!(
                    !alive,
                    "grandchild process {} survived after group timeout kill",
                    child_pid
                );
            }
        }
        let _ = std::fs::remove_file(&pid_file);
    }
}
