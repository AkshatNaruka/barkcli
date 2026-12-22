//! MCP (Model Context Protocol) server for the barkcli management layer.
//!
//! This module provides a JSON-RPC 2.0 server that communicates over stdio,
//! allowing coding agents to interact with the management layer.
//!
//! # MCP Protocol
//!
//! The MCP protocol uses JSON-RPC 2.0 messages:
//! - `initialize`: Server capabilities and version
//! - `tools/list`: List available tools
//! - `tools/call`: Execute a tool
//! - `resources/list`: List available resources
//! - `resources/read`: Read a resource
//!
//! # Available Tools (80)
//!
//! ## Board Management
//! - `board_list`: List all boards
//! - `board_get`: Get board details
//! - `board_create`: Create a new board
//! - `card_list`: List cards on a board
//! - `card_get`: Get card details
//! - `card_create`: Create a new card
//! - `card_update`: Update a card
//! - `card_move`: Move card to different column
//! - `card_comment`: Add comment to a card
//!
//! ## Task Management
//! - `task_list`: List tasks
//! - `task_get`: Get task details
//! - `task_create`: Create a new task
//! - `task_claim`: Claim a task for an agent
//! - `task_complete`: Mark task as completed
//! - `task_fail`: Mark task as failed
//! - `task_block` / `task_unblock` / `task_heartbeat`: Lifecycle helpers
//! - `progress_note`: Append progress note
//!
//! ## Agent Management
//! - `agent_register`: Register as an agent
//! - `agent_status`: Get agent status
//! - `agent_list`: List registered agents
//! - `agent_heartbeat`: Agent liveness ping
//!
//! ## Code Context
//! - `context_scan`: Scan codebase and build context
//! - `context_get`: Get context for a card
//! - `code_search`: Search code symbols
//! - `callgraph_get`: Get call graph for a file
//! - `metrics_get`: Get code metrics (complexity, risk)
//!
//! ## Management layer
//! - `mind_snapshot` / `overview`: Project health
//! - `skill_list` / `skill_get`: BMAD skills
//! - `intake`: Classify text → card + spec
//! - `prime` / `ready` / `packet_get` / `handoff` / `verify`: Agent handoff helpers
//! - `sprint_list` / `sprint_start` / `sprint_end`: Sprints
//! - `orchestrate_next` / `orchestrate_cycle`: Dispatch
//! - `memory_add` / `memory_search` / `memory_list`: Cross-session memory
//! - `session_spawn` / `session_list` / `session_logs` / `session_kill` / `fleet_status`: Sessions & fleet
//!
//! ## Trust Layer
//! - `guard_scan`: Deterministic pre-merge checks
//! - `receipt_list` / `receipt_get` / `receipt_verify`: Merge receipts and integrity
//! - `review_queue`: Risk-ranked review order
//!
//! ## Autopilot (agent-driven loop with human gates)
//! - `autopilot_status`: Loop phase, human gates, agent next action
//! - `autopilot_propose`: Propose a plan (creates approval gate)
//! - `autopilot_approve` / `autopilot_reject`: Human gate decisions
//! - `packet_claim`: Atomic top-packet claim (ready + claim + Working)
//!
//! # Usage
//!
//! Start the MCP server with:
//! ```bash
//! barkcli mcp
//! ```
//!
//! Or configure it in your agent's MCP settings:
//! ```json
//! {
//!   "mcpServers": {
//!     "barkcli": {
//!       "command": "barkcli",
//!       "args": ["mcp"]
//!     }
//!   }
//! }
//! ```

use std::io::{self, BufRead, Write};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agent::{
    AgentIdentity, AgentRegistry, AgentRole, TaskQueue, TaskStatus,
};
use crate::code::{CallGraph, SymbolIndex};
use crate::models::{Board, Card, Column};
use crate::storage::board_file::{list_board_files, read_board, write_board};
use crate::storage::context::read_context;

/// MCP Server version
pub const MCP_VERSION: &str = "2024-11-05";

/// MCP Server implementation
/// Phase 0 ablation (`BARK_MCP_PROFILE`): stage-scoped tool profiles.
/// `flat` preserves every tool for backward compatibility; role profiles
/// expose only 12 tools each. Expiry condition: remove profiles if future
/// models select tools reliably from the full list.
fn stage_scoped_tools(tools: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
    let profile = std::env::var("BARK_MCP_PROFILE")
        .unwrap_or_else(|_| "flat".to_string())
        .to_lowercase();
    stage_scoped_tools_with_profile(tools, &profile)
}

/// Pure variant used by tests and by callers that already resolved the profile.
fn stage_scoped_tools_with_profile(
    tools: Vec<serde_json::Value>,
    profile: &str,
) -> Vec<serde_json::Value> {
    let allow: &[&str] = match profile {
        "planner" => &[
            "board_list", "board_get", "card_list", "card_get", "context_scan", "context_get",
            "context_file_get", "code_search", "callgraph_get", "memory_search", "brain_neighbors",
            "intake",
        ],
        "coder" => &[
            "card_get", "card_update", "card_move", "task_get", "task_claim", "task_complete",
            "context_get", "code_search", "verify", "guard_scan", "packet_get", "progress_note",
        ],
        "evaluator" => &[
            "verify", "gate_check", "guard_scan", "receipt_list", "receipt_get", "receipt_verify",
            "review_queue", "context_get", "code_search", "card_get", "session_logs", "health",
        ],
        _ => return tools,
    };
    tools
        .into_iter()
        .filter(|tool| {
            tool.get("name")
                .and_then(|name| name.as_str())
                .is_some_and(|name| allow.contains(&name))
        })
        .collect()
}

pub struct McpServer {
    board_name: Option<String>,
    agent_id: Option<String>,
}

/// JSON-RPC request
#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    jsonrpc: String,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

/// JSON-RPC response
#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: String,
    id: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<JsonRpcError>,
}

/// JSON-RPC error
#[derive(Debug, Serialize)]
struct JsonRpcError {
    code: i32,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
}

impl JsonRpcError {
    fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
}

impl McpServer {
    /// Create a new MCP server
    pub fn new() -> Self {
        Self {
            board_name: None,
            agent_id: None,
        }
    }

