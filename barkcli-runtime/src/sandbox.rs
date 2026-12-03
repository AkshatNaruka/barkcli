//! OS sandbox for tool execution (spec §3.4, §4; evidence §3 sandboxing).
//!
//! macOS: `/usr/bin/sandbox-exec` by absolute path (never PATH) with a
//! deny-default profile: exec/fork, reads, a minimal mach-lookup allowlist
//! (no launchd/launchservices/Apple Events), writes and unix sockets only
//! inside the writable roots, network only when allowed. Linux: bubblewrap
//! (trusted path only) with a read-only root, bound writable roots,
//! `--unshare-all --new-session`, network shared only when allowed. Anything else reports
//! `Enforcement::None`, which the kernel pipeline refuses by default.

use std::path::{Path, PathBuf};

pub use barkcli_kernel::pipeline::{Enforcement, Sandbox};

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SandboxPolicy {
    /// Writable for files, and unix sockets inside them are reachable.
    pub writable_roots: Vec<PathBuf>,
    /// Writable for files only: unix sockets inside stay unreachable. For
    /// shared dirs like the macOS per-user temp dir, which holds other apps'
    /// sockets but which `mktemp` uses regardless of `TMPDIR`.
    pub file_only_roots: Vec<PathBuf>,
    pub network: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    Seatbelt,
    Bwrap(PathBuf),
    None,
}

#[derive(Debug, Clone)]
pub struct OsSandbox {
    policy: SandboxPolicy,
    kind: Kind,
}

fn canonical(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

fn sbpl_quote(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{s}\"")
}

/// Mach services a typical CLI toolchain needs. Notably absent: launchd /
/// launchservicesd / coreservices / appleevents (escape vectors).
const MACH_ALLOW: &[&str] = &[
    "com.apple.system.opendirectoryd.libinfo",
    "com.apple.system.opendirectoryd.membership",
    "com.apple.system.notification_center",
    "com.apple.system.logger",
    "com.apple.logd",
    "com.apple.diagnosticd",
    "com.apple.cfprefsd.daemon",
    "com.apple.cfprefsd.agent",
    "com.apple.lsd.mapdb",
    "com.apple.analyticsd",
];

/// Services that may fetch over the network on our behalf (DNS, certificate
/// trust/OCSP): only reachable when network is allowed. The keychain
/// (`com.apple.SecurityServer`) is never reachable.
const MACH_ALLOW_NETWORK: &[&str] = &[
    "com.apple.dnssd.service",
    "com.apple.mDNSResponder",
    "com.apple.networkd",
    "com.apple.nsurlsessiond",
    "com.apple.trustd.agent",
    "com.apple.trustd",
    "com.apple.ocspd",
];

pub fn seatbelt_profile(policy: &SandboxPolicy) -> String {
    let mut p = String::from(
        "(version 1)\n(deny default)\n\
(allow process-exec)\n(allow process-fork)\n\
(allow signal (target same-sandbox))\n(allow process-info* (target same-sandbox))\n\
(allow file-read*)\n(allow sysctl-read)\n(allow user-preference-read)\n\
(allow ipc-posix-sem)\n(allow ipc-posix-shm-read-data)\n(allow ipc-posix-shm-write-data)\n(allow ipc-posix-shm-read-metadata)\n\
(allow file-write* (literal \"/dev/null\") (literal \"/dev/zero\") (literal \"/dev/dtracehelper\") (regex #\"^/dev/fd/\"))\n",
    );
    let mach: Vec<String> = MACH_ALLOW.iter().map(|m| format!("\"{m}\"")).collect();
    p.push_str(&format!("(allow mach-lookup (global-name {}))\n", mach.join(" ")));
    for root in &policy.writable_roots {
        let q = sbpl_quote(root);
        p.push_str(&format!("(allow file-write* (subpath {q}))\n"));
        // Unix sockets are only reachable inside the writable roots.
        p.push_str(&format!("(allow network-outbound (remote unix-socket (subpath {q})))\n"));
        p.push_str(&format!("(allow network-bind (local unix-socket (subpath {q})))\n"));
    }
    for root in &policy.file_only_roots {
        p.push_str(&format!("(allow file-write* (subpath {}))\n", sbpl_quote(root)));
    }
    if policy.network {
        p.push_str("(allow network-outbound (remote ip))\n(allow network-inbound (local ip))\n(allow network-bind (local ip))\n(allow system-socket)\n");
        p.push_str("(allow network-outbound (remote unix-socket (path-literal \"/private/var/run/mDNSResponder\")))\n");
        let mach: Vec<String> = MACH_ALLOW_NETWORK.iter().map(|m| format!("\"{m}\"")).collect();
        p.push_str(&format!("(allow mach-lookup (global-name {}))\n", mach.join(" ")));
    } else {
        p.push_str("(allow system-socket (socket-domain AF_UNIX))\n");
    }
    p
}

