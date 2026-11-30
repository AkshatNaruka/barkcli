//! `barkcli acp` — inbound ACP server entry point.

use anyhow::{bail, Result};

use crate::acp::{decode_request, BarkAcpServer, JsonRpcRequest};

const HELP: &str = "\
barkcli acp — Agent Client Protocol v1 server

Usage:
  barkcli acp --help
  barkcli acp --demo <json-rpc-line>   Process one request and print the response

Register `barkcli acp` as an agent in T3 Code, Zed, JetBrains or Neovim.
BYOS agents are driven outbound through the AgentRuntime trait.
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
    fn prompt(&self, _session: &str, text: &str) -> Result<Vec<crate::acp::SessionUpdate>> {
        Ok(vec![
            crate::acp::SessionUpdate::AgentMessage {
                text: text.to_string(),
            },
            crate::acp::SessionUpdate::Completed,
        ])
    }
}
