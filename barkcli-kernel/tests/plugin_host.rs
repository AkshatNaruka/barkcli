#![cfg(unix)]
use std::path::Path;
use std::time::Duration;

use barkcli_kernel::plugin_host::{PluginProcess, PLUGIN_PROTOCOL_MAJOR};

async fn spawn(mode: &str, timeout: Duration) -> barkcli_kernel::Result<PluginProcess> {
    let exe = Path::new(env!("CARGO_BIN_EXE_barkcli-kernel-fixture-plugin"));
    PluginProcess::spawn(exe, &[mode.to_string()], &["tools"], timeout).await
}

fn alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

#[tokio::test]
async fn handshake_ok_ignores_unknown_capabilities() {
    let p = spawn("ok", Duration::from_secs(10)).await.unwrap();
    assert_eq!(p.info().name, "fixture");
    assert_eq!(p.info().protocol_major, PLUGIN_PROTOCOL_MAJOR);
    assert!(p.info().capabilities.contains(&"tools".to_string()));
    p.shutdown(Duration::from_millis(200)).await;
}

#[tokio::test]
async fn incompatible_major_is_rejected() {
    let err = spawn("major2", Duration::from_secs(10)).await.err().expect("must fail");
    assert!(err.to_string().contains("incompatible protocol major"), "{err}");
}

#[tokio::test]
async fn stdout_garbage_is_a_protocol_error() {
    let err = spawn("garbage", Duration::from_secs(10)).await.err().expect("must fail");
    assert!(err.to_string().contains("non-JSON line on stdout"), "{err}");
}

#[tokio::test]
async fn silent_plugin_times_out_and_drop_kills_it() {
    let err = spawn("silent", Duration::from_millis(300)).await.err().expect("must time out");
    assert!(err.to_string().contains("handshake timed out"), "{err}");

    let p = spawn("ok", Duration::from_secs(10)).await.unwrap();
    let pid = p.pid().unwrap();
    assert!(alive(pid));
    drop(p);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!alive(pid), "dropping PluginProcess must kill the plugin");
}

#[tokio::test]
async fn graceful_shutdown_still_kills_the_process_group() {
    let p = spawn("spawn", Duration::from_secs(10)).await.unwrap();
    let grandchild: u32 = p.info().name.trim_start_matches("fixture-").parse().unwrap();
    assert!(alive(grandchild));
    p.shutdown(Duration::from_secs(2)).await; // leader exits on goodbye within grace
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!alive(grandchild), "a plugin's background child must not outlive shutdown");
}