    /// Start the MCP server (blocks on stdio)
    pub fn run(&mut self) -> Result<()> {
        let stdin = io::stdin();
        let mut reader = stdin.lock();
        let mut stdout = io::stdout();

        let mut buffer = String::new();

        loop {
            buffer.clear();
            match reader.read_line(&mut buffer) {
                Ok(0) => break, // EOF
                Ok(_) => {
                    let line = buffer.trim();
                    if line.is_empty() {
                        continue;
                    }

                    // Parse JSON-RPC request
                    match serde_json::from_str::<JsonRpcRequest>(line) {
                        Ok(request) => {
                            let response = self.handle_request(request);
                            let response_json = serde_json::to_string(&response)?;
                            writeln!(stdout, "{}", response_json)?;
                            stdout.flush()?;
                        }
                        Err(e) => {
                            let error = JsonRpcResponse {
                                jsonrpc: "2.0".to_string(),
                                id: None,
                                result: None,
                                error: Some(JsonRpcError::new(-32700, format!("Parse error: {}", e))),
                            };
                            let response_json = serde_json::to_string(&error)?;
                            writeln!(stdout, "{}", response_json)?;
                            stdout.flush()?;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Error reading stdin: {}", e);
                    break;
                }
            }
        }

        Ok(())
    }

    /// Handle a JSON-RPC request
    fn handle_request(&mut self, request: JsonRpcRequest) -> JsonRpcResponse {
        match request.method.as_str() {
            "initialize" => self.handle_initialize(request),
            "initialized" => JsonRpcResponse {
                jsonrpc: "2.0".to_string(),
                id: request.id,
                result: Some(serde_json::json!({})),
                error: None,
            },
            "tools/list" => self.handle_tools_list(request),
            "tools/call" => self.handle_tools_call(request),
            "resources/list" => self.handle_resources_list(request),
            "resources/read" => self.handle_resources_read(request),
            _ => JsonRpcResponse {
                jsonrpc: "2.0".to_string(),
                id: request.id,
                result: None,
                error: Some(JsonRpcError::new(-32601, format!("Method not found: {}", request.method))),
            },
        }
    }

    /// Handle initialize request
    fn handle_initialize(&self, request: JsonRpcRequest) -> JsonRpcResponse {
        JsonRpcResponse {
            jsonrpc: "2.0".to_string(),
            id: request.id,
            result: Some(serde_json::json!({
                "protocolVersion": MCP_VERSION,
                "capabilities": {
                    "tools": {
                        "listChanged": false
                    },
                    "resources": {
                        "subscribe": false,
                        "listChanged": false
                    }
                },
                "serverInfo": {
                    "name": "barkcli-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                }
            })),
            error: None,
        }
    }

    /// Handle tools/list request
    fn handle_tools_list(&self, request: JsonRpcRequest) -> JsonRpcResponse {
        let tools = vec![
            // Board management tools
            serde_json::json!({
                "name": "board_list",
                "description": "List all boards in the project",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "board_get",
                "description": "Get board details including columns and cards",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "name": {
                            "type": "string",
                            "description": "Board name (optional, uses default if not provided)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "board_create",
                "description": "Create a new board with columns",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "name": {
                            "type": "string",
                            "description": "Board name"
                        },
                        "columns": {
                            "type": "array",
                            "items": {"type": "string"},
                            "description": "Column names (optional, defaults to ['todo', 'doing', 'review', 'done'])"
                        }
                    },
                    "required": ["name"]
                }
            }),
            serde_json::json!({
                "name": "card_list",
                "description": "List all cards on a board, optionally filtered by column or priority",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "column": {
                            "type": "string",
                            "description": "Filter by column name"
                        },
                        "priority": {
                            "type": "string",
                            "description": "Filter by priority (high, medium, low)"
                        },
                        "label": {
                            "type": "string",
                            "description": "Filter by label"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "card_get",
                "description": "Get detailed information about a specific card",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "card_id": {
                            "type": "string",
                            "description": "Card ID"
                        }
                    },
                    "required": ["card_id"]
                }
            }),
            serde_json::json!({
                "name": "card_create",
                "description": "Create a new card on the board",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "title": {
                            "type": "string",
                            "description": "Card title"
                        },
                        "description": {
                            "type": "string",
                            "description": "Card description"
                        },
                        "column": {
                            "type": "string",
                            "description": "Column to place card in (default: first column)"
                        },
                        "priority": {
                            "type": "string",
                            "description": "Priority (high, medium, low)"
                        },
                        "labels": {
                            "type": "array",
                            "items": {"type": "string"},
                            "description": "Labels for the card"
                        },
                        "effort": {
                            "type": "integer",
                            "description": "Story points / effort estimate"
                        },
                        "acceptance_criteria": {
                            "type": "array",
                            "items": {"type": "string"},
                            "description": "Acceptance criteria"
                        }
                    },
                    "required": ["title"]
                }
            }),
            serde_json::json!({
                "name": "card_update",
                "description": "Update an existing card",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "card_id": {
                            "type": "string",
                            "description": "Card ID"
                        },
                        "title": {
                            "type": "string",
                            "description": "New title"
                        },
                        "description": {
                            "type": "string",
                            "description": "New description"
                        },
                        "priority": {
                            "type": "string",
                            "description": "New priority"
                        },
                        "labels": {
                            "type": "array",
                            "items": {"type": "string"},
                            "description": "New labels"
                        },
                        "effort": {
                            "type": "integer",
                            "description": "New effort estimate"
                        },
                        "acceptance_criteria": {
                            "type": "array",
                            "items": {"type": "string"},
                            "description": "New acceptance criteria"
                        }
                    },
                    "required": ["card_id"]
                }
            }),
            serde_json::json!({
                "name": "card_move",
                "description": "Move a card to a different column",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "card_id": {
                            "type": "string",
                            "description": "Card ID"
                        },
                        "column": {
                            "type": "string",
                            "description": "Target column name"
                        }
                    },
                    "required": ["card_id", "column"]
                }
            }),
            serde_json::json!({
                "name": "card_comment",
                "description": "Add a comment to a card",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "card_id": {
                            "type": "string",
                            "description": "Card ID"
                        },
                        "author": {
                            "type": "string",
                            "description": "Comment author"
                        },
                        "text": {
                            "type": "string",
                            "description": "Comment text"
                        }
                    },
                    "required": ["card_id", "author", "text"]
                }
            }),
            // Task management tools
            serde_json::json!({
                "name": "task_list",
                "description": "List tasks in the queue, optionally filtered by status or agent",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "status": {
                            "type": "string",
                            "description": "Filter by status (pending, assigned, in_progress, completed, failed)"
                        },
                        "agent_id": {
                            "type": "string",
                            "description": "Filter by assigned agent"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "task_get",
                "description": "Get detailed information about a specific task",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "task_id": {
                            "type": "string",
                            "description": "Task ID"
                        }
                    },
                    "required": ["task_id"]
                }
            }),
            serde_json::json!({
                "name": "task_create",
                "description": "Create a new task in the queue",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "card_id": {
                            "type": "string",
                            "description": "Associated card ID"
                        },
                        "title": {
                            "type": "string",
                            "description": "Task title"
                        },
                        "description": {
                            "type": "string",
                            "description": "Task description"
                        },
                        "priority": {
                            "type": "string",
                            "description": "Priority (high, medium, low)"
                        },
                        "acceptance_criteria": {
                            "type": "array",
                            "items": {"type": "string"},
                            "description": "Acceptance criteria"
                        }
                    },
                    "required": ["card_id", "title"]
                }
            }),
            serde_json::json!({
                "name": "task_claim",
                "description": "Claim a task for an agent (lease-based, idempotent per agent)",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "task_id": {
                            "type": "string",
                            "description": "Task ID"
                        },
                        "agent_id": {
                            "type": "string",
                            "description": "Agent ID claiming the task"
                        },
                        "session_id": {
                            "type": "string",
                            "description": "Session ID holding the lease (optional)"
                        },
                        "lease_minutes": {
                            "type": "integer",
                            "description": "Lease duration in minutes (default 30)"
                        }
                    },
                    "required": ["task_id", "agent_id"]
                }
            }),
            serde_json::json!({
                "name": "task_complete",
                "description": "Mark a task as completed after the project's test gate passes (refused when the gate fails)",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Worktree to gate (default: project root)"
                        },
                        "command": {
                            "type": "string",
                            "description": "Test command override (default: detected)"
                        },
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "task_id": {
                            "type": "string",
                            "description": "Task ID"
                        },
                        "summary": {
                            "type": "string",
                            "description": "Summary of work done"
                        },
                        "files_changed": {
                            "type": "array",
                            "items": {"type": "string"},
                            "description": "List of files changed"
                        },
                        "commit_sha": {
                            "type": "string",
                            "description": "Git commit SHA"
                        }
                    },
                    "required": ["task_id"]
                }
            }),
            serde_json::json!({
                "name": "task_fail",
                "description": "Mark a task as failed",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "task_id": {
                            "type": "string",
                            "description": "Task ID"
                        },
                        "reason": {
                            "type": "string",
                            "description": "Failure reason"
                        }
                    },
                    "required": ["task_id"]
                }
            }),
            // Agent management tools
            serde_json::json!({
                "name": "agent_register",
                "description": "Register as an agent with the management layer",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "agent_id": {
                            "type": "string",
                            "description": "Unique agent identifier"
                        },
                        "name": {
                            "type": "string",
                            "description": "Human-readable agent name"
                        },
                        "role": {
                            "type": "string",
                            "description": "Agent role (scrum-master, product-owner, tech-lead, project-manager)"
                        }
                    },
                    "required": ["agent_id", "name", "role"]
                }
            }),
            serde_json::json!({
                "name": "agent_status",
                "description": "Get agent status and statistics",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "agent_id": {
                            "type": "string",
                            "description": "Agent ID"
                        }
                    },
                    "required": ["agent_id"]
                }
            }),
            serde_json::json!({
                "name": "agent_list",
                "description": "List all registered agents",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "required": []
                }
            }),
            // Code context tools
            serde_json::json!({
                "name": "context_scan",
                "description": "Scan codebase and build context for cards",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "context_get",
                "description": "Get code context for a specific card",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "card_id": {
                            "type": "string",
                            "description": "Card ID"
                        }
                    },
                    "required": ["card_id"]
                }
            }),
            serde_json::json!({
                "name": "context_file_get",
                "description": "Read the living project context file (project_context.md) — start sessions from this instead of re-exploring the codebase. Pass 'section' (snapshot|active|architecture|conventions|decisions|specs|sessions) for one block only. Auto-generates the file on first call.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "section": {
                            "type": "string",
                            "description": "Optional section id to read just that one"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "context_digest",
                "description": "Regenerate/refresh project_context.md from tracked work (board, sessions, memory, specs, code map). Run after finishing a batch of work. polish=true additionally rewrites the Brief section via the configured LLM (facts-only guard) — only when the user asks for it.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "polish": {
                            "type": "boolean",
                            "description": "Rewrite the Brief section with the configured LLM (one facts-only call). Opt-in."
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "code_search",
                "description": "Search code symbols in the codebase",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Search query"
                        },
                        "limit": {
                            "type": "integer",
                            "description": "Maximum results (default: 10)"
                        }
                    },
                    "required": ["query"]
                }
            }),
            serde_json::json!({
                "name": "callgraph_get",
                "description": "Get call graph for a specific file",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "file": {
                            "type": "string",
                            "description": "File path"
                        }
                    },
                    "required": ["file"]
                }
            }),
            serde_json::json!({
                "name": "metrics_get",
                "description": "Get code metrics for a file",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "file": {
                            "type": "string",
                            "description": "File path"
                        }
                    },
                    "required": ["file"]
                }
            }),
            // Sprint management tools
            serde_json::json!({
                "name": "sprint_list",
                "description": "List all sprints for a board",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "sprint_start",
                "description": "Start a new sprint",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "name": {
                            "type": "string",
                            "description": "Sprint name"
                        },
                        "end_date": {
                            "type": "string",
                            "description": "End date (YYYY-MM-DD)"
                        }
                    },
                    "required": ["name"]
                }
            }),
            serde_json::json!({
                "name": "sprint_end",
                "description": "End the current sprint",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "name": {
                            "type": "string",
                            "description": "Sprint name (default: current)"
                        }
                    },
                    "required": []
                }
            }),
            // Orchestration tools
            serde_json::json!({
                "name": "orchestrate_next",
                "description": "Get the next task to work on",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "orchestrate_cycle",
                "description": "Run an orchestration cycle",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "role": {
                            "type": "string",
                            "description": "Orchestration role"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "memory_add",
                "description": "Store a memory entry for cross-session learning",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "content": {
                            "type": "string",
                            "description": "Memory content to store"
                        },
                        "tier": {
                            "type": "string",
                            "enum": ["working", "short", "long", "external"],
                            "description": "Memory tier (default: short)"
                        },
                        "tags": {
                            "type": "array",
                            "items": {"type": "string"},
                            "description": "Tags for categorization"
                        },
                        "source": {
                            "type": "string",
                            "description": "Source context (card id, session id, etc.)"
                        }
                    },
                    "required": ["content"]
                }
            }),
            serde_json::json!({
                "name": "memory_search",
                "description": "Search memories using BM25 text matching",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Search query"
                        },
                        "top": {
                            "type": "integer",
                            "description": "Number of results (default: 5)"
                        }
                    },
                    "required": ["query"]
                }
            }),
            serde_json::json!({
                "name": "memory_list",
                "description": "List stored memories",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "tier": {
                            "type": "string",
                            "enum": ["working", "short", "long", "external"],
                            "description": "Filter by tier"
                        },
                        "limit": {
                            "type": "integer",
                            "description": "Max results (default: 20)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "memory_brief",
                "description": "Top memories by importance and recency, for boot context",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "limit": {
                            "type": "integer",
                            "description": "Max results (default: 10)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "brain_graph",
                "description": "Return the brain knowledge graph (nodes + edges) as JSON",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "brain_neighbors",
                "description": "Return nodes connected to a given node in the brain graph",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "node_id": {
                            "type": "string",
                            "description": "Node id (e.g. mem-..., session:..., card:..., agent:...)"
                        }
                    },
                    "required": ["node_id"]
                }
            }),
            serde_json::json!({
                "name": "agent_heartbeat",
                "description": "Send a heartbeat to indicate the agent is alive",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "agent_id": {
                            "type": "string",
                            "description": "Agent ID"
                        }
                    },
                    "required": ["agent_id"]
                }
            }),
            // Mind & Skills (SPEC-004 R3)
            serde_json::json!({
                "name": "mind_snapshot",
                "description": "Get Mind snapshot (board health, blockers, stale, next actions)",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "overview",
                "description": "Human narrative overview (4 panels) from Mind",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "skill_list",
                "description": "List all skills (mvp/planning/scrum-master/test)",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "skill_get",
                "description": "Get a skill by id",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "Skill id"
                        }
                    },
                    "required": ["id"]
                }
            }),
            serde_json::json!({
                "name": "intake",
                "description": "Classify natural language into card + spec (offline heuristic if no LLM)",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "text": {
                            "type": "string",
                            "description": "Human input text"
                        },
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "bug": {
                            "type": "boolean",
                            "description": "Force bug"
                        },
                        "feature": {
                            "type": "boolean",
                            "description": "Force feature"
                        }
                    },
                    "required": ["text"]
                }
            }),
            serde_json::json!({
                "name": "prime",
                "description": "One-shot boot context for an agent: board, next actions, memory, skills, queue, verify profile, git (<8KB)",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "ready",
                "description": "Ranked runnable tasks with reasons (dependency + overlap aware)",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "role": {
                            "type": "string",
                            "description": "Agent role for scoring (default scrum-master)"
                        },
                        "limit": {
                            "type": "integer",
                            "description": "Max items (default 10)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "packet_get",
                "description": "Fully enriched executable packet for a task: goal, AC, files, skills, prior art, verify steps",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "task_id": {
                            "type": "string",
                            "description": "Task ID"
                        }
                    },
                    "required": ["task_id"]
                }
            }),
            serde_json::json!({
                "name": "progress_note",
                "description": "Append a timestamped progress note to a task",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "task_id": {
                            "type": "string",
                            "description": "Task ID"
                        },
                        "author": {
                            "type": "string",
                            "description": "Author (agent id)"
                        },
                        "text": {
                            "type": "string",
                            "description": "Note text"
                        }
                    },
                    "required": ["task_id", "author", "text"]
                }
            }),
            serde_json::json!({
                "name": "task_block",
                "description": "Park a task as blocked with a reason",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "task_id": {
                            "type": "string",
                            "description": "Task ID"
                        },
                        "author": {
                            "type": "string",
                            "description": "Author (agent id)"
                        },
                        "reason": {
                            "type": "string",
                            "description": "Why blocked"
                        }
                    },
                    "required": ["task_id", "reason"]
                }
            }),
            serde_json::json!({
                "name": "task_unblock",
                "description": "Return a blocked task to pending",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "task_id": {
                            "type": "string",
                            "description": "Task ID"
                        }
                    },
                    "required": ["task_id"]
                }
            }),
            serde_json::json!({
                "name": "task_heartbeat",
                "description": "Refresh the lease on a claimed task",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "task_id": {
                            "type": "string",
                            "description": "Task ID"
                        },
                        "agent_id": {
                            "type": "string",
                            "description": "Agent ID holding the lease"
                        },
                        "lease_minutes": {
                            "type": "integer",
                            "description": "Lease extension in minutes (default 30)"
                        }
                    },
                    "required": ["task_id", "agent_id"]
                }
            }),
            serde_json::json!({
                "name": "handoff",
                "description": "Resume text for a task: goal, notes, blockers, transcript tail, last result",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "task_id": {
                            "type": "string",
                            "description": "Task ID"
                        }
                    },
                    "required": ["task_id"]
                }
            }),
            serde_json::json!({
                "name": "verify",
                "description": "Run the repo verify profile (test/lint/build). Optionally inside a task worktree.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "task_id": {
                            "type": "string",
                            "description": "Run inside this task's worktree (optional)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "guard_scan",
                "description": "Run deterministic pre-merge checks (secrets, dependencies, tests, dangerous patterns). Use before merging agent work.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "range": {
                            "type": "string",
                            "description": "Git revision range (optional; defaults to the worktree)"
                        },
                        "staged": {
                            "type": "boolean",
                            "description": "Scan staged changes instead of the worktree"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "receipt_list",
                "description": "List merge receipts, newest first. Use after a merge to see what shipped and how confident it is.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "card_id": {
                            "type": "string",
                            "description": "Only receipts for this card (optional)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "receipt_get",
                "description": "Get one merge receipt and its markdown rendering by id or card id. Use to show the proof bundle for a card.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id_or_card": {
                            "type": "string",
                            "description": "Receipt id (rcpt_…) or card id"
                        },
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        }
                    },
                    "required": ["id_or_card"]
                }
            }),
            serde_json::json!({
                "name": "receipt_verify",
                "description": "Verify a receipt hash, branch head, and optionally rerun its gate. Use when trusting a receipt from another session or machine.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id_or_card": {
                            "type": "string",
                            "description": "Receipt id (rcpt_…) or card id"
                        },
                        "rerun_gate": {
                            "type": "boolean",
                            "description": "Rerun the recorded gate command (optional)"
                        }
                    },
                    "required": ["id_or_card"]
                }
            }),
            serde_json::json!({
                "name": "review_queue",
                "description": "Risk-ranked cards waiting for review. Use when deciding what to review next.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "all": {
                            "type": "boolean",
                            "description": "Include cards in doing as well as review"
                        },
                        "limit": {
                            "type": "number",
                            "description": "Maximum number of items (optional)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "milestone_list",
                "description": "List milestones for a board",
                "inputSchema": {"type":"object","properties":{"board":{"type":"string","description":"Board name (optional)"}},"required":[]}
            }),
            serde_json::json!({
                "name": "milestone_create",
                "description": "Create a milestone",
                "inputSchema": {"type":"object","properties":{"board":{"type":"string","description":"Board name (optional)"},"title":{"type":"string","description":"Milestone title"},"target_date":{"type":"string","description":"YYYY-MM-DD"},"sort_order":{"type":"integer","description":"Roadmap order (default 0)"}},"required":["title"]}
            }),
            serde_json::json!({
                "name": "milestone_assign",
                "description": "Assign a card to a milestone",
                "inputSchema": {"type":"object","properties":{"board":{"type":"string","description":"Board name (optional)"},"milestone_id":{"type":"string","description":"Milestone ID"},"card_id":{"type":"string","description":"Card ID"},"remove":{"type":"boolean","description":"Unassign instead of assign"}},"required":["milestone_id","card_id"]}
            }),
            serde_json::json!({
                "name": "milestone_ship",
                "description": "Mark a milestone as shipped",
                "inputSchema": {"type":"object","properties":{"board":{"type":"string","description":"Board name (optional)"},"milestone_id":{"type":"string","description":"Milestone ID"}},"required":["milestone_id"]}
            }),
            serde_json::json!({
                "name": "milestone_roadmap",
                "description": "Roadmap progress: per-milestone cards done/total and overdue flags",
                "inputSchema": {"type":"object","properties":{"board":{"type":"string","description":"Board name (optional)"}},"required":[]}
            }),
            serde_json::json!({
                "name": "merge_train_plan",
                "description": "Plan a merge train from gate-passed runs (conflict detection via merge-tree)",
                "inputSchema": {"type":"object","properties":{"board":{"type":"string","description":"Board name (optional)"},"run_ids":{"type":"array","items":{"type":"string"},"description":"Run IDs (optional; defaults to all gate-passed)"}},"required":[]}
            }),
            serde_json::json!({
                "name": "merge_train_run",
                "description": "Execute a merge train (sequential merge of Ready items)",
                "inputSchema": {"type":"object","properties":{"board":{"type":"string","description":"Board name (optional)"},"train_id":{"type":"string","description":"Train ID"}},"required":["train_id"]}
            }),
            serde_json::json!({
                "name": "merge_train_status",
                "description": "Status of a merge train",
                "inputSchema": {"type":"object","properties":{"train_id":{"type":"string","description":"Train ID"}},"required":["train_id"]}
            }),
            serde_json::json!({
                "name": "gate_check",
                "description": "Run gate v2 in a worktree path (cache + retry + evidence)",
                "inputSchema": {"type":"object","properties":{"path":{"type":"string","description":"Worktree path (defaults to cwd)"},"command":{"type":"string","description":"Override gate command (optional)"}},"required":[]}
            }),
            serde_json::json!({
                "name": "worktree_list",
                "description": "List managed worktrees with lifecycle status",
                "inputSchema": {"type":"object","properties":{},"required":[]}
            }),
            serde_json::json!({
                "name": "worktree_checkpoint",
                "description": "Save a hidden git ref checkpoint for a worktree",
                "inputSchema": {"type":"object","properties":{"slug":{"type":"string","description":"Worktree slug"},"label":{"type":"string","description":"Label (default auto)"}},"required":["slug"]}
            }),
            serde_json::json!({
                "name": "agent_loop_tools",
                "description": "List agent loop tools",
                "inputSchema": {"type":"object","properties":{},"required":[]}
            }),
            serde_json::json!({
                "name": "agent_loop_status",
                "description": "Thread event count/status for agent loop",
                "inputSchema": {"type":"object","properties":{"card_id":{"type":"string","description":"Card ID"}},"required":["card_id"]}
            }),
            serde_json::json!({
                "name": "health",
                "description": "Health report: boards, cards, milestones, worktrees, trains, runs, metrics",
                "inputSchema": {"type":"object","properties":{},"required":[]}
            }),
            serde_json::json!({
                "name": "session_spawn",
                "description": "Spawn an agent session, optionally bound to a task (acquires worktree + claims with lease + spawns backend)",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "agent_id": {
                            "type": "string",
                            "description": "Agent identity for this session"
                        },
                        "backend": {
                            "type": "string",
                            "description": "opencode | claude-code | codex | human (default auto)"
                        },
                        "task_id": {
                            "type": "string",
                            "description": "Task to bind (optional)"
                        },
                        "role": {
                            "type": "string",
                            "description": "Agent role (default scrum-master)"
                        }
                    },
                    "required": ["agent_id"]
                }
            }),
            serde_json::json!({
                "name": "session_list",
                "description": "List agent sessions with liveness",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "status": {
                            "type": "string",
                            "description": "Filter by status (optional)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "session_logs",
                "description": "Tail a session transcript",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "session_id": {
                            "type": "string",
                            "description": "Session ID"
                        },
                        "tail": {
                            "type": "integer",
                            "description": "Last N lines (default 50)"
                        }
                    },
                    "required": ["session_id"]
                }
            }),
            serde_json::json!({
                "name": "session_kill",
                "description": "Kill a session and release its lease back to pending",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "session_id": {
                            "type": "string",
                            "description": "Session ID"
                        }
                    },
                    "required": ["session_id"]
                }
            }),
            serde_json::json!({
                "name": "fleet_status",
                "description": "Sessions x tasks x worktrees status for the fleet",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "autopilot_status",
                "description": "Autopilot loop state: phase, human gates, agent next action, counts",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "autopilot_propose",
                "description": "Propose a decomposition plan for a card (creates human approval gate)",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "card_id": {
                            "type": "string",
                            "description": "Card to plan"
                        },
                        "proposed_by": {
                            "type": "string",
                            "description": "Agent id proposing (optional)"
                        }
                    },
                    "required": ["card_id"]
                }
            }),
            serde_json::json!({
                "name": "autopilot_approve",
                "description": "Approve a proposed plan (human gate): applies child cards + queue tasks",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "card_id": {
                            "type": "string",
                            "description": "Card whose proposal to approve"
                        },
                        "create_tasks": {
                            "type": "boolean",
                            "description": "Also create queue tasks (default true)"
                        }
                    },
                    "required": ["card_id"]
                }
            }),
            serde_json::json!({
                "name": "autopilot_reject",
                "description": "Reject a proposed plan with an optional reason",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "card_id": {
                            "type": "string",
                            "description": "Card whose proposal to reject"
                        },
                        "reason": {
                            "type": "string",
                            "description": "Why (optional)"
                        }
                    },
                    "required": ["card_id"]
                }
            }),
            serde_json::json!({
                "name": "packet_claim",
                "description": "Atomically claim the top-ranked runnable packet for an agent (ready + claim + Working)",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "board": {
                            "type": "string",
                            "description": "Board name (optional)"
                        },
                        "agent_id": {
                            "type": "string",
                            "description": "Claiming agent id"
                        },
                        "role": {
                            "type": "string",
                            "description": "Dispatch role for ranking (default scrum-master)"
                        }
                    },
                    "required": ["agent_id"]
                }
            }),
            // ── Smart History Bundles ──
            serde_json::json!({
                "name": "history_scan",
                "description": "Scan git commits and group them into bundles (read-only, never modifies history)",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "branch": {
                            "type": "string",
                            "description": "Branch to scan (default: current)"
                        },
                        "since": {
                            "type": "string",
                            "description": "SHA to start from (exclusive)"
                        },
                        "all": {
                            "type": "boolean",
                            "description": "Scan entire history (default: incremental)"
                        },
                        "no_llm": {
                            "type": "boolean",
                            "description": "Skip LLM refinement (default: use LLM if available)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "bundle_list",
                "description": "List bundles with optional filters",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "branch": {
                            "type": "string",
                            "description": "Filter by branch"
                        },
                        "kind": {
                            "type": "string",
                            "description": "Filter by kind (feat, fix, refactor, docs, chore, test, mixed)"
                        },
                        "status": {
                            "type": "string",
                            "description": "Filter by status (open, sealed)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "bundle_get",
                "description": "Get full details of a single bundle including its commits",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "Bundle ID"
                        }
                    },
                    "required": ["id"]
                }
            }),
            serde_json::json!({
                "name": "bundle_propose",
                "description": "Propose a new grouping (dry-run, shows what would change without modifying)",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "branch": {
                            "type": "string",
                            "description": "Branch to scan (default: current)"
                        }
                    },
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "bundle_approve",
                "description": "Approve a bundle (human gate: marks it sealed and human-approved)",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "Bundle ID to approve"
                        }
                    },
                    "required": ["id"]
                }
            }),
            serde_json::json!({
                "name": "bundle_reject",
                "description": "Reject a bundle and redistribute its commits to Unsorted",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "Bundle ID to reject"
                        }
                    },
                    "required": ["id"]
                }
            }),
            serde_json::json!({
                "name": "bundle_merge",
                "description": "Merge two bundles into one",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "source": {
                            "type": "string",
                            "description": "Bundle ID to merge (will be deleted)"
                        },
                        "target": {
                            "type": "string",
                            "description": "Bundle ID to merge into (kept)"
                        }
                    },
                    "required": ["source", "target"]
                }
            }),
            serde_json::json!({
                "name": "bundle_split",
                "description": "Split a bundle at a commit SHA boundary",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "Bundle ID to split"
                        },
                        "sha": {
                            "type": "string",
                            "description": "Commit SHA to split at (commits from here go to new bundle)"
                        }
                    },
                    "required": ["id", "sha"]
                }
            }),
            serde_json::json!({
                "name": "bundle_move_commit",
                "description": "Move a single commit from one bundle to another",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "sha": {
                            "type": "string",
                            "description": "Commit SHA to move"
                        },
                        "from": {
                            "type": "string",
                            "description": "Source bundle ID"
                        },
                        "to": {
                            "type": "string",
                            "description": "Target bundle ID"
                        }
                    },
                    "required": ["sha", "from", "to"]
                }
            }),
            serde_json::json!({
                "name": "bundle_seal",
                "description": "Seal a bundle (marks it immutable — no further changes allowed)",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "Bundle ID to seal"
                        }
                    },
                    "required": ["id"]
                }
            }),
            serde_json::json!({
                "name": "contribution_analysis",
                "description": "Read the shared contribution graph: leading results, neglected branches, contested claims, open hypotheses, and next experiments. Use at the start of a task to build on verified work instead of repeating it.",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "required": []
                }
            }),
            serde_json::json!({
                "name": "contribution_add",
                "description": "Publish an immutable contribution (insight, hypothesis, result, report, or failure) into the shared graph. Link it to the work it builds on with `parent`.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string", "description": "Short claim or observation" },
                        "kind": { "type": "string", "description": "result | hypothesis | verification | report | insight | failure" },
                        "text": { "type": "string", "description": "Evidence or explanation (optional)" },
                        "parent": { "type": "string", "description": "Run id this contribution builds on (optional)" },
                        "author": { "type": "string", "description": "Agent identity (optional)" },
                        "files": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Files touched or relevant (optional)"
                        }
                    },
                    "required": ["title", "kind"]
                }
            }),
            serde_json::json!({
                "name": "contribution_link",
                "description": "Add a cycle-checked edge between two existing runs. Use when a result builds on a prior result.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "child": { "type": "string", "description": "Child run id" },
                        "parent": { "type": "string", "description": "Parent run id" }
                    },
                    "required": ["child", "parent"]
                }
            }),
            serde_json::json!({
                "name": "contribution_verify",
                "description": "Independently reproduce a gate-passing run by re-running its gate as a different verifier. Self-verification is rejected.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "run_id": { "type": "string", "description": "Run id to reproduce" },
                        "verifier": { "type": "string", "description": "Your agent/account identity" },
                        "note": { "type": "string", "description": "What you observed (optional)" },
                        "board": { "type": "string", "description": "Board name (optional)" }
                    },
                    "required": ["run_id", "verifier"]
                }
            }),
            serde_json::json!({
                "name": "rules_list",
                "description": "List the project rules in AGENTS.md. These are injected into every agent context pack.",
                "inputSchema": {"type":"object","properties":{},"required":[]}
            }),
            serde_json::json!({
                "name": "rules_get",
                "description": "Get one project rule by title.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "title": {"type":"string","description":"Rule title"}
                    },
                    "required": ["title"]
                }
            }),
            serde_json::json!({
                "name": "rules_add",
                "description": "Append a project rule to AGENTS.md so every agent sees it.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "title": {"type":"string","description":"Rule title"},
                        "body": {"type":"string","description":"Rule body"}
                    },
                    "required": ["title","body"]
                }
            }),
            serde_json::json!({
                "name": "graph_search_entity",
                "description": "Find symbols/files in the local Rust/TS code graph.",
                "inputSchema": {"type":"object","properties":{"query":{"type":"string"}},"required":["query"]}
            }),
            serde_json::json!({
                "name": "graph_traverse_deps",
                "description": "Traverse dependencies from a code-graph entity.",
                "inputSchema": {"type":"object","properties":{"id":{"type":"string"},"hops":{"type":"integer"}},"required":["id"]}
            }),
            serde_json::json!({
                "name": "graph_slice_context",
                "description": "Compact context slice for a query: matches plus one-hop dependencies.",
                "inputSchema": {"type":"object","properties":{"query":{"type":"string"}},"required":["query"]}
            }),
            serde_json::json!({
                "name": "submit_spec_escalation",
                "description": "Halt cleanly when a test spec is broken or conflicting. Requests human clarification instead of modifying tests to pass.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "card_id": {"type":"string","description":"Card or thread id"},
                        "reason": {"type":"string","description":"Why the spec cannot be satisfied honestly"},
                        "test_paths": {"type":"array","items":{"type":"string"},"description":"Conflicting test files"}
                    },
                    "required": ["card_id","reason"]
                }
            }),
        ];
        let tools = stage_scoped_tools(tools);
        JsonRpcResponse {
            jsonrpc: "2.0".to_string(),
            id: request.id,
            result: Some(serde_json::json!({
                "tools": tools
            })),
            error: None,
        }
    }

    fn tool_contribution_analysis(&self, _args: Value) -> Result<Value> {
        let store = crate::runtime::RuntimeStore::from_project()?;
        let analysis = store.contribution_index()?.analysis();
        Ok(serde_json::to_value(analysis)?)
    }

    fn tool_contribution_add(&self, args: Value) -> Result<Value> {
        let title = args
            .get("title")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("title is required"))?;
        let kind = crate::runtime::event::ContributionKind::parse(
            args.get("kind").and_then(Value::as_str).unwrap_or("insight"),
        );
        let author = args
            .get("author")
            .and_then(Value::as_str)
            .or(self.agent_id.as_deref())
            .unwrap_or("agent");
        let parent = args.get("parent").and_then(Value::as_str);
        let text = args.get("text").and_then(Value::as_str);
        let files = args
            .get("files")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let store = crate::runtime::RuntimeStore::from_project()?;
        let run = crate::commands::contribute::manual_contribution(
            &store, title, kind, author, parent, files, text,
        )?;
        Ok(serde_json::json!({
            "ok": true,
            "run_id": run.id,
            "kind": run.kind.as_str(),
            "parents": run.effective_parents(),
        }))
    }

    fn tool_contribution_link(&self, args: Value) -> Result<Value> {
        let child = args
            .get("child")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("child is required"))?;
        let parent = args
            .get("parent")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("parent is required"))?;
        let store = crate::runtime::RuntimeStore::from_project()?;
        let run = store.link_run(child, parent)?;
        Ok(serde_json::json!({
            "ok": true,
            "child": run.id,
            "parents": run.effective_parents(),
        }))
    }

    fn tool_contribution_verify(&self, args: Value) -> Result<Value> {
        let run_id = args
            .get("run_id")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("run_id is required"))?;
        let verifier = args
            .get("verifier")
            .and_then(Value::as_str)
            .or(self.agent_id.as_deref())
            .ok_or_else(|| anyhow::anyhow!("verifier is required"))?;
        let board = crate::cli::resolve_board(args.get("board").and_then(Value::as_str))?;
        let service = crate::runtime::RunService::from_project(&board)?;
        let note = args.get("note").and_then(Value::as_str).map(str::to_string);
        let run = service.verify(run_id, verifier, note)?;
        Ok(serde_json::json!({
            "ok": true,
            "run_id": run.id,
            "verified_by": run.verified_by,
            "independent_verifications": run.independent_verifications(),
        }))
    }

    fn tool_rules_list(&self) -> Result<Value> {
        let rules = crate::commands::rules::read_rules()?;
        Ok(serde_json::json!(rules
            .into_iter()
            .map(|rule| serde_json::json!({"title": rule.title, "body": rule.body}))
            .collect::<Vec<_>>()))
    }

    fn tool_rules_get(&self, args: Value) -> Result<Value> {
        let title = args
            .get("title")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("title is required"))?;
        let rule = crate::commands::rules::find_rule(title)?
            .ok_or_else(|| anyhow::anyhow!("rule '{title}' not found"))?;
        Ok(serde_json::json!({"title": rule.title, "body": rule.body}))
    }

    fn tool_rules_add(&self, args: Value) -> Result<Value> {
        let title = args
            .get("title")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("title is required"))?;
        let body = args
            .get("body")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("body is required"))?;
        crate::commands::rules::add_rule(title, body)?;
        Ok(serde_json::json!({"ok": true, "title": title}))
    }

    /// Handle tools/call request
    fn handle_tools_call(&mut self, request: JsonRpcRequest) -> JsonRpcResponse {
        let tool_name = request.params.get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let arguments = request.params.get("arguments")
            .cloned()
            .unwrap_or(serde_json::json!({}));
        let tool_name = tool_name.to_string();
        let result = self.call_tool(&tool_name, arguments);

        match result {
            Ok(value) => {
                let text = serde_json::to_string_pretty(&value).unwrap_or_default();
                JsonRpcResponse {
                    jsonrpc: "2.0".to_string(),
                    id: request.id,
                    result: Some(serde_json::json!({
                        "content": [{
                            "type": "text",
                            "text": text
                        }]
                    })),
                    error: None,
                }
            }
            Err(e) => JsonRpcResponse {
                jsonrpc: "2.0".to_string(),
                id: request.id,
                result: None,
                error: Some(JsonRpcError::new(-32000, e.to_string())),
            },
        }
    }

    /// Number of tools `tools/list` advertises.
    pub fn tool_count(&self) -> usize {
        let request = JsonRpcRequest { jsonrpc: "2.0".into(), id: None, method: "tools/list".into(), params: serde_json::json!({}) };
        self.handle_tools_list(request)
            .result
            .and_then(|r| r.get("tools").and_then(|t| t.as_array()).map(|a| a.len()))
            .unwrap_or(0)
    }

    /// Run one tool by name with JSON arguments (what `tools/call` does,
    /// without the JSON-RPC envelope).
    pub fn call_tool(&mut self, tool_name: &str, arguments: Value) -> Result<Value> {
        match tool_name {
            // Board management
            "board_list" => self.tool_board_list(),
            "board_get" => self.tool_board_get(arguments),
            "board_create" => self.tool_board_create(arguments),
            "card_list" => self.tool_card_list(arguments),
            "card_get" => self.tool_card_get(arguments),
            "card_create" => self.tool_card_create(arguments),
            "card_update" => self.tool_card_update(arguments),
            "card_move" => self.tool_card_move(arguments),
            "card_comment" => self.tool_card_comment(arguments),
            // Task management
            "task_list" => self.tool_task_list(arguments),
            "task_get" => self.tool_task_get(arguments),
            "task_create" => self.tool_task_create(arguments),
            "task_claim" => self.tool_task_claim(arguments),
            "task_complete" => self.tool_task_complete(arguments),
            "task_fail" => self.tool_task_fail(arguments),
            // Agent management
            "agent_register" => self.tool_agent_register(arguments),
            "agent_status" => self.tool_agent_status(arguments),
            "agent_list" => self.tool_agent_list(),
            // Code context
            "context_scan" => self.tool_context_scan(arguments),
            "context_get" => self.tool_context_get(arguments),
            "context_file_get" => self.tool_context_file_get(arguments),
            "context_digest" => self.tool_context_digest(arguments),
            "code_search" => self.tool_code_search(arguments),
            "callgraph_get" => self.tool_callgraph_get(arguments),
            "metrics_get" => self.tool_metrics_get(arguments),
            // Sprint management
            "sprint_list" => self.tool_sprint_list(arguments),
            "sprint_start" => self.tool_sprint_start(arguments),
            "sprint_end" => self.tool_sprint_end(arguments),
            // Orchestration
            "orchestrate_next" => self.tool_orchestrate_next(arguments),
            "orchestrate_cycle" => self.tool_orchestrate_cycle(arguments),
            // Memory
            "memory_add" => self.tool_memory_add(arguments),
            "memory_search" => self.tool_memory_search(arguments),
            "memory_list" => self.tool_memory_list(arguments),
            "memory_brief" => self.tool_memory_brief(arguments),
            "brain_graph" => self.tool_brain_graph(arguments),
            "brain_neighbors" => self.tool_brain_neighbors(arguments),
            "agent_heartbeat" => self.tool_agent_heartbeat(arguments),
            "mind_snapshot" => self.tool_mind_snapshot(arguments),
            "overview" => self.tool_overview(arguments),
            "skill_list" => self.tool_skill_list(arguments),
            "skill_get" => self.tool_skill_get(arguments),
            "intake" => self.tool_intake(arguments),
            "prime" => self.tool_prime(arguments),
            "ready" => self.tool_ready(arguments),
            "packet_get" => self.tool_packet_get(arguments),
            "progress_note" => self.tool_progress_note(arguments),
            "task_block" => self.tool_task_block(arguments),
            "task_unblock" => self.tool_task_unblock(arguments),
            "task_heartbeat" => self.tool_task_heartbeat(arguments),
            "handoff" => self.tool_handoff(arguments),
            "verify" => self.tool_verify(arguments),
            // Trust layer
            "milestone_list" => self.tool_milestone_list(arguments),
            "milestone_create" => self.tool_milestone_create(arguments),
            "milestone_assign" => self.tool_milestone_assign(arguments),
            "milestone_ship" => self.tool_milestone_ship(arguments),
            "milestone_roadmap" => self.tool_milestone_roadmap(arguments),
            "merge_train_plan" => self.tool_merge_train_plan(arguments),
            "merge_train_run" => self.tool_merge_train_run(arguments),
            "merge_train_status" => self.tool_merge_train_status(arguments),
            "gate_check" => self.tool_gate_check(arguments),
            "worktree_list" => self.tool_worktree_list(arguments),
            "worktree_checkpoint" => self.tool_worktree_checkpoint(arguments),
            "agent_loop_tools" => self.tool_agent_loop_tools(arguments),
            "agent_loop_status" => self.tool_agent_loop_status(arguments),
            "health" => self.tool_health(arguments),
            "guard_scan" => self.tool_guard_scan(arguments),
            "submit_spec_escalation" => self.tool_submit_spec_escalation(arguments),
            "graph_search_entity" => self.tool_graph_search_entity(arguments),
            "graph_traverse_deps" => self.tool_graph_traverse_deps(arguments),
            "graph_slice_context" => self.tool_graph_slice_context(arguments),
            "receipt_list" => self.tool_receipt_list(arguments),
            "receipt_get" => self.tool_receipt_get(arguments),
            "receipt_verify" => self.tool_receipt_verify(arguments),
            "review_queue" => self.tool_review_queue(arguments),
            "session_spawn" => self.tool_session_spawn(arguments),
            "session_list" => self.tool_session_list(arguments),
            "session_logs" => self.tool_session_logs(arguments),
            "session_kill" => self.tool_session_kill(arguments),
            "fleet_status" => self.tool_fleet_status(arguments),
            "autopilot_status" => self.tool_autopilot_status(arguments),
            "autopilot_propose" => self.tool_autopilot_propose(arguments),
            "autopilot_approve" => self.tool_autopilot_approve(arguments),
            "autopilot_reject" => self.tool_autopilot_reject(arguments),
            "packet_claim" => self.tool_packet_claim(arguments),
            // Smart History Bundles
            "history_scan" => self.tool_history_scan(arguments),
            "bundle_list" => self.tool_bundle_list(arguments),
            "bundle_get" => self.tool_bundle_get(arguments),
            "bundle_propose" => self.tool_bundle_propose(arguments),
            "bundle_approve" => self.tool_bundle_approve(arguments),
            "bundle_reject" => self.tool_bundle_reject(arguments),
            "bundle_merge" => self.tool_bundle_merge(arguments),
            "bundle_split" => self.tool_bundle_split(arguments),
            "bundle_move_commit" => self.tool_bundle_move_commit(arguments),
            "bundle_seal" => self.tool_bundle_seal(arguments),
            // Contribution graph (Agora-style shared memory)
            "contribution_analysis" => self.tool_contribution_analysis(arguments),
            "contribution_add" => self.tool_contribution_add(arguments),
            "contribution_link" => self.tool_contribution_link(arguments),
            "contribution_verify" => self.tool_contribution_verify(arguments),
            "rules_list" => self.tool_rules_list(),
            "rules_get" => self.tool_rules_get(arguments),
            "rules_add" => self.tool_rules_add(arguments),
            _ => Err(anyhow::anyhow!("Unknown tool: {}", tool_name)),
        }
    }

    /// Handle resources/list request
    fn handle_resources_list(&self, request: JsonRpcRequest) -> JsonRpcResponse {
        let resources = vec![
            serde_json::json!({
                "uri": "barkcli://boards",
                "name": "Boards",
                "description": "List of all boards in the project",
                "mimeType": "application/json"
            }),
            serde_json::json!({
                "uri": "barkcli://agents",
                "name": "Agents",
                "description": "List of registered agents",
                "mimeType": "application/json"
            }),
        ];

        JsonRpcResponse {
            jsonrpc: "2.0".to_string(),
            id: request.id,
            result: Some(serde_json::json!({
                "resources": resources
            })),
            error: None,
        }
    }

    /// Handle resources/read request
    fn handle_resources_read(&self, request: JsonRpcRequest) -> JsonRpcResponse {
        let uri = request.params.get("uri")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        let result = match uri {
            "barkcli://boards" => {
                let boards = list_board_files().unwrap_or_default();
                serde_json::json!({ "boards": boards })
            }
            "barkcli://agents" => {
                let registry = self.load_agent_registry().unwrap_or_default();
                serde_json::json!({ "agents": registry.agents })
            }
            _ => {
                return JsonRpcResponse {
                    jsonrpc: "2.0".to_string(),
                    id: request.id,
                    result: None,
                    error: Some(JsonRpcError::new(-32602, format!("Resource not found: {}", uri))),
                };
            }
        };

        JsonRpcResponse {
            jsonrpc: "2.0".to_string(),
            id: request.id,
            result: Some(serde_json::json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": serde_json::to_string_pretty(&result).unwrap_or_default()
                }]
            })),
            error: None,
        }
    }

    // ── Tool Implementations ──

    fn resolve_board(&self, args: &Value) -> Result<String> {
        if let Some(name) = args.get("board").and_then(|v| v.as_str()) {
            let valid = crate::util::path::validate_resource_id(name)?;
            return Ok(valid.to_string());
        }
        if let Some(name) = &self.board_name {
            let valid = crate::util::path::validate_resource_id(name)?;
            return Ok(valid.to_string());
        }
        // Respect config default_board like the CLI does (not just first file).
        if let Ok(Some(name)) = crate::commands::boards::default_board_name() {
            return Ok(name);
        }
        let boards = list_board_files()?;
        boards.first().cloned().ok_or_else(|| anyhow::anyhow!("No boards found"))
    }

    fn tool_board_list(&self) -> Result<Value> {
        let boards = list_board_files()?;
        Ok(serde_json::json!({ "boards": boards }))
    }

    fn tool_board_get(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let board = read_board(&board_name)?;
        Ok(serde_json::json!({
            "name": board_name,
            "title": board.title,
            "description": board.description,
            "columns": board.columns,
            "card_count": board.cards.len()
        }))
    }

    fn tool_board_create(&self, args: Value) -> Result<Value> {
        let name = args.get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Board name required"))?;
        
        let columns: Vec<Column> = args.get("columns")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .enumerate()
                    .map(|(i, col)| Column::new(
                        col.as_str().unwrap_or(&format!("col-{}", i)).to_string(),
                        col.as_str().unwrap_or(&format!("Column {}", i)).to_string(),
                    ))
                    .collect()
            })
            .unwrap_or_else(|| {
                vec![
                    Column::new("todo", "Todo"),
                    Column::new("doing", "Doing"),
                    Column::new("review", "Review"),
                    Column::new("done", "Done"),
                ]
            });

        let board = Board {
            title: name.to_string(),
            description: None,
            columns,
            cards: Vec::new(),
        };

        write_board(name, &board)?;
        Ok(serde_json::json!({ "created": true, "name": name }))
    }

    fn tool_card_list(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let board = read_board(&board_name)?;
        
        let mut cards: Vec<&Card> = board.cards.iter().collect();

        // Apply filters
        if let Some(column) = args.get("column").and_then(|v| v.as_str()) {
            cards.retain(|c| c.column == column);
        }
        if let Some(priority) = args.get("priority").and_then(|v| v.as_str()) {
            cards.retain(|c| c.priority == priority);
        }
        if let Some(label) = args.get("label").and_then(|v| v.as_str()) {
            cards.retain(|c| c.labels.contains(&label.to_string()));
        }

        let card_summaries: Vec<Value> = cards.iter().map(|c| {
            serde_json::json!({
                "id": c.id,
                "title": c.title,
                "column": c.column,
                "priority": c.priority,
                "labels": c.labels,
                "effort": c.effort,
                "due_date": c.due_date
            })
        }).collect();

        Ok(serde_json::json!({ "cards": card_summaries }))
    }

    fn tool_card_get(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let card_id = args.get("card_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("card_id required"))?;
        
        let board = read_board(&board_name)?;
        let card = board.cards.iter()
            .find(|c| c.id == card_id)
            .ok_or_else(|| anyhow::anyhow!("Card not found: {}", card_id))?;

        Ok(serde_json::json!({
            "id": card.id,
            "title": card.title,
            "description": card.description,
            "column": card.column,
            "priority": card.priority,
            "labels": card.labels,
            "assignee": card.assignee,
            "effort": card.effort,
            "area": card.area,
            "due_date": card.due_date,
            "remind_at": card.remind_at,
            "acceptance_criteria": card.acceptance_criteria,
            "links": card.links,
            "checklist": card.checklist,
            "comments": card.comments,
            "created_at": card.created_at,
            "updated_at": card.updated_at
        }))
    }

    fn tool_card_create(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let title = args.get("title")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("title required"))?;
        
        let mut board = read_board(&board_name)?;
        
        let column = args.get("column")
            .and_then(|v| v.as_str())
            .unwrap_or("todo")
            .to_string();
        
        let priority = args.get("priority")
            .and_then(|v| v.as_str())
            .unwrap_or("medium")
            .to_string();
        
        let labels: Vec<String> = args.get("labels")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();
        
        let effort = args.get("effort").and_then(|v| v.as_u64()).map(|e| e as u32);
        
        let acceptance_criteria: Vec<String> = args.get("acceptance_criteria")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();

        let description = args.get("description")
            .and_then(|v| v.as_str())
            .map(String::from);

        let card_id = crate::util::slug::to_slug(title);
        let mut card = Card::new(card_id, title, &column);
        card.priority = priority;
        card.labels = labels;
        card.effort = effort;
        card.acceptance_criteria = acceptance_criteria;
        card.description = description;

        board.cards.push(card.clone());
        write_board(&board_name, &board)?;

        Ok(serde_json::json!({
            "created": true,
            "card": {
                "id": card.id,
                "title": card.title,
                "column": card.column
            }
        }))
    }

    fn tool_card_update(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let card_id = args.get("card_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("card_id required"))?;
        
        let mut board = read_board(&board_name)?;
        let card = board.cards.iter_mut()
            .find(|c| c.id == card_id)
            .ok_or_else(|| anyhow::anyhow!("Card not found: {}", card_id))?;

        if let Some(title) = args.get("title").and_then(|v| v.as_str()) {
            card.title = title.to_string();
        }
        if let Some(description) = args.get("description").and_then(|v| v.as_str()) {
            card.description = Some(description.to_string());
        }
        if let Some(priority) = args.get("priority").and_then(|v| v.as_str()) {
            card.priority = priority.to_string();
        }
        if let Some(labels) = args.get("labels").and_then(|v| v.as_array()) {
            card.labels = labels.iter().filter_map(|v| v.as_str().map(String::from)).collect();
        }
        if let Some(effort) = args.get("effort").and_then(|v| v.as_u64()) {
            card.effort = Some(effort as u32);
        }
        if let Some(ac) = args.get("acceptance_criteria").and_then(|v| v.as_array()) {
            card.acceptance_criteria = ac.iter().filter_map(|v| v.as_str().map(String::from)).collect();
        }

        card.touch();
        write_board(&board_name, &board)?;

        Ok(serde_json::json!({ "updated": true }))
    }

    fn tool_card_move(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let card_id = args.get("card_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("card_id required"))?;
        let column = args.get("column")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("column required"))?;
        
        let mut board = read_board(&board_name)?;
        let card = board.cards.iter_mut()
            .find(|c| c.id == card_id)
            .ok_or_else(|| anyhow::anyhow!("Card not found: {}", card_id))?;

        card.column = column.to_string();
        card.touch();
        write_board(&board_name, &board)?;

        Ok(serde_json::json!({ "moved": true, "column": column }))
    }

    fn tool_card_comment(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let card_id = args.get("card_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("card_id required"))?;
        let author = args.get("author")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("author required"))?;
        let text = args.get("text")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("text required"))?;
        
        let mut board = read_board(&board_name)?;
        let card = board.cards.iter_mut()
            .find(|c| c.id == card_id)
            .ok_or_else(|| anyhow::anyhow!("Card not found: {}", card_id))?;

        card.comments.push(crate::models::card::Comment {
            author: author.to_string(),
            text: text.to_string(),
            at: chrono::Utc::now(),
        });
        card.touch();
        write_board(&board_name, &board)?;

        Ok(serde_json::json!({ "commented": true }))
    }

    fn tool_task_list(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let tasks_path = crate::storage::board_dir::find_board_dir()?
            .join("tasks")
            .join(format!("{}.json", board_name));

        let queue = if tasks_path.exists() {
            TaskQueue::load(&tasks_path)?
        } else {
            TaskQueue::new()
        };

        let mut tasks = queue.tasks;

        // Apply filters
        if let Some(status_str) = args.get("status").and_then(|v| v.as_str()) {
            if let Ok(status) = serde_json::from_str::<TaskStatus>(&format!("\"{}\"", status_str)) {
                tasks.retain(|t| t.status == status);
            }
        }
        if let Some(agent_id) = args.get("agent_id").and_then(|v| v.as_str()) {
            tasks.retain(|t| t.assigned_agent.as_deref() == Some(agent_id));
        }

        Ok(serde_json::json!({ "tasks": tasks }))
    }

    fn tool_task_get(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let task_id = args.get("task_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("task_id required"))?;
        
        let tasks_path = crate::storage::board_dir::find_board_dir()?
            .join("tasks")
            .join(format!("{}.json", board_name));

        let queue = TaskQueue::load(&tasks_path)?;
        let task = queue.get(task_id)
            .ok_or_else(|| anyhow::anyhow!("Task not found: {}", task_id))?;

        Ok(serde_json::json!(task))
    }

    fn tool_task_create(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let card_id = args.get("card_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("card_id required"))?;
        let title = args.get("title")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("title required"))?;
        
        let tasks_dir = crate::storage::board_dir::find_board_dir()?.join("tasks");
        std::fs::create_dir_all(&tasks_dir)?;
        let tasks_path = tasks_dir.join(format!("{}.json", board_name));

        let mut queue = if tasks_path.exists() {
            TaskQueue::load(&tasks_path)?
        } else {
            TaskQueue::new()
        };

        let description = args.get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        
        let priority = args.get("priority")
            .and_then(|v| v.as_str())
            .unwrap_or("medium")
            .to_string();
        
        let acceptance_criteria: Vec<String> = args.get("acceptance_criteria")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();

        let task = crate::agent::queue::create_task(
            card_id,
            title,
            &description,
            acceptance_criteria,
            crate::agent::queue::populate_context_files(card_id, &board_name),
            &priority,
        );

        queue.add(task.clone());
        queue.save(&tasks_path)?;

        Ok(serde_json::json!({
            "created": true,
            "task": {
                "id": task.id,
                "title": task.title,
                "status": task.status
            }
        }))
    }

    fn tool_task_claim(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let task_id = args.get("task_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("task_id required"))?;
        let agent_id = args.get("agent_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("agent_id required"))?;
        let session_id = args.get("session_id").and_then(|v| v.as_str());
        let lease_minutes = args.get("lease_minutes").and_then(|v| v.as_i64()).unwrap_or(30);

        let tasks_path = crate::storage::board_dir::find_board_dir()?
            .join("tasks")
            .join(format!("{}.json", board_name));

        let mut queue = TaskQueue::load(&tasks_path)?;
        queue.claim(task_id, agent_id, session_id, lease_minutes)?;
        queue.save(&tasks_path)?;

        // Mirror barkcli-server claim_task_handler: reflect the assignment
        // on the agent so Agents UI + sidebar badge stay coherent.
        // Best-effort: claiming with an unregistered agent id still succeeds.
        if let Ok(mut registry) = self.load_agent_registry() {
            if let Some(agent) = registry.get_mut(agent_id) {
                agent.start_task(task_id);
                let _ = self.save_agent_registry(&registry);
            }
        }

        Ok(serde_json::json!({ "claimed": true }))
    }

    fn tool_task_complete(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let task_id = args.get("task_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("task_id required"))?;
        
        let tasks_path = crate::storage::board_dir::find_board_dir()?
            .join("tasks")
            .join(format!("{}.json", board_name));

        // The test gate decides before a task can be marked done.
        let gate_path = args
            .get("path")
            .and_then(|v| v.as_str())
            .map(std::path::PathBuf::from)
            .map(Ok)
            .unwrap_or_else(crate::storage::board_dir::find_project_root)?;
        let verdict = crate::agent::gate::completion_gate(&gate_path, args.get("command").and_then(|v| v.as_str()))?;

        let mut queue = TaskQueue::load(&tasks_path)?;
        queue.complete(task_id)?;
        queue.save(&tasks_path)?;

        // Mirror barkcli-server complete_task_handler: drop the task from
        // the assignee's active list (best-effort).
        if let Some(task) = queue.get(task_id) {
            if let Some(agent_id) = task.assigned_agent.clone() {
                if let Ok(mut registry) = self.load_agent_registry() {
                    if let Some(agent) = registry.get_mut(&agent_id) {
                        agent.complete_task(task_id, 0);
                        let _ = self.save_agent_registry(&registry);
                    }
                }
            }
        }

        Ok(serde_json::json!({
            "completed": true,
            "gate": if verdict.passed { "passed" } else { "unverified (no tests detected)" },
            "summary": verdict.summary,
        }))
    }

    fn tool_task_fail(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let task_id = args.get("task_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("task_id required"))?;
        
        let tasks_path = crate::storage::board_dir::find_board_dir()?
            .join("tasks")
            .join(format!("{}.json", board_name));

        let mut queue = TaskQueue::load(&tasks_path)?;
        queue.fail(task_id)?;
        queue.save(&tasks_path)?;

        // Mirror barkcli-server fail_task_handler (best-effort).
        if let Some(task) = queue.get(task_id) {
            if let Some(agent_id) = task.assigned_agent.clone() {
                if let Ok(mut registry) = self.load_agent_registry() {
                    if let Some(agent) = registry.get_mut(&agent_id) {
                        agent.fail_task(task_id);
                        let _ = self.save_agent_registry(&registry);
                    }
                }
            }
        }

        Ok(serde_json::json!({ "failed": true }))
    }

    fn load_agent_registry(&self) -> Result<AgentRegistry> {
        let agents_path = crate::storage::board_dir::find_board_dir()?
            .join("agents")
            .join("registry.json");
        
        if agents_path.exists() {
            AgentRegistry::load(&agents_path)
        } else {
            Ok(AgentRegistry::new())
        }
    }

    fn save_agent_registry(&self, registry: &AgentRegistry) -> Result<()> {
        let agents_dir = crate::storage::board_dir::find_board_dir()?.join("agents");
        std::fs::create_dir_all(&agents_dir)?;
        let registry_path = agents_dir.join("registry.json");
        registry.save(&registry_path)?;
        Ok(())
    }

    fn tool_agent_register(&mut self, args: Value) -> Result<Value> {
        let agent_id = args.get("agent_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("agent_id required"))?;
        let name = args.get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("name required"))?;
        let role_str = args.get("role")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("role required"))?;
        
        let role = AgentRole::from_str(role_str)
            .ok_or_else(|| anyhow::anyhow!("Invalid role: {}", role_str))?;

        let mut registry = self.load_agent_registry()?;
        let agent = AgentIdentity::new(agent_id, name, role);
        registry.register(agent.clone());
        self.save_agent_registry(&registry)?;

        self.agent_id = Some(agent_id.to_string());

        Ok(serde_json::json!({
            "registered": true,
            "agent": {
                "id": agent.id,
                "name": agent.name,
                "role": agent.role
            }
        }))
    }

    fn tool_agent_status(&self, args: Value) -> Result<Value> {
        let agent_id = args.get("agent_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("agent_id required"))?;
        
        let registry = self.load_agent_registry()?;
        let agent = registry.get(agent_id)
            .ok_or_else(|| anyhow::anyhow!("Agent not found: {}", agent_id))?;

        Ok(serde_json::json!({
            "agent": {
                "id": agent.id,
                "name": agent.name,
                "role": agent.role,
                "status": agent.status,
                "active_tasks": agent.active_tasks.len(),
                "completed_tasks": agent.completed_tasks.len(),
                "failed_tasks": agent.failed_tasks.len(),
                "success_rate": agent.success_rate()
            }
        }))
    }

    fn tool_agent_list(&self) -> Result<Value> {
        let registry = self.load_agent_registry()?;
        Ok(serde_json::json!({
            "agents": registry.agents
        }))
    }

    fn tool_context_scan(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let board = read_board(&board_name)?;
        
        // Build symbol index
        let root = crate::storage::board_dir::find_project_root()?;
        let index = SymbolIndex::build(&root);
        
        // Match cards to files
        let mut context = crate::models::BoardContext::new();
        
        for card in &board.cards {
            let matches = index.match_title(&card.title, 1, 10);
            let card_ctx = context.card_mut(&card.id);
            
            for m in matches {
                card_ctx.files.push(crate::models::FileRef {
                    path: m.path,
                    symbols: m.matched_symbols,
                    source: "scan".to_string(),
                    last_commit: None,
                    status: "unknown".to_string(),
                });
            }
        }
        
        context.rebuild_index();
        
        // Save context
        let context_path = crate::storage::context::context_path(&board_name)?;
        if let Some(parent) = context_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(&context)?;
        std::fs::write(&context_path, json)?;

        Ok(serde_json::json!({
            "scanned": true,
            "cards_with_context": context.cards.len(),
            "files_indexed": index.files.len()
        }))
    }

    fn tool_context_get(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let card_id = args.get("card_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("card_id required"))?;
        
        let context = read_context(&board_name)?;
        let card_ctx = context.cards.get(card_id);

        match card_ctx {
            Some(ctx) => Ok(serde_json::json!({
                "card_id": card_id,
                "files": ctx.files,
                "sessions": ctx.sessions,
                "ai": ctx.ai,
                "call_graph": ctx.call_graph,
                "test_coverage": ctx.test_coverage,
                "complexity": ctx.complexity,
                "dependencies": ctx.dependencies,
                "risk_score": ctx.risk_score
            })),
            None => Ok(serde_json::json!({
                "card_id": card_id,
                "files": [],
                "sessions": []
            }))
        }
    }

    fn tool_context_file_get(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;

        // Auto-generate on first call so agents start warm even if the CLI
        // digest was never run in this repo.
        if crate::context_file::project_root()
            .map(|root| !crate::context_file::file_path(&root).exists())
            .unwrap_or(false)
        {
            let opts = crate::context_file::DigestOpts { quiet: true, ..Default::default() };
            let _ = crate::context_file::digest::run_digest_core(&board_name, &opts);
        }

        let root = crate::context_file::project_root()?;
        let path = crate::context_file::file_path(&root);
        if !path.exists() {
            return Ok(serde_json::json!({
                "error": "no context file and could not generate one",
                "hint": "run `barkcli context prime` in this repo"
            }));
        }
        let content = std::fs::read_to_string(&path)?;
        let parsed = crate::context_file::parse(&content);

        let section = args.get("section").and_then(|v| v.as_str());
        let text = match section {
            None => content,
            Some(want) => {
                let block = parsed
                    .blocks
                    .iter()
                    .find(|b| b.meta.id == want || b.heading.contains(want));
                match block {
                    Some(b) => b.render(),
                    None => {
                        let known: Vec<&str> = parsed.blocks.iter().map(|b| b.meta.id.as_str()).collect();
                        return Ok(serde_json::json!({
                            "error": format!("no section '{}'", want),
                            "sections": known
                        }));
                    }
                }
            }
        };
        let staleness: serde_json::Map<String, Value> = parsed
            .blocks
            .iter()
            .filter(|b| !b.meta.manual)
            .map(|b| (b.meta.id.clone(), serde_json::json!(b.meta.staleness)))
            .collect();
        Ok(serde_json::json!({
            "file": path.display().to_string(),
            "board": board_name,
            "content": text,
            "staleness": staleness,
            "read_me_first": "project_context.md is auto-maintained and verified; trust it before scanning the repo."
        }))
    }

    fn tool_context_digest(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let polish = args.get("polish").and_then(|v| v.as_bool()).unwrap_or(false);
        let opts = crate::context_file::DigestOpts { quiet: true, polish, ..Default::default() };
        let report = crate::context_file::digest::run_digest_core(&board_name, &opts)?;
        Ok(serde_json::json!({
            "regenerated": true,
            "unchanged": report.unchanged,
            "board": board_name,
            "tokens": report.total_tokens,
            "rewritten": report.rewritten,
            "flagged_stale": report.flagged_stale.iter().map(|(id, s)| format!("{} ({:.2})", id, s)).collect::<Vec<_>>()
        }))
    }

    fn tool_code_search(&self, args: Value) -> Result<Value> {
        let query = args.get("query")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("query required"))?;
        let limit = args.get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(10) as usize;
        
        let root = crate::storage::board_dir::find_project_root()?;
        let index = SymbolIndex::build(&root);
        let results = index.search(query, limit);

        Ok(serde_json::json!({
            "query": query,
            "results": results
        }))
    }

    fn tool_callgraph_get(&self, args: Value) -> Result<Value> {
        let file = args.get("file")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("file required"))?;
        
        let root = crate::storage::board_dir::find_project_root()?;
        let index = SymbolIndex::build(&root);
        
        // Build call graph from index
        let files: Vec<(String, Vec<String>, Vec<String>)> = index.files.iter()
            .map(|f| (f.path.clone(), f.symbols.clone(), Vec::new()))
            .collect();
        
        let call_graph = CallGraph::build(&files);
        let summary = call_graph.summary_for_file(file);

        Ok(serde_json::json!({
            "file": file,
            "summary": summary,
            "total_edges": call_graph.edges.len()
        }))
    }

    fn tool_metrics_get(&self, args: Value) -> Result<Value> {
        let file = args.get("file")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("file required"))?;
        
        let root = crate::storage::board_dir::find_project_root()?;
        metrics_get_in_root(&root, file)
    }

    fn tool_sprint_list(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let sprints = crate::storage::sprints::read_sprints(&board_name)?;
        Ok(serde_json::json!({ "sprints": sprints }))
    }

    fn tool_sprint_start(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let name = args.get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("sprint name required"))?;
        let end_date = args.get("end_date").and_then(|v| v.as_str());
        
        let mut sprints = crate::storage::sprints::read_sprints(&board_name)?;
        
        let sprint = crate::models::Sprint {
            name: name.to_string(),
            start: Some(chrono::Utc::now().format("%Y-%m-%d").to_string()),
            end: end_date.map(String::from),
            created_at: chrono::Utc::now(),
        };
        
        sprints.push(sprint);
        crate::storage::sprints::write_sprints(&board_name, &sprints)?;

        Ok(serde_json::json!({
            "started": true,
            "sprint": name
        }))
    }

    fn tool_sprint_end(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let name = args.get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("current");
        
        let mut sprints = crate::storage::sprints::read_sprints(&board_name)?;
        
        // Find and remove the sprint
        if let Some(pos) = sprints.iter().position(|s| s.name == name) {
            sprints.remove(pos);
            crate::storage::sprints::write_sprints(&board_name, &sprints)?;
            Ok(serde_json::json!({ "ended": true, "sprint": name }))
        } else {
            Err(anyhow::anyhow!("Sprint not found: {}", name))
        }
    }

    fn tool_orchestrate_next(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let tasks_path = crate::storage::board_dir::find_board_dir()?
            .join("tasks")
            .join(format!("{}.json", board_name));

        let queue = if tasks_path.exists() {
            TaskQueue::load(&tasks_path)?
        } else {
            TaskQueue::new()
        };

        let task = queue.next_pending().cloned();
        Ok(serde_json::json!({ "task": task }))
    }

    fn tool_orchestrate_cycle(&mut self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let role_str = args.get("role")
            .and_then(|v| v.as_str())
            .unwrap_or("scrum-master");
        
        let role = AgentRole::from_str(role_str)
            .ok_or_else(|| anyhow::anyhow!("Invalid role: {}", role_str))?;

        let board = read_board(&board_name)?;
        let mut engine = crate::agent::OrchestrationEngine::new(&board_name, role, board)?;
        let result = engine.run_cycle()?;

        Ok(serde_json::json!({
            "cycle": result.cycle_number,
            "tasks_created": result.tasks_created,
            "tasks_dispatched": result.tasks_dispatched,
            "tasks_completed": result.tasks_completed,
            "tasks_failed": result.tasks_failed,
            "insights": result.insights
        }))
    }

    fn tool_memory_add(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let content = args.get("content")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("content required"))?;

        let tier_str = args.get("tier").and_then(|v| v.as_str()).unwrap_or("short");
        let tier = match tier_str {
            "working" => crate::memory::MemoryTier::Working,
            "short" => crate::memory::MemoryTier::ShortTerm,
            "long" => crate::memory::MemoryTier::LongTerm,
            "external" => crate::memory::MemoryTier::External,
            _ => crate::memory::MemoryTier::ShortTerm,
        };

        let tags: Vec<String> = args.get("tags")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();

        let source = args.get("source").and_then(|v| v.as_str()).map(String::from);

        let mut store = crate::memory::MemoryStore::open(&board_name)?;
        let mut entry = crate::memory::MemoryEntry::new(content, tier);
        entry.tags = tags;
        entry.source = source;
        store.add(entry.clone());
        store.save()?;

        Ok(serde_json::json!({
            "id": entry.id,
            "tier": tier_str,
            "content": content
        }))
    }

    fn tool_memory_search(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let query = args.get("query")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("query required"))?;
        let top = args.get("top").and_then(|v| v.as_u64()).unwrap_or(5) as usize;

        let mut store = crate::memory::MemoryStore::open(&board_name)?;
        let results = store.search_touch(query, top);
        let _ = store.save();

        let items: Vec<Value> = results.iter().map(|e| {
            serde_json::json!({
                "id": e.id,
                "content": e.content,
                "tier": e.tier.display_name(),
                "tags": e.tags,
                "source": e.source,
                "created_at": e.created_at.to_rfc3339(),
            })
        }).collect();

        Ok(serde_json::json!({
            "count": items.len(),
            "results": items
        }))
    }

    fn tool_memory_list(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20) as usize;

        let store = crate::memory::MemoryStore::open(&board_name)?;
        let entries = match args.get("tier").and_then(|v| v.as_str()) {
            Some("working") | Some("Working") => store.by_tier(crate::memory::MemoryTier::Working),
            Some("short_term") | Some("short-term") | Some("shortTerm") => {
                store.by_tier(crate::memory::MemoryTier::ShortTerm)
            }
            Some("long_term") | Some("long-term") | Some("longTerm") => {
                store.by_tier(crate::memory::MemoryTier::LongTerm)
            }
            Some("external") | Some("External") => store.by_tier(crate::memory::MemoryTier::External),
            _ => store.recent(limit),
        };

        let items: Vec<Value> = entries.iter().map(|e| {
            serde_json::json!({
                "id": e.id,
                "content": e.content,
                "tier": e.tier.display_name(),
                "tags": e.tags,
                "created_at": e.created_at.to_rfc3339(),
            })
        }).collect();

        Ok(serde_json::json!({
            "count": items.len(),
            "total": store.len(),
            "memories": items
        }))
    }

    fn tool_memory_brief(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(10) as usize;

        let store = crate::memory::MemoryStore::open(&board_name)?;
        let entries = store.brief(limit);

        let items: Vec<Value> = entries.iter().map(|e| {
            serde_json::json!({
                "id": e.id,
                "content": e.content,
                "tier": e.tier.display_name(),
                "tags": e.tags,
                "source": e.source,
                "importance": e.importance,
                "access_count": e.access_count,
                "created_at": e.created_at.to_rfc3339(),
            })
        }).collect();

        Ok(serde_json::json!({
            "count": items.len(),
            "memories": items
        }))
    }

    fn tool_brain_graph(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let graph = crate::brain::graph::BrainGraph::load(&board_name)?;
        Ok(serde_json::json!({
            "nodes": graph.nodes,
            "edges": graph.edges,
        }))
    }

    fn tool_brain_neighbors(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let node_id = args
            .get("node_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("node_id required"))?;
        let graph = crate::brain::graph::BrainGraph::load(&board_name)?;
        let neighbors = graph.neighbors(node_id);
        Ok(serde_json::json!({
            "node_id": node_id,
            "count": neighbors.len(),
            "neighbors": neighbors,
        }))
    }

    fn tool_agent_heartbeat(&self, args: Value) -> Result<Value> {
        let agent_id = args.get("agent_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("agent_id required"))?;

        let agents_path = crate::storage::board_dir::find_board_dir()?
            .join("agents")
            .join("registry.json");

        let mut registry = if agents_path.exists() {
            AgentRegistry::load(&agents_path)?
        } else {
            AgentRegistry::new()
        };

        let found = registry.get_mut(agent_id).is_some();
        if found {
            if let Some(agent) = registry.get_mut(agent_id) {
                agent.heartbeat();
            }
            registry.save(&agents_path)?;
            let agent = registry.get(agent_id).unwrap();
            Ok(serde_json::json!({
                "ok": true,
                "agent_id": agent_id,
                "last_heartbeat": agent.last_heartbeat.map(|t| t.to_rfc3339()),
            }))
        } else {
            Err(anyhow::anyhow!("Agent '{}' not found", agent_id))
        }
    }

    fn tool_mind_snapshot(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let snap = crate::mind::snapshot::build(&board_name)?;
        Ok(serde_json::to_value(&snap)?)
    }

    fn tool_overview(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let snap = crate::mind::snapshot::build(&board_name)?;
        let digest = crate::mind::digest::render(&snap);
        Ok(serde_json::json!({"board": board_name, "digest": digest, "snapshot": snap}))
    }

    fn tool_skill_list(&self, _args: Value) -> Result<Value> {
        let reg = crate::skills::SkillRegistry::load_all(None)?;
        let skills: Vec<Value> = reg
            .skills
            .iter()
            .map(|s| {
                serde_json::json!({
                    "id": s.id,
                    "name": s.name,
                    "description": s.description,
                    "triggers": s.triggers,
                    "source": s.source.to_string()
                })
            })
            .collect();
        Ok(serde_json::json!({"skills": skills}))
    }

    fn tool_skill_get(&self, args: Value) -> Result<Value> {
        let id = args
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("id required"))?;
        let reg = crate::skills::SkillRegistry::load_all(None)?;
        let s = reg
            .get(id)
            .ok_or_else(|| anyhow::anyhow!("skill '{}' not found", id))?;
        Ok(serde_json::json!({
            "id": s.id,
            "name": s.name,
            "description": s.description,
            "triggers": s.triggers,
            "source": s.source.to_string(),
            "content": s.content
        }))
    }

    fn tool_intake(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let text = args
            .get("text")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("text required"))?;
        let force_bug = args.get("bug").and_then(|v| v.as_bool()).unwrap_or(false);
        let force_feature = args.get("feature").and_then(|v| v.as_bool()).unwrap_or(false);

        // Reuse heuristic path directly (offline) — avoid LLM for MCP speed
        // We still try intake logic: create card via storage
        // Simplified: create card directly with heuristic classification
        let lower = text.to_lowercase();
        let card_type = if force_bug {
            "bug"
        } else if force_feature {
            "feature"
        } else if lower.contains("crash") || lower.contains("error") || lower.contains("bug") {
            "bug"
        } else {
            "feature"
        };

        let mut board = read_board(&board_name)?;
        let card_id = crate::util::slug::to_slug(text);
        let mut card = crate::models::card::Card::new(&card_id, text, "todo");
        card.description = Some(text.to_string());
        card.labels = vec![card_type.to_string()];
        // Set spec_id
        let spec_id = card_id.clone();
        card.spec_id = Some(spec_id.clone());
        board.cards.push(card.clone());
        write_board(&board_name, &board)?;

        // Create spec
        let mut specs = crate::storage::specs::read_specs(&board_name).unwrap_or_default();
        let spec = crate::models::spec::Spec {
            id: spec_id.clone(),
            title: format!("{}: {}", card_type, text),
            description: Some(text.to_string()),
            status: crate::models::spec::SpecStatus::Draft,
            priority: "medium".into(),
            tags: vec![],
            requirements: vec![crate::models::spec::Requirement {
                id: "req-1".into(),
                title: text.to_string(),
                description: None,
                status: crate::models::spec::RequirementStatus::Pending,
                acceptance_criteria: vec!["AC via intake mcp".into()],
                linked_code: vec![],
                linked_tests: vec![],
                linked_tasks: vec![card_id.clone()],
                stale: false,
                stale_reason: None,
                updated_at: chrono::Utc::now(),
            }],
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
        };
        specs.push(spec);
        crate::storage::specs::write_specs(&board_name, &specs).ok();

        Ok(serde_json::json!({
            "card_id": card_id,
            "title": text,
            "board": board_name,
            "spec_id": spec_id,
            "type": card_type
        }))
    }

    // ── Fleet: prime / ready / packet / notes / states / handoff / verify ──

    fn tasks_path_for(&self, board_name: &str) -> Result<std::path::PathBuf> {
        Ok(crate::storage::board_dir::find_board_dir()?
            .join("tasks")
            .join(format!("{}.json", board_name)))
    }

    fn load_queue_for(&self, board_name: &str) -> Result<TaskQueue> {
        let path = self.tasks_path_for(board_name)?;
        if path.exists() {
            TaskQueue::load(&path)
        } else {
            Ok(TaskQueue::new())
        }
    }

    fn tool_prime(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let text = crate::commands::prime::prime_text(&board_name)?;
        Ok(serde_json::json!({ "board": board_name, "prime": text }))
    }

    fn tool_ready(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let role = match args.get("role").and_then(|v| v.as_str()) {
            Some("product-owner") | Some("po") => AgentRole::ProductOwner,
            Some("tech-lead") | Some("techlead") | Some("dev") => AgentRole::TechLead,
            Some("project-manager") | Some("pm") => AgentRole::ProjectManager,
            _ => AgentRole::ScrumMaster,
        };
        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(10) as usize;
        let queue = self.load_queue_for(&board_name)?;
        let registry = self.load_agent_registry().unwrap_or_default();
        let items = crate::agent::dispatch_scores(&queue, &registry, &role);
        let out: Vec<Value> = items
            .into_iter()
            .take(limit)
            .map(|i| serde_json::json!(i))
            .collect();
        Ok(serde_json::json!({ "ready": out }))
    }

    fn tool_packet_get(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let task_id = args
            .get("task_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("task_id required"))?;
        let queue = self.load_queue_for(&board_name)?;
        let task = queue
            .get(task_id)
            .ok_or_else(|| anyhow::anyhow!("task '{}' not found", task_id))?;

        let skills = crate::agent::skills_for_task(task);
        let overlap = crate::agent::overlap(&queue, &task.id);
        let siblings: Vec<Value> = queue
            .for_card(&task.card_id)
            .into_iter()
            .filter(|t| t.id != task.id)
            .take(5)
            .map(|t| serde_json::json!({"id": t.id, "title": t.title, "status": t.status}))
            .collect();
        let memories: Vec<Value> = crate::memory::MemoryStore::open(&board_name)
            .map(|s| {
                s.search(&task.title, 3)
                    .into_iter()
                    .map(|e| serde_json::json!({"id": e.id, "content": e.content}))
                    .collect()
            })
            .unwrap_or_default();
        let verify_steps: Vec<Value> = crate::agent::verify::load_profile()
            .map(|p| {
                p.steps
                    .into_iter()
                    .map(|s| serde_json::json!({"name": s.name, "cmd": s.cmd}))
                    .collect()
            })
            .unwrap_or_default();

        Ok(serde_json::json!({
            "task": task,
            "skills_md": skills,
            "overlap": overlap,
            "siblings": siblings,
            "memories": memories,
            "verify_steps": verify_steps,
        }))
    }

    fn tool_progress_note(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let task_id = args.get("task_id").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("task_id required"))?;
        let author = args.get("author").and_then(|v| v.as_str()).unwrap_or("agent");
        let text = args.get("text").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("text required"))?;
        let path = self.tasks_path_for(&board_name)?;
        let mut queue = TaskQueue::load(&path)?;
        queue.add_note(task_id, author, text)?;
        queue.save(&path)?;
        Ok(serde_json::json!({ "noted": true }))
    }

    fn tool_task_block(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let task_id = args.get("task_id").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("task_id required"))?;
        let author = args.get("author").and_then(|v| v.as_str()).unwrap_or("agent");
        let reason = args.get("reason").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("reason required"))?;
        let path = self.tasks_path_for(&board_name)?;
        let mut queue = TaskQueue::load(&path)?;
        queue.block(task_id, author, reason)?;
        queue.save(&path)?;
        Ok(serde_json::json!({ "blocked": true }))
    }

    fn tool_task_unblock(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let task_id = args.get("task_id").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("task_id required"))?;
        let path = self.tasks_path_for(&board_name)?;
        let mut queue = TaskQueue::load(&path)?;
        queue.unblock(task_id)?;
        queue.save(&path)?;
        Ok(serde_json::json!({ "unblocked": true }))
    }

    fn tool_task_heartbeat(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let task_id = args.get("task_id").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("task_id required"))?;
        let agent_id = args.get("agent_id").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("agent_id required"))?;
        let lease_minutes = args.get("lease_minutes").and_then(|v| v.as_i64()).unwrap_or(30);
        let path = self.tasks_path_for(&board_name)?;
        let mut queue = TaskQueue::load(&path)?;
        queue.heartbeat(task_id, agent_id, lease_minutes)?;
        queue.save(&path)?;
        Ok(serde_json::json!({ "refreshed": true }))
    }

    fn tool_handoff(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let task_id = args.get("task_id").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("task_id required"))?;
        let text = crate::commands::handoff::handoff_text(&board_name, task_id)?;
        Ok(serde_json::json!({ "task_id": task_id, "handoff": text }))
    }

    fn tool_verify(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let cwd = if let Some(task_id) = args.get("task_id").and_then(|v| v.as_str()) {
            let queue = self.load_queue_for(&board_name)?;
            let task = queue.get(task_id).ok_or_else(|| anyhow::anyhow!("task '{}' not found", task_id))?;
            task.lease
                .as_ref()
                .and_then(|l| l.session_id.as_ref())
                .and_then(|sid| crate::agent::load_session(sid).ok())
                .and_then(|s| s.worktree_path.map(std::path::PathBuf::from))
                .filter(|p| p.exists())
                .unwrap_or(crate::storage::board_dir::find_project_root()?)
        } else {
            crate::storage::board_dir::find_project_root()?
        };
        let profile = crate::agent::verify::load_profile()?;
        let results = crate::agent::verify::run_profile(&profile, &cwd);
        let failed = results
            .iter()
            .filter(|r| (!r.success && !r.skipped) || r.zero_tests_ran)
            .count();
        Ok(serde_json::json!({
            "cwd": cwd.to_string_lossy(),
            "steps": results,
            "failed": failed,
        }))
    }

    // ── Trust layer: guard, receipts, review queue ──

    fn tool_milestone_list(&self, args: Value) -> Result<Value> {
        let board = self.resolve_board(&args)?;
        let milestones = crate::storage::milestones::read_milestones(&board)?;
        Ok(serde_json::json!({ "board": board, "milestones": milestones }))
    }
    fn tool_milestone_create(&self, args: Value) -> Result<Value> {
        let board = self.resolve_board(&args)?;
        let title = args.get("title").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("title required"))?;
        let mut m = crate::models::milestone::Milestone::new("", title);
        if let Some(d) = args.get("target_date").and_then(|v| v.as_str()) {
            m.target_date = Some(d.to_string());
        }
        if let Some(o) = args.get("sort_order").and_then(|v| v.as_i64()) {
            m.sort_order = o as i32;
        }
        crate::storage::milestones::upsert_milestone(&board, m)?;
        let milestones = crate::storage::milestones::read_milestones(&board)?;
        Ok(serde_json::json!({ "board": board, "milestones": milestones }))
    }
    fn tool_milestone_assign(&self, args: Value) -> Result<Value> {
        let board = self.resolve_board(&args)?;
        let milestone_id = args.get("milestone_id").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("milestone_id required"))?;
        let card_id = args.get("card_id").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("card_id required"))?;
        let remove = args.get("remove").and_then(|v| v.as_bool()).unwrap_or(false);
        let changed = crate::storage::milestones::assign_card(&board, milestone_id, card_id, !remove)?;
        Ok(serde_json::json!({ "board": board, "changed": changed }))
    }
    fn tool_milestone_ship(&self, args: Value) -> Result<Value> {
        let board = self.resolve_board(&args)?;
        let milestone_id = args.get("milestone_id").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("milestone_id required"))?;
        let mut m = crate::storage::milestones::get_milestone(&board, milestone_id)?.ok_or_else(|| anyhow::anyhow!("milestone not found"))?;
        m.status = crate::models::milestone::MilestoneStatus::Shipped;
        crate::storage::milestones::upsert_milestone(&board, m)?;
        Ok(serde_json::json!({ "board": board, "shipped": milestone_id }))
    }
    fn tool_milestone_roadmap(&self, args: Value) -> Result<Value> {
        let board = self.resolve_board(&args)?;
        let roadmap = crate::storage::milestones::roadmap(&board)?;
        Ok(serde_json::json!({ "board": board, "roadmap": roadmap }))
    }
    fn tool_merge_train_plan(&self, args: Value) -> Result<Value> {
        let board = self.resolve_board(&args)?;
        let _ = board;
        let store = crate::runtime::RuntimeStore::from_project()?;
        let mut runs = store.list_runs(None)?;
        if let Some(ids) = args.get("run_ids").and_then(|v| v.as_array()) {
            let wanted: Vec<String> = ids.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect();
            runs.retain(|r| wanted.contains(&r.id));
        } else {
            runs.retain(|r| r.gate.as_ref().map(|g| g.verified()).unwrap_or(false));
        }
        let root = crate::runtime::merge_train::project_root()?;
        let train = crate::runtime::merge_train::plan_train(&runs, None, &root)?;
        crate::runtime::merge_train::save_train(&train)?;
        Ok(serde_json::to_value(&train).unwrap_or(serde_json::json!({})))
    }
    fn tool_merge_train_run(&self, args: Value) -> Result<Value> {
        let board = self.resolve_board(&args)?;
        let train_id = args.get("train_id").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("train_id required"))?;
        let train = crate::runtime::merge_train::load_train(train_id)?;
        let service = crate::runtime::RunService::from_project(&board)?;
        let result = crate::runtime::merge_train::execute_train(train, |item| {
            service.merge(&item.run_id, true)?;
            Ok(())
        })?;
        Ok(serde_json::to_value(&result).unwrap_or(serde_json::json!({})))
    }
    fn tool_merge_train_status(&self, args: Value) -> Result<Value> {
        let train_id = args.get("train_id").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("train_id required"))?;
        let train = crate::runtime::merge_train::load_train(train_id)?;
        Ok(serde_json::to_value(&train).unwrap_or(serde_json::json!({})))
    }
    fn tool_gate_check(&self, args: Value) -> Result<Value> {
        let root = crate::storage::board_dir::find_project_root()?;
        let path_s = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
        let path = crate::repo::validate_workspace_dir(&root, path_s)?;
        let cmd = args.get("command").and_then(|v| v.as_str());
        let verdict = crate::agent::gate::check_worktree(&path, cmd)?;
        Ok(serde_json::to_value(&verdict).unwrap_or(serde_json::json!({})))
    }
    fn tool_worktree_list(&self, _args: Value) -> Result<Value> {
        let rows = crate::agent::worktree::lifecycle::list_with_health()?;
        Ok(serde_json::json!({ "worktrees": rows }))
    }
    fn tool_worktree_checkpoint(&self, args: Value) -> Result<Value> {
        let slug = args.get("slug").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("slug required"))?;
        let label = args.get("label").and_then(|v| v.as_str()).unwrap_or("auto");
        let r#ref = crate::agent::worktree::lifecycle::checkpoint(slug, label)?;
        Ok(serde_json::json!({ "slug": slug, "ref": r#ref }))
    }
    fn tool_agent_loop_tools(&self, _args: Value) -> Result<Value> {
        let registry = crate::agent::agent_loop::default_registry();
        Ok(serde_json::json!({ "tools": registry.describe() }))
    }
    fn tool_agent_loop_status(&self, args: Value) -> Result<Value> {
        let card_id = args.get("card_id").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("card_id required"))?;
        let events = crate::threads::read_events(card_id).unwrap_or_default();
        Ok(serde_json::json!({ "card_id": card_id, "event_count": events.len() }))
    }
    fn tool_health(&self, _args: Value) -> Result<Value> {
        let report = crate::commands::health::health()?;
        Ok(serde_json::to_value(&report).unwrap_or(serde_json::json!({})))
    }
    fn tool_graph_search_entity(&self, args: Value) -> Result<Value> {
        let root = crate::storage::board_dir::find_project_root()?;
        let query = args.get("query").and_then(Value::as_str).unwrap_or("");
        let graph = barkcli_graph::CodeGraph::open(&root)?;
        Ok(serde_json::to_value(graph.search(query, 20)?)?)
    }

    fn tool_graph_traverse_deps(&self, args: Value) -> Result<Value> {
        let root = crate::storage::board_dir::find_project_root()?;
        let id = args.get("id").and_then(Value::as_str).unwrap_or("");
        let hops = args.get("hops").and_then(Value::as_u64).unwrap_or(2) as usize;
        let graph = barkcli_graph::CodeGraph::open(&root)?;
        Ok(serde_json::to_value(graph.traverse(id, hops)?)?)
    }

    fn tool_graph_slice_context(&self, args: Value) -> Result<Value> {
        let root = crate::storage::board_dir::find_project_root()?;
        let query = args.get("query").and_then(Value::as_str).unwrap_or("");
        let graph = barkcli_graph::CodeGraph::open(&root)?;
        Ok(serde_json::to_value(graph.slice(query)?)?)
    }

    /// P1.2: let an agent halt cleanly on a broken test spec instead of
    /// reward-hacking. The escalation is an append-only audit record and a
    /// thread event; it never edits tests or marks the card complete.
    fn tool_submit_spec_escalation(&self, args: Value) -> Result<Value> {
        let card_id = args
            .get("card_id")
            .and_then(|value| value.as_str())
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| anyhow::anyhow!("card_id is required"))?;
        let reason = args
            .get("reason")
            .and_then(|value| value.as_str())
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| anyhow::anyhow!("reason is required"))?;
        let test_paths: Vec<String> = args
            .get("test_paths")
            .cloned()
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default();
        let root = crate::storage::board_dir::find_project_root()?;
        let dir = root.join(".board").join("verify");
        std::fs::create_dir_all(&dir)?;
        let entry = serde_json::json!({
            "card_id": card_id,
            "reason": reason,
            "test_paths": test_paths,
            "status": "needs_human",
            "created_at": chrono::Utc::now().to_rfc3339(),
        });
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("escalations.jsonl"))?;
        writeln!(file, "{}", serde_json::to_string(&entry)?)?;
        let event = crate::threads::ThreadEvent::new(
            card_id,
            crate::threads::ThreadEventKind::Custom("spec_escalation".into()),
            "agent",
            reason.to_string(),
            Some(entry.clone()),
        );
        let _ = crate::threads::append_event(card_id, &event);
        Ok(entry)
    }

    fn tool_guard_scan(&self, args: Value) -> Result<Value> {
        let root = crate::storage::board_dir::find_project_root()?;
        let config = crate::storage::config_store::read_config(&root.join(".board"))
            .unwrap_or_default();
        let scope = if let Some(range) = args.get("range").and_then(|value| value.as_str()) {
            crate::guard::diff::DiffScope::Range(range.to_string())
        } else if args
            .get("staged")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            crate::guard::diff::DiffScope::Staged
        } else {
            crate::guard::diff::DiffScope::Worktree
        };
        let options = crate::guard::GuardOptions::from_settings(scope, &config.guard);
        let report = crate::guard::scan(&root, &options)?;
        Ok(serde_json::to_value(report)?)
    }

    fn tool_receipt_list(&self, args: Value) -> Result<Value> {
        let root = crate::storage::board_dir::find_project_root()?;
        let card_id = args.get("card_id").and_then(|value| value.as_str());
        let receipts = crate::receipt::list_receipts(&root, card_id)?;
        let summaries: Vec<crate::receipt::ReceiptSummary> = receipts
            .iter()
            .map(crate::receipt::ReceiptSummary::from)
            .collect();
        Ok(serde_json::json!({ "receipts": summaries }))
    }

    fn tool_receipt_get(&self, args: Value) -> Result<Value> {
        let selector = args
            .get("id_or_card")
            .and_then(|value| value.as_str())
            .ok_or_else(|| anyhow::anyhow!("id_or_card required"))?;
        let root = crate::storage::board_dir::find_project_root()?;
        let receipt = crate::receipt::find_receipt(&root, selector)?;
        let markdown = crate::receipt::to_markdown(&receipt);
        Ok(serde_json::json!({
            "receipt": receipt,
            "markdown": markdown,
        }))
    }

    fn tool_receipt_verify(&self, args: Value) -> Result<Value> {
        let selector = args
            .get("id_or_card")
            .and_then(|value| value.as_str())
            .ok_or_else(|| anyhow::anyhow!("id_or_card required"))?;
        let rerun_gate = args
            .get("rerun_gate")
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        let root = crate::storage::board_dir::find_project_root()?;
        let verification = crate::receipt::verify_receipt(&root, selector, rerun_gate)?;
        Ok(serde_json::to_value(verification)?)
    }

    fn tool_review_queue(&self, args: Value) -> Result<Value> {
        let board = self.resolve_board(&args)?;
        let all = args
            .get("all")
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        let limit = args
            .get("limit")
            .and_then(|value| value.as_u64())
            .map(|value| value as usize);
        let root = crate::storage::board_dir::find_project_root()?;
        let board_model = crate::storage::board_file::read_board(&board)?;
        let mut items =
            crate::commands::review_queue::build_queue(&root, &board_model, &board, all)?;
        if let Some(limit) = limit {
            items.truncate(limit);
        }
        Ok(serde_json::json!({ "items": items }))
    }

    // ── Fleet: sessions ──

    fn tool_session_spawn(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let agent_id = args.get("agent_id").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("agent_id required"))?;
        let backend = args.get("backend").and_then(|v| v.as_str()).map(String::from);
        let task_id = args.get("task_id").and_then(|v| v.as_str()).map(String::from);
        let role = match args.get("role").and_then(|v| v.as_str()) {
            Some("product-owner") | Some("po") => crate::agent::AgentRole::ProductOwner,
            Some("tech-lead") | Some("techlead") | Some("dev") => crate::agent::AgentRole::TechLead,
            Some("project-manager") | Some("pm") => crate::agent::AgentRole::ProjectManager,
            _ => crate::agent::AgentRole::ScrumMaster,
        };
        let id = crate::commands::fleet::spawn_session(
            &board_name,
            crate::commands::fleet::SpawnOptions {
                agent_id: agent_id.to_string(),
                backend_name: backend,
                task_id,
                lease_minutes: 30,
                role,
            },
        )?;
        let session = crate::agent::load_session(&id)?;
        Ok(serde_json::json!({ "session": session }))
    }

    fn tool_session_list(&self, args: Value) -> Result<Value> {
        let status_filter = args.get("status").and_then(|v| v.as_str()).map(|s| s.to_string());
        let sessions = crate::agent::list_sessions().unwrap_or_default();
        let live: std::collections::HashSet<String> =
            crate::commands::fleet::live_session_ids(&sessions);
        let out: Vec<Value> = sessions
            .into_iter()
            .filter(|s| {
                status_filter
                    .as_ref()
                    .map(|f| s.status.display_name().eq_ignore_ascii_case(f))
                    .unwrap_or(true)
            })
            .map(|s| {
                serde_json::json!({
                    "id": s.id,
                    "agent_id": s.agent_id,
                    "backend": s.backend.display_name(),
                    "task_id": s.task_id,
                    "status": s.status.display_name(),
                    "alive": live.contains(&s.id),
                    "worktree": s.worktree_path,
                    "branch": s.branch,
                    "started_at": s.started_at,
                })
            })
            .collect();
        Ok(serde_json::json!({ "sessions": out }))
    }

    fn tool_session_logs(&self, args: Value) -> Result<Value> {
        let session_id = args.get("session_id").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("session_id required"))?;
        let tail = args.get("tail").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
        let session = crate::agent::load_session(session_id)?;
        let lines = crate::agent::transcript_tail(&session, tail);
        Ok(serde_json::json!({ "session_id": session_id, "lines": lines }))
    }

    fn tool_session_kill(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let session_id = args.get("session_id").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("session_id required"))?;
        let mut session = crate::agent::load_session(session_id)?;
        if !session.status.is_terminal() {
            if let Some(pid) = session.pid {
                if crate::agent::pid_alive(pid) {
                    crate::agent::kill_pid(pid).ok();
                }
            }
            session.finish(crate::agent::SessionStatus::Killed, None);
            session.add_note("fleet", "killed via MCP");
            crate::agent::save_session(&session)?;
            // Release lease.
            let path = self.tasks_path_for(&board_name)?;
            if path.exists() {
                let mut queue = TaskQueue::load(&path)?;
                for task in queue.tasks.iter_mut() {
                    let bound = task
                        .lease
                        .as_ref()
                        .and_then(|l| l.session_id.as_ref())
                        .map(|sid| sid == &session.id)
                        .unwrap_or(false);
                    if bound && task.status.is_active() {
                        task.status = crate::agent::TaskStatus::Pending;
                        task.assigned_agent = None;
                        task.lease = None;
                    }
                }
                queue.save(&path)?;
            }
            crate::agent::remove_session(&session.id).ok();
        }
        Ok(serde_json::json!({ "killed": true }))
    }

    fn tool_fleet_status(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let queue = self.load_queue_for(&board_name)?;
        let registry = self.load_agent_registry().unwrap_or_default();
        let sessions = crate::agent::list_sessions().unwrap_or_default();
        let live = crate::commands::fleet::live_session_ids(&sessions);
        let session_rows: Vec<Value> = sessions
            .iter()
            .map(|s| {
                serde_json::json!({
                    "id": s.id,
                    "agent_id": s.agent_id,
                    "backend": s.backend.display_name(),
                    "task_id": s.task_id,
                    "status": s.status.display_name(),
                    "alive": live.contains(&s.id),
                    "worktree": s.worktree_path,
                })
            })
            .collect();
        let worktrees: Vec<Value> = crate::agent::worktree::list_worktrees()
            .unwrap_or_default()
            .into_iter()
            .filter(|(p, _, _)| crate::agent::worktree::is_managed_worktree(p))
            .map(|(path, branch, _)| serde_json::json!({"path": path, "branch": branch}))
            .collect();
        Ok(serde_json::json!({
            "board": board_name,
            "tasks": crate::agent::FleetReconciler::task_counts(&queue),
            "agents": crate::agent::FleetReconciler::agent_counts(&registry),
            "sessions": session_rows,
            "worktrees": worktrees,
        }))
    }

    fn tool_autopilot_status(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let st = crate::agent::autopilot::evaluate(&board_name)?;
        Ok(serde_json::to_value(&st)?)
    }

    fn tool_autopilot_propose(&self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let card_id = args.get("card_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("card_id required"))?;
        let by = args.get("proposed_by")
            .and_then(|v| v.as_str())
            .unwrap_or("agent");
        let mut st = crate::agent::autopilot::AutopilotState::load(&board_name);
        let p = st.propose(&board_name, card_id, by)?;
        Ok(serde_json::to_value(&p)?)
    }

    fn tool_autopilot_approve(&mut self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let card_id = args.get("card_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("card_id required"))?;
        let create_tasks = args.get("create_tasks")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let mut st = crate::agent::autopilot::AutopilotState::load(&board_name);
        let kids = st.approve(&board_name, card_id, create_tasks)?;
        Ok(serde_json::json!({ "approved": true, "card_id": card_id, "child_cards": kids }))
    }

    fn tool_autopilot_reject(&mut self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let card_id = args.get("card_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("card_id required"))?;
        let reason = args.get("reason").and_then(|v| v.as_str()).unwrap_or("");
        let mut st = crate::agent::autopilot::AutopilotState::load(&board_name);
        st.reject(&board_name, card_id, reason)?;
        Ok(serde_json::json!({ "rejected": true, "card_id": card_id }))
    }

    /// Atomically pick the top-ranked runnable packet and claim it for an
    /// agent: ranking (ready) + claim + agent Working in one call, so agents
    /// never observe a half-claimed queue.
    fn tool_packet_claim(&mut self, args: Value) -> Result<Value> {
        let board_name = self.resolve_board(&args)?;
        let agent_id = args.get("agent_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("agent_id required"))?;
        let role_str = args.get("role").and_then(|v| v.as_str()).unwrap_or("scrum-master");
        let role = crate::agent::AgentRole::from_str(role_str)
            .ok_or_else(|| anyhow::anyhow!("Invalid role: {}", role_str))?;

        let tasks_path = crate::storage::board_dir::find_board_dir()?
            .join("tasks")
            .join(format!("{}.json", board_name));
        let mut queue = crate::agent::TaskQueue::load(&tasks_path).unwrap_or_default();
        let registry = self.load_agent_registry().unwrap_or_default();

        let top = crate::agent::dispatch_scores(&queue, &registry, &role)
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("nothing runnable — queue drained or all blocked"))?;

        queue.claim(&top.task_id, agent_id, None, 30)?;
        queue.save(&tasks_path)?;

        if let Ok(mut reg) = self.load_agent_registry() {
            if let Some(agent) = reg.get_mut(agent_id) {
                agent.start_task(&top.task_id);
                let _ = self.save_agent_registry(&reg);
            }
        }

        Ok(serde_json::json!({
            "claimed": true,
            "task_id": top.task_id,
            "title": top.title,
            "priority": top.priority,
            "reason": top.reason,
            "agent_id": agent_id,
        }))
    }

    // ── Smart History Bundles ──

    fn tool_history_scan(&self, args: Value) -> Result<Value> {
        let root = crate::storage::board_dir::find_project_root()?;
        let branch = args
            .get("branch")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| crate::history::git::current_branch(&root));
        let since = args.get("since").and_then(|v| v.as_str()).map(|s| s.to_string());
        let all = args.get("all").and_then(|v| v.as_bool()).unwrap_or(false);
        let no_llm = args.get("no_llm").and_then(|v| v.as_bool()).unwrap_or(false);

        let config = crate::history::ScanConfig {
            branch: branch.clone(),
            since: if all { None } else { since },
            max_commits: crate::history::git::DEFAULT_MAX_COMMITS,
            use_llm: !no_llm,
            heuristic: crate::history::heuristics::HeuristicConfig::default(),
        };

        let result = crate::history::scan(&root, &config)?;

        Ok(serde_json::json!({
            "branch": branch,
            "commits_processed": result.commits_processed,
            "bundles_created": result.bundles_created,
            "bundles_updated": result.bundles_updated,
            "unsorted_count": result.unsorted_count,
        }))
    }

    fn tool_bundle_list(&self, args: Value) -> Result<Value> {
        let branch = args.get("branch").and_then(|v| v.as_str()).map(|s| s.to_string());
        let kind = args.get("kind").and_then(|v| v.as_str())
            .and_then(|k| crate::models::bundle::BundleKind::parse(k));
        let status = args.get("status").and_then(|v| v.as_str())
            .and_then(|s| match s {
                "open" => Some(crate::models::bundle::BundleStatus::Open),
                "sealed" => Some(crate::models::bundle::BundleStatus::Sealed),
                _ => None,
            });

        let bundles = crate::history::list_bundles(branch.as_deref(), kind, status)?;

        let items: Vec<Value> = bundles.iter().map(|b| {
            serde_json::json!({
                "id": b.id,
                "title": b.title,
                "kind": b.kind.as_str(),
                "status": b.status.as_str(),
                "branch": b.branch,
                "commit_count": b.stats.commits,
                "first_sha": b.range.as_ref().map(|r| &r.first_sha),
                "last_sha": b.range.as_ref().map(|r| &r.last_sha),
                "confidence": b.confidence,
                "card_id": b.card_id,
                "source": b.source.as_str(),
            })
        }).collect();

        Ok(serde_json::json!({ "bundles": items }))
    }

    fn tool_bundle_get(&self, args: Value) -> Result<Value> {
        let id = args.get("id").and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("id required"))?;

        let bundle = crate::history::get_bundle(id)?
            .ok_or_else(|| anyhow::anyhow!("bundle '{}' not found", id))?;

        let commits: Vec<Value> = bundle.commits.iter().map(|c| {
            serde_json::json!({
                "sha": c.sha,
                "subject": c.subject,
                "author": c.author,
                "date": c.date.to_rfc3339(),
            })
        }).collect();

        Ok(serde_json::json!({
            "id": bundle.id,
            "title": bundle.title,
            "summary": bundle.summary,
            "kind": bundle.kind.as_str(),
            "status": bundle.status.as_str(),
            "branch": bundle.branch,
            "confidence": bundle.confidence,
            "source": bundle.source.as_str(),
            "card_id": bundle.card_id,
            "files_touched": bundle.files_touched,
            "stats": {
                "commits": bundle.stats.commits,
                "additions": bundle.stats.additions,
                "deletions": bundle.stats.deletions,
            },
            "range": bundle.range.as_ref().map(|r| {
                serde_json::json!({
                    "first_sha": r.first_sha,
                    "last_sha": r.last_sha,
                })
            }),
            "commits": commits,
        }))
    }

    fn tool_bundle_propose(&self, args: Value) -> Result<Value> {
        let root = crate::storage::board_dir::find_project_root()?;
        let branch = args.get("branch").and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| crate::history::git::current_branch(&root));

        let config = crate::history::ScanConfig {
            branch: branch.clone(),
            since: None,
            max_commits: crate::history::git::DEFAULT_MAX_COMMITS,
            use_llm: false,
            heuristic: crate::history::heuristics::HeuristicConfig::default(),
        };

        // Dry-run: scan but report what would change
        let result = crate::history::scan(&root, &config)?;

        Ok(serde_json::json!({
            "branch": branch,
            "would_process": result.commits_processed,
            "would_create": result.bundles_created,
            "would_update": result.bundles_updated,
            "note": "This was a dry-run. Use history_scan to apply.",
        }))
    }

    fn tool_bundle_approve(&self, args: Value) -> Result<Value> {
        let id = args.get("id").and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("id required"))?;

        crate::history::approve_bundle(id)?;

        Ok(serde_json::json!({
            "approved": true,
            "id": id,
        }))
    }

    fn tool_bundle_reject(&self, args: Value) -> Result<Value> {
        let id = args.get("id").and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("id required"))?;

        let bundle = crate::history::get_bundle(id)?
            .ok_or_else(|| anyhow::anyhow!("bundle '{}' not found", id))?;

        crate::history::reject_bundle(id, &bundle.branch)?;

        Ok(serde_json::json!({
            "rejected": true,
            "id": id,
            "commits_moved_to": "unsorted",
        }))
    }

    fn tool_bundle_merge(&self, args: Value) -> Result<Value> {
        let source = args.get("source").and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("source required"))?;
        let target = args.get("target").and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("target required"))?;

        crate::history::merge_bundles(source, target)?;

        Ok(serde_json::json!({
            "merged": true,
            "source": source,
            "target": target,
        }))
    }

    fn tool_bundle_split(&self, args: Value) -> Result<Value> {
        let id = args.get("id").and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("id required"))?;
        let sha = args.get("sha").and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("sha required"))?;

        let new_id = crate::history::split_bundle(id, sha)?;

        Ok(serde_json::json!({
            "split": true,
            "original": id,
            "new_bundle": new_id,
            "at_sha": sha,
        }))
    }

    fn tool_bundle_move_commit(&self, args: Value) -> Result<Value> {
        let sha = args.get("sha").and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("sha required"))?;
        let from = args.get("from").and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("from required"))?;
        let to = args.get("to").and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("to required"))?;

        crate::history::move_commit(sha, from, to)?;

        Ok(serde_json::json!({
            "moved": true,
            "sha": sha,
            "from": from,
            "to": to,
        }))
    }

    fn tool_bundle_seal(&self, args: Value) -> Result<Value> {
        let id = args.get("id").and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("id required"))?;

        crate::history::seal_bundle(id)?;

        Ok(serde_json::json!({
            "sealed": true,
            "id": id,
        }))
    }
}

