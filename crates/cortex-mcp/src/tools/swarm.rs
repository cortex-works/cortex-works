//! Swarm tools exposed to the AI agent via MCP.
//!
//! | Tool                    | What it does                                             |
//! |-------------------------|----------------------------------------------------------|
//! | `cortex_swarm_delegate` | Delegate a sub-task to a secondary LLM and return reply. |
//!
//! Requests are routed through centralized daemon-managed inference settings.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::registry::{CortexTool, ToolHandler};
use crate::swarm;

// ── Handler ───────────────────────────────────────────────────────────────────

pub fn swarm_handler(
    name: &str,
    args: &Value,
    _workspace_roots: &[PathBuf],
    _workspace_names: &[String],
) -> Result<String, String> {
    match name {
        "cortex_swarm_delegate" => delegate(args),
        _ => Err(format!("Unknown swarm tool: {name}")),
    }
}

// ── Tool implementation ───────────────────────────────────────────────────────

fn delegate(args: &Value) -> Result<String, String> {
    let agent_role = args["agent_role"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'agent_role' is required and must be a non-empty string")?;

    let task = args["task"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'task' is required and must be a non-empty string")?;

    tracing::info!(
        target: "cortex_mcp::swarm",
        task_len = task.len(),
        "delegating sub-task via centralized inference settings"
    );

    let reply = swarm::delegate(swarm::DelegateRequest {
        agent_role,
        task,
    })?;

    tracing::info!(
        target: "cortex_mcp::swarm",
        reply_len = reply.len(),
        "sub-agent delegation complete"
    );

    Ok(json!({
        "reply":    reply,
    })
    .to_string())
}

// ── Schema registration ───────────────────────────────────────────────────────

pub fn register_tools() -> Vec<CortexTool> {
    vec![CortexTool {
        name: "cortex_swarm_delegate".to_string(),
        schema: json!({
            "name": "cortex_swarm_delegate",
            "description": concat!(
                "Delegate a sub-task to a secondary LLM (sub-agent) and synchronously ",
                "return its reply. Routing uses the centralized inference settings ",
                "served by cortex-sync / cortex-daemon. ",
                "Use this to break complex tasks across multiple specialised agents."
            ),
            "inputSchema": {
                "type": "object",
                "required": ["agent_role", "task"],
                "properties": {
                    "agent_role": {
                        "type": "string",
                        "description": concat!(
                            "System prompt / persona for the sub-agent. ",
                            "Example: 'You are an expert Rust backend developer. ",
                            "Answer concisely and only about Rust.'",
                        ),
                    },
                    "task": {
                        "type": "string",
                        "description": "The specific task or question for the sub-agent to answer.",
                    },
                },
            },
        }),
        handler: ToolHandler::Sync(swarm_handler),
        is_rules_reader: false,
        is_mutation: false,
    }]
}
