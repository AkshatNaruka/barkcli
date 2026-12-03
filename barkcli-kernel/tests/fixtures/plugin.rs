//! Fixture plugin for plugin_host tests. Modes: ok | major2 | garbage | silent.
use std::io::{BufRead, Write};
use std::time::Duration;

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_else(|| "ok".into());
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    let mut line = String::new();
    let _ = stdin.lock().read_line(&mut line);
    match mode.as_str() {
        "garbage" => {
            let _ = writeln!(out, "debug: starting up");
        }
        "silent" => std::thread::sleep(Duration::from_secs(30)),
        "spawn" => {
            // Leave a grandchild in our process group, then exit on goodbye.
            #[allow(clippy::zombie_processes)] // deliberately left running: the test checks group kill
            let child = std::process::Command::new("sleep").arg("30").spawn().expect("spawn sleep");
            let _ = writeln!(
                out,
                r#"{{"jsonrpc":"2.0","id":1,"result":{{"name":"fixture-{}","protocol_major":1,"capabilities":[]}}}}"#,
                child.id()
            );
            let _ = out.flush();
            let mut bye = String::new();
            let _ = stdin.lock().read_line(&mut bye);
            return;
        }
        _ => {
            let major = if mode == "major2" { 2 } else { 1 };
            let _ = writeln!(
                out,
                r#"{{"jsonrpc":"2.0","id":1,"result":{{"name":"fixture","protocol_major":{major},"capabilities":["tools","future-thing"]}}}}"#
            );
        }
    }
    let _ = out.flush();
    // Stay alive until killed or stdin closes.
    let mut rest = String::new();
    while stdin.lock().read_line(&mut rest).unwrap_or(0) > 0 {
        rest.clear();
    }
}
