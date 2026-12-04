use anyhow::Result;
use comfy_table::{Cell, Color};

use crate::agent::toolchain::get_toolchain_packages;
use crate::util::{display, style};

/// `barkcli tools` — Inspect installed external agent tools and installation status.
pub fn run_tools(_args: &[String]) -> Result<()> {
    let pkgs = get_toolchain_packages();
    let mut t = display::table();
    t.set_header(display::header(vec!["Tool", "Role", "Status", "Version / Path", "License", "Install Command"]));

    for p in &pkgs {
        let status_cell = if p.installed {
            Cell::new("Installed").fg(Color::Green)
        } else {
            Cell::new("Not Found").fg(Color::Yellow)
        };

        let ver_or_path = match (&p.version, &p.binary_path) {
            (Some(v), Some(path)) => format!("{v} ({path})"),
            (None, Some(path)) => path.clone(),
            _ => "—".to_string(),
        };

        let role_str = match p.role {
            crate::agent::ToolRole::AgentRunner => "Agent Backend",
            crate::agent::ToolRole::SecurityGate => "Security Gate",
            crate::agent::ToolRole::BrowserAutomation => "Browser Automation",
        };

        t.add_row(vec![
            Cell::new(&p.name),
            Cell::new(role_str),
            status_cell,
            Cell::new(ver_or_path),
            Cell::new(format!("{} ({})", p.license, p.author)),
            Cell::new(&p.install_command),
        ]);
    }

    println!("{t}");
    println!("{} {}", style::ok("MCP:"), mcp_summary());
    println!(
        "{} fx can run as an agent backend; deepsec and agent-browser are detected only.",
        style::ok("Toolchain:")
    );
    Ok(())
}

/// One line describing barkcli's own MCP server.
pub fn mcp_summary() -> String {
    format!(
        "{} MCP tools over stdio — run `barkcli mcp` from any MCP client",
        crate::mcp::McpServer::new().tool_count()
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn tools_prints_mcp_tool_count() {
        let count = crate::mcp::McpServer::new().tool_count();
        assert!(count > 50, "{count}");
        let line = super::mcp_summary();
        assert!(line.contains(&format!("{count} MCP tools")), "{line}");
        assert!(line.contains("barkcli mcp"), "{line}");
    }
}

