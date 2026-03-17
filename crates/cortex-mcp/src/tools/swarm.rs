//! Swarm tools exposed to the AI agent via MCP (Phase 39).
//!
//! | Tool                    | What it does                                             |
//! |-------------------------|----------------------------------------------------------|
//! | `cortex_swarm_delegate` | Delegate a sub-task to a secondary LLM and return reply. |
//!
//! # Supported providers
//!
//! * **ollama** — local Ollama server at `http://localhost:11434/api/chat`.
//!   No authentication required.
//! * **openai** — `https://api.openai.com/v1/chat/completions`.
//!   Requires the `OPENAI_API_KEY` environment variable to be set.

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

    let provider = args["provider"].as_str().unwrap_or("ollama");

    let model = args["model"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'model' is required and must be a non-empty string")?;

    tracing::info!(
        target: "cortex_mcp::swarm",
        provider,
        model,
        task_len = task.len(),
        "delegating sub-task to secondary LLM"
    );

    let reply = swarm::delegate(swarm::DelegateRequest {
        agent_role,
        task,
        provider,
        model,
    })?;

    tracing::info!(
        target: "cortex_mcp::swarm",
        provider,
        model,
        reply_len = reply.len(),
        "sub-agent delegation complete"
    );

    Ok(json!({
        "provider": provider,
        "model":    model,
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
                "return its reply. Supports local Ollama models and OpenAI. ",
                "Use this to break complex tasks across multiple specialised agents."
            ),
            "inputSchema": {
                "type": "object",
                "required": ["agent_role", "task", "model"],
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
                    "provider": {
                        "type": "string",
                        "enum": ["ollama", "openai"],
                        "default": "ollama",
                        "description": concat!(
                            "LLM backend to use. 'ollama' targets a local Ollama server ",
                            "(http://localhost:11434). 'openai' calls the OpenAI API ",
                            "(requires OPENAI_API_KEY env var).",
                        ),
                    },
                    "model": {
                        "type": "string",
                        "description": concat!(
                            "Model name understood by the chosen provider. ",
                            "Ollama examples: 'llama3', 'mistral', 'phi3'. ",
                            "OpenAI examples: 'gpt-4o', 'gpt-4o-mini', 'o1-mini'.",
                        ),
                    },
                },
            },
        }),
        handler: ToolHandler::Sync(swarm_handler),
        is_rules_reader: false,
        is_mutation: false,
    }]
}
