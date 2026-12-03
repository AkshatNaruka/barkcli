//! `barkcli acp` — inbound ACP server entry point.

use anyhow::{bail, Result};

use crate::acp::{decode_request, BarkAcpServer, JsonRpcRequest};

const HELP: &str = "\
barkcli acp — Agent Client Protocol v1 server

Usage:
  barkcli acp                          Serve ACP over stdio (drives barkcli's native agent)
  barkcli acp --help
  barkcli acp --demo <json-rpc-line>   Debug: process one request with the stub runtime

`barkcli acp` (no flags) is the real server: register it as an agent in an
ACP client. `--demo` uses a stub runtime that returns an error for prompts.
";

pub fn run(args: &[String]) -> Result<()> {
    match args.first().map(String::as_str).unwrap_or("--help") {
        "--help" | "-h" | "help" => print!("{}", HELP),
        "--demo" => {
            let line = args.get(1).ok_or_else(|| anyhow::anyhow!("missing JSON-RPC line"))?;
            let request: JsonRpcRequest = decode_request(line)?;
            let mut server = BarkAcpServer::new(DemoRuntime);
            let response = server.handle(request);
            println!("{}", serde_json::to_string(&response)?);
        }
        other => bail!("unknown acp flag '{}'", other),
    }
    Ok(())
}

struct DemoRuntime;
impl crate::acp::AgentRuntime for DemoRuntime {
    fn name(&self) -> &str {
        "barkcli"
    }
    fn prompt(&self, _session: &str, _text: &str) -> Result<Vec<crate::acp::SessionUpdate>> {
        anyhow::bail!(
            "native runtime not available yet (planned for M2); barkcli acp currently supports initialize/session lifecycle only"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp::{decode_request, BarkAcpServer};

    #[test]
    fn prompt_returns_error_not_echo() {
        let mut server = BarkAcpServer::new(DemoRuntime);
        let new = decode_request(r#"{"jsonrpc":"2.0","id":1,"method":"session/new","params":{}}"#).unwrap();
        let created = serde_json::to_value(server.handle(new)).unwrap();
        let session = created["result"]["sessionId"].as_str().unwrap().to_string();
        let line = format!(
            r#"{{"jsonrpc":"2.0","id":2,"method":"session/prompt","params":{{"sessionId":"{session}","text":"hello"}}}}"#
        );
        let resp = serde_json::to_value(server.handle(decode_request(&line).unwrap())).unwrap();
        assert!(resp.get("result").is_none() || resp["result"].is_null(), "must not succeed: {resp}");
        assert_eq!(resp["error"]["code"], -32000);
        assert!(resp["error"]["message"].as_str().unwrap().contains("not available yet"));
    }
}