/// bubblewrap from trusted, root-owned locations only (never PATH).
fn trusted_bwrap() -> Option<PathBuf> {
    ["/usr/bin/bwrap", "/bin/bwrap"].iter().map(PathBuf::from).find(|p| p.is_file())
}

pub fn bwrap_args(policy: &SandboxPolicy, argv: &[String]) -> Vec<String> {
    bwrap_args_with("bwrap", policy, argv)
}

fn bwrap_args_with(bwrap: &str, policy: &SandboxPolicy, argv: &[String]) -> Vec<String> {
    // tmpfs over socket directories hides host daemons (docker, dbus, ssh-agent);
    // a read-only bind does not stop connect() on a unix socket.
    let mut a: Vec<String> = [bwrap, "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp", "--tmpfs", "/run", "--tmpfs", "/var/run"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    // Linux: socket dirs are already hidden by the tmpfs mounts above, so a
    // file-only root is a plain writable bind.
    for root in policy.writable_roots.iter().chain(&policy.file_only_roots) {
        let r = root.to_string_lossy().to_string();
        a.extend(["--bind".to_string(), r.clone(), r]);
    }
    // --new-session blocks TIOCSTI terminal injection; unshare everything else.
    a.extend(["--unshare-all".to_string(), "--new-session".to_string(), "--die-with-parent".to_string()]);
    if policy.network {
        a.push("--share-net".to_string());
    }
    a.push("--".to_string());
    a.extend(argv.iter().cloned());
    a
}

impl OsSandbox {
    /// Pick the strongest mechanism available on this machine.
    pub fn detect(policy: SandboxPolicy) -> Self {
        let policy = SandboxPolicy {
            writable_roots: policy.writable_roots.iter().map(|p| canonical(p)).collect(),
            file_only_roots: policy.file_only_roots.iter().map(|p| canonical(p)).collect(),
            network: policy.network,
        };
        let kind = if cfg!(target_os = "macos") && Path::new(SANDBOX_EXEC).is_file() {
            Kind::Seatbelt
        } else if let Some(bwrap) = trusted_bwrap().filter(|_| cfg!(target_os = "linux")) {
            Kind::Bwrap(bwrap)
        } else {
            Kind::None
        };
        Self { policy, kind }
    }

    /// A sandbox that enforces nothing (reports `Enforcement::None`).
    pub fn none(policy: SandboxPolicy) -> Self {
        Self { policy, kind: Kind::None }
    }

    pub fn policy(&self) -> &SandboxPolicy {
        &self.policy
    }

    /// Wrap a command line so it runs inside the sandbox.
    pub fn wrap(&self, argv: &[String]) -> Vec<String> {
        match &self.kind {
            Kind::Seatbelt => {
                let mut v = vec![SANDBOX_EXEC.to_string(), "-p".to_string(), seatbelt_profile(&self.policy)];
                v.extend(argv.iter().cloned());
                v
            }
            Kind::Bwrap(bwrap) => bwrap_args_with(&bwrap.to_string_lossy(), &self.policy, argv),
            Kind::None => argv.to_vec(),
        }
    }
}

impl Sandbox for OsSandbox {
    fn enforcement(&self) -> Enforcement {
        match self.kind {
            Kind::Seatbelt | Kind::Bwrap(_) => Enforcement::Full,
            Kind::None => Enforcement::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(root: &std::path::Path, network: bool) -> SandboxPolicy {
        SandboxPolicy { writable_roots: vec![root.to_path_buf()], network, ..Default::default() }
    }

    #[test]
    fn file_only_roots_are_writable_but_carry_no_unix_socket_rules() {
        let p = seatbelt_profile(&SandboxPolicy {
            writable_roots: vec!["/w".into()],
            file_only_roots: vec!["/host/T".into()],
            network: false,
        });
        assert!(p.contains("(allow file-write* (subpath \"/host/T\"))"), "{p}");
        assert!(!p.contains("unix-socket (subpath \"/host/T\")"), "host temp sockets must stay unreachable: {p}");
        assert!(p.contains("unix-socket (subpath \"/w\")"), "{p}");
        let a = bwrap_args(&SandboxPolicy { file_only_roots: vec!["/host/T".into()], ..Default::default() }, &["x".into()]).join(" ");
        assert!(a.contains("--bind /host/T /host/T"), "{a}");
    }

    #[test]
    fn seatbelt_profile_denies_writes_outside_roots_and_network() {
        let p = seatbelt_profile(&SandboxPolicy { writable_roots: vec!["/work/a \"b\"".into()], network: false, ..Default::default() });
        assert!(p.contains("(allow file-write* (subpath \"/work/a \\\"b\\\"\"))"), "{p}");
        assert!(p.contains("(deny default)") && !p.contains("(remote ip)"), "network denied by default: {p}");
        let open = seatbelt_profile(&SandboxPolicy { writable_roots: vec![], network: true, ..Default::default() });
        assert!(open.contains("(allow network-outbound (remote ip))"));
    }

    #[test]
    fn bwrap_args_bind_roots_and_unshare_net() {
        let a = bwrap_args(&SandboxPolicy { writable_roots: vec!["/w".into()], network: false, ..Default::default() }, &["bash".into(), "-c".into(), "ls".into()]);
        let s = a.join(" ");
        assert!(s.starts_with("bwrap --ro-bind / /"), "{s}");
        assert!(s.contains("--bind /w /w"));
        assert!(s.contains("--unshare-all") && !s.contains("--share-net"));
        assert!(s.ends_with("-- bash -c ls"));
        let net = bwrap_args(&SandboxPolicy { writable_roots: vec![], network: true, ..Default::default() }, &["x".into()]);
        assert!(net.join(" ").contains("--share-net"));
    }

    #[test]
    fn unavailable_sandbox_reports_none_and_passes_argv_through() {
        let sb = OsSandbox::none(SandboxPolicy { writable_roots: vec![], network: false, ..Default::default() });
        assert_eq!(sb.enforcement(), Enforcement::None);
        assert_eq!(sb.wrap(&["echo".into(), "hi".into()]), vec!["echo".to_string(), "hi".to_string()]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn sandboxed_write_outside_root_fails_inside_succeeds() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let sb = OsSandbox::detect(policy(root.path(), false));
        assert_eq!(sb.enforcement(), Enforcement::Full);
        let run = |cmd: String| {
            let argv = sb.wrap(&["/bin/sh".into(), "-c".into(), cmd]);
            std::process::Command::new(&argv[0]).args(&argv[1..]).status().unwrap().success()
        };
        let inside = root.path().join("ok.txt");
        let out = outside.path().join("nope.txt");
        assert!(run(format!("echo hi > '{}'", inside.display())), "write inside root must succeed");
        assert!(!run(format!("echo hi > '{}'", out.display())), "write outside root must be denied");
        assert!(inside.exists() && !out.exists());
    }

    #[test]
    fn seatbelt_profile_is_deny_default() {
        let p = seatbelt_profile(&SandboxPolicy { writable_roots: vec!["/w".into()], network: true, ..Default::default() });
        assert!(p.contains("(deny default)"), "{p}");
        assert!(!p.contains("(allow default)"));
        assert!(!p.contains("(remote unix-socket))"), "must not allow every unix socket: {p}");
    }

    #[test]
    fn keychain_and_network_fetching_services_are_gated() {
        let offline = seatbelt_profile(&SandboxPolicy { writable_roots: vec![], network: false, ..Default::default() });
        assert!(!offline.contains("SecurityServer") && !offline.contains("trustd") && !offline.contains("ocspd"), "{offline}");
        let online = seatbelt_profile(&SandboxPolicy { writable_roots: vec![], network: true, ..Default::default() });
        assert!(online.contains("com.apple.trustd") && !online.contains("SecurityServer"));
    }

    #[test]
    fn no_terminal_devices_and_host_socket_dirs_hidden() {
        let p = seatbelt_profile(&SandboxPolicy { writable_roots: vec![], network: false, ..Default::default() });
        assert!(!p.contains("ttys") && !p.contains("pseudo-tty") && !p.contains("\"/dev/tty\""), "{p}");
        let s = bwrap_args(&SandboxPolicy { writable_roots: vec![], network: true, ..Default::default() }, &["x".into()]).join(" ");
        assert!(s.contains("--tmpfs /run") && s.contains("--tmpfs /var/run"), "{s}");
    }

    #[test]
    fn bwrap_uses_new_session_and_unshares_everything() {
        let s = bwrap_args(&SandboxPolicy { writable_roots: vec![], network: true, ..Default::default() }, &["x".into()]).join(" ");
        assert!(s.contains("--new-session") && s.contains("--unshare-all") && s.contains("--share-net"), "{s}");
        let s = bwrap_args(&SandboxPolicy { writable_roots: vec![], network: false, ..Default::default() }, &["x".into()]).join(" ");
        assert!(s.contains("--unshare-all") && !s.contains("--share-net"), "{s}");
    }

    #[cfg(target_os = "macos")]
    fn sandboxed(root: &std::path::Path, network: bool, cmd: &str) -> std::process::Output {
        let sb = OsSandbox::detect(policy(root, network));
        let argv = sb.wrap(&["/bin/bash".into(), "-c".into(), cmd.into()]);
        std::process::Command::new(&argv[0]).args(&argv[1..]).current_dir(root).output().unwrap()
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn common_dev_commands_work_under_deny_default() {
        let root = tempfile::tempdir().unwrap();
        let out = sandboxed(root.path(), false, "set -e; echo hi > f.txt; cat f.txt; ls -la >/dev/null; mkdir -p d/e; mv f.txt d/e/; date >/dev/null; /usr/bin/env >/dev/null; grep -q hi d/e/f.txt; sed -n 1p d/e/f.txt; uname -a >/dev/null; echo done");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && stdout.contains("done"), "stdout={stdout} stderr={}", String::from_utf8_lossy(&out.stderr));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn apple_events_and_launch_services_are_denied() {
        let root = tempfile::tempdir().unwrap();
        let out = sandboxed(root.path(), true, "/usr/bin/osascript -e 'tell application \"System Events\" to get name of first process'");
        assert!(!out.status.success(), "Apple Events must be blocked inside the sandbox");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn unix_sockets_outside_roots_are_denied_even_with_network() {
        let sock_dir = tempfile::tempdir().unwrap();
        let sock = sock_dir.path().join("s.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let probe = format!("/usr/bin/perl -MIO::Socket::UNIX -e 'IO::Socket::UNIX->new(Peer => $ARGV[0]) or exit 1' '{}'", sock.display());
        let control = std::process::Command::new("/bin/sh").args(["-c", &probe]).status().unwrap().success();
        assert!(control, "control: unsandboxed nc reaches the socket");
        let root = tempfile::tempdir().unwrap();
        assert!(!sandboxed(root.path(), true, &probe).status.success(), "unix socket outside writable roots must be denied");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn sandboxed_network_is_denied() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let probe = format!("/usr/bin/nc -z -w 2 127.0.0.1 {port}");
        let unsandboxed = std::process::Command::new("/bin/sh").args(["-c", &probe]).status().unwrap().success();
        assert!(unsandboxed, "control: nc must reach the local listener without a sandbox");
        let root = tempfile::tempdir().unwrap();
        let sb = OsSandbox::detect(policy(root.path(), false));
        let argv = sb.wrap(&["/bin/sh".into(), "-c".into(), probe.clone()]);
        let sandboxed = std::process::Command::new(&argv[0]).args(&argv[1..]).status().unwrap().success();
        assert!(!sandboxed, "network must be denied inside the sandbox");
        let open = OsSandbox::detect(policy(root.path(), true));
        let argv = open.wrap(&["/bin/sh".into(), "-c".into(), probe]);
        assert!(std::process::Command::new(&argv[0]).args(&argv[1..]).status().unwrap().success(), "network=true allows it");
    }
}