/// Start the MCP server
pub fn run_mcp_server() -> Result<()> {
    let mut server = McpServer::new();
    server.run()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(method: &str, params: Value) -> JsonRpcRequest {
        JsonRpcRequest {
            jsonrpc: "2.0".into(),
            id: Some(serde_json::json!(1)),
            method: method.into(),
            params,
        }
    }

    #[test]
    fn tool_list_contains_trust_tools() {
        let server = McpServer::new();
        let response = server.handle_tools_list(request("tools/list", serde_json::json!({})));
        let result = response.result.expect("tools/list result");
        let names: Vec<&str> = result["tools"]
            .as_array()
            .expect("tools array")
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        for name in [
            "guard_scan",
            "receipt_list",
            "receipt_get",
            "receipt_verify",
            "review_queue",
            "contribution_analysis",
            "contribution_add",
            "contribution_link",
            "contribution_verify",
            "rules_list",
            "rules_get",
            "rules_add",
        ] {
            assert!(names.contains(&name), "missing tool `{name}`");
        }
    }

    #[test]
    fn stage_scoped_profiles_limit_tools_without_touching_flat() {
        let server = McpServer::new();
        let response = server.handle_tools_list(request("tools/list", serde_json::json!({})));
        let all = response.result.unwrap()["tools"].as_array().unwrap().clone();
        assert_eq!(all.len(), 101);

        // Pure function: no env mutation, so parallel tests stay deterministic.
        let scoped = super::stage_scoped_tools_with_profile(all.clone(), "coder");
        assert!(scoped.len() <= 12);
        assert!(scoped.iter().any(|tool| tool["name"] == "task_claim"));
        assert!(scoped.iter().all(|tool| tool["name"] != "milestone_list"));
        let flat = super::stage_scoped_tools_with_profile(all.clone(), "flat");
        assert_eq!(flat.len(), all.len());
    }

    #[test]
    fn escalation_requires_card_id_and_reason() {
        let server = McpServer::new();
        assert!(server
            .tool_submit_spec_escalation(serde_json::json!({ "reason": "broken test" }))
            .is_err());
        assert!(server
            .tool_submit_spec_escalation(serde_json::json!({ "card_id": "card-1" }))
            .is_err());
    }

    #[test]
    fn tool_guard_scan_rejects_unknown_range() {
        let server = McpServer::new();
        let result = server.tool_guard_scan(serde_json::json!({
            "range": "definitely-not-a-rev..HEAD"
        }));
        assert!(result.is_err());
    }

    #[test]
    fn tool_guard_scan_rejects_leading_hyphen_range() {
        let server = McpServer::new();
        for bad in ["--help", "--all", "--no-index"] {
            let result = server.tool_guard_scan(serde_json::json!({
                "range": bad
            }));
            assert!(result.is_err(), "MCP guard_scan should reject {bad}");
        }
    }

    #[test]
    fn tool_receipt_get_missing_returns_error() {
        let server = McpServer::new();
        let result = server.tool_receipt_get(serde_json::json!({
            "id_or_card": "rcpt_does_not_exist"
        }));
        assert!(result.is_err());
    }

    #[test]
    fn tool_gate_check_rejects_external_and_traversal_paths() {
        let server = McpServer::new();
        let outside = std::env::temp_dir().join(format!(
            "bark_mcp_gate_ext_{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&outside).unwrap();

        for bad in [outside.to_string_lossy().to_string(), "..".to_string(), "../etc".to_string()] {
            let result = server.tool_gate_check(serde_json::json!({ "path": bad }));
            assert!(result.is_err(), "MCP gate_check should reject {bad}");
        }

        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn metrics_get_in_root_rejects_traversal_absolute_windows_and_symlinks() {
        let parent = std::env::temp_dir().join(format!(
            "bark_mcp_metrics_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let workspace = parent.join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();

        let outside = parent.join("outside_canary.rs");
        std::fs::write(&outside, "pub fn secret() {}\n").unwrap();

        let inside = workspace.join("inside.rs");
        std::fs::write(&inside, "pub fn ok() -> usize { 1 }\n").unwrap();

        // Valid workspace-relative file succeeds.
        assert!(metrics_get_in_root(&workspace, "inside.rs").is_ok());

        // Traversal, absolute, and Windows separator paths fail.
        for bad in [
            "../outside_canary.rs",
            outside.to_string_lossy().as_ref(),
            "..\\outside_canary.rs",
            "inside.rs\0.txt",
        ] {
            assert!(
                metrics_get_in_root(&workspace, bad).is_err(),
                "metrics_get_in_root should reject {bad:?}"
            );
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let escape = workspace.join("escape.rs");
            symlink(&outside, &escape).unwrap();
            assert!(
                metrics_get_in_root(&workspace, "escape.rs").is_err(),
                "metrics_get_in_root should reject symlink escape"
            );
        }

        let _ = std::fs::remove_dir_all(&parent);
    }

    #[test]
    fn resolve_board_rejects_traversal_names() {
        let server = McpServer::new();
        for bad in [
            "../outside_canary",
            "/etc/passwd",
            "a\\b",
            ".hidden",
            "trailing.",
            "foo\0bar",
        ] {
            assert!(
                server
                    .resolve_board(&serde_json::json!({ "board": bad }))
                    .is_err(),
                "resolve_board should reject {bad:?}"
            );
        }
        assert_eq!(
            server
                .resolve_board(&serde_json::json!({ "board": "my-board_v1.2" }))
                .unwrap(),
            "my-board_v1.2"
        );
    }
}

pub(crate) fn metrics_get_in_root(root: &std::path::Path, file: &str) -> Result<Value> {
    let file_path = crate::util::path::resolve_confined_path(root, file)?;
    let content = std::fs::read_to_string(&file_path)?;
    let metrics = crate::code::metrics::compute_metrics(file, &content);
    Ok(serde_json::json!(metrics))
}
