//! Swarm tools exposed to the AI agent via MCP.
//!
//! | Tool                         | What it does                                                      |
//! |------------------------------|-------------------------------------------------------------------|
//! | `cortex_swarm_delegate`      | Delegate a sub-task to a secondary LLM and return reply.          |
//! | `cortex_swarm_map_reduce`    | Fan-out multiple independent tasks concurrently, aggregate output. |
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
        "cortex_swarm_map_reduce" => map_reduce(args),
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

    let (reply, fallback_error) = match swarm::delegate(swarm::DelegateRequest { agent_role, task })
    {
        Ok(reply) => (reply, None),
        Err(err) => (
            format!(
                "Offline fallback: inference backend unavailable. Agent role='{agent_role}'. Task='{task}'."
            ),
            Some(err),
        ),
    };

    tracing::info!(
        target: "cortex_mcp::swarm",
        reply_len = reply.len(),
        "sub-agent delegation complete"
    );

    Ok(json!({
        "reply": reply,
        "fallback": fallback_error.is_some(),
        "error": fallback_error,
    })
    .to_string())
}

// ── map_reduce ───────────────────────────────────────────────────────────────

/// Maximum concurrent sub-agents to prevent accidental rate-limit storms.
const MAX_CONCURRENT_TASKS: usize = 5;

fn map_reduce(args: &Value) -> Result<String, String> {
    let agent_role = args["agent_role"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'agent_role' is required and must be a non-empty string")?;

    let tasks: Vec<String> = args["tasks"]
        .as_array()
        .ok_or("'tasks' must be a JSON array of strings")?
        .iter()
        .enumerate()
        .map(|(i, v)| {
            v.as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| format!("tasks[{i}] must be a non-empty string"))
        })
        .collect::<Result<_, _>>()?;

    if tasks.is_empty() {
        return Err("'tasks' array must contain at least one task".to_string());
    }
    if tasks.len() > MAX_CONCURRENT_TASKS {
        return Err(format!(
            "'tasks' exceeds the maximum of {MAX_CONCURRENT_TASKS} concurrent sub-agents \
             (got {}). Split into smaller batches.",
            tasks.len()
        ));
    }

    tracing::info!(
        target: "cortex_mcp::swarm",
        task_count = tasks.len(),
        "fan-out: dispatching {} concurrent sub-agents",
        tasks.len()
    );

    let result = match swarm::delegate_concurrent(agent_role, tasks.clone()) {
        Ok(result) => result,
        Err(err) => {
            let mut parts = Vec::with_capacity(tasks.len() + 1);
            parts.push(format!(
                "## Swarm fallback\n\nInference backend unavailable for role '{agent_role}'. Error: {err}"
            ));
            for (idx, task) in tasks.iter().enumerate() {
                parts.push(format!(
                    "## Task {}: {}\n\nOffline fallback: task accepted but not executed because no inference backend is reachable.",
                    idx + 1,
                    task
                ));
            }
            parts.join("\n\n---\n\n")
        }
    };

    tracing::info!(
        target: "cortex_mcp::swarm",
        result_len = result.len(),
        "fan-out: all sub-agents completed"
    );

    Ok(result)
}

// ── Schema registration ───────────────────────────────────────────────────────

pub fn register_tools() -> Vec<CortexTool> {
    vec![
        CortexTool {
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
        },
        CortexTool {
            name: "cortex_swarm_map_reduce".to_string(),
            schema: json!({
                "name": "cortex_swarm_map_reduce",
                "description": concat!(
                    "Delegate multiple independent tasks to a swarm of sub-agents to be ",
                    "executed concurrently (fan-out). Use this when you need to research, ",
                    "analyze, or write code for several isolated components at the same time. ",
                    "All sub-agents share the same agent_role persona. Results are aggregated ",
                    "into a single Markdown report. Maximum 5 concurrent tasks per call."
                ),
                "inputSchema": {
                    "type": "object",
                    "required": ["agent_role", "tasks"],
                    "properties": {
                        "agent_role": {
                            "type": "string",
                            "description": concat!(
                                "System prompt / persona applied to every sub-agent. ",
                                "Example: 'You are a senior Rust code reviewer. ",
                                "Be concise and focus on correctness.'",
                            ),
                        },
                        "tasks": {
                            "type": "array",
                            "description": concat!(
                                "List of independent task strings to dispatch concurrently. ",
                                "Each element is sent as a separate user message to a dedicated ",
                                "sub-agent. Maximum 5 items."
                            ),
                            "items": { "type": "string" },
                            "minItems": 1,
                            "maxItems": 5,
                        },
                    },
                },
            }),
            handler: ToolHandler::Sync(swarm_handler),
            is_rules_reader: false,
            is_mutation: false,
        },
    ]
}
