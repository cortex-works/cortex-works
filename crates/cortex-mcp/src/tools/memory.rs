//! Memory tools exposed to the AI agent via MCP.
//!
//! Phase 73 consolidates the prior single-purpose memory tools into the
//! router-style `cortex_memory_manager`, while keeping the underlying
//! execution logic intact.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::registry::{CortexTool, ToolHandler};
use crate::memory;

// ── Handler ───────────────────────────────────────────────────────────────────

pub fn memory_handler(
    name: &str,
    args: &Value,
    workspace_roots: &[PathBuf],
    _workspace_names: &[String],
) -> Result<String, String> {
    match name {
        "cortex_context_preflight" => context_preflight(args),
        "cortex_memory_manager" => memory_manager(args, workspace_roots),
        _ => Err(format!("Unknown memory tool: {name}")),
    }
}

// ── Tool implementations ──────────────────────────────────────────────────────

fn memory_manager(args: &Value, workspace_roots: &[PathBuf]) -> Result<String, String> {
    let action = args["action"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'action' is required and must be a non-empty string")?;

    match action {
        "store" => store(args),
        "retrieve" => retrieve(args),
        "search" => search(args),
        "semantic_search" => semantic_search_router(args, workspace_roots),
        "delete" => delete(args),
        "list" => list(),
        _ => Err(format!(
            "Unsupported memory action '{action}'. Expected one of: store, retrieve, search, semantic_search, delete, list."
        )),
    }
}

fn context_preflight(args: &Value) -> Result<String, String> {
    let current_task = args["current_task"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'current_task' is required and must be a non-empty string")?;

    let mem = memory::memory();
    let results = mem.semantic_search(current_task, 5)?;

    if results.is_empty() {
        return Ok("No relevant prior context found. Proceed with standard instructions.".to_string());
    }

    let rendered = results
        .iter()
        .enumerate()
        .map(|(index, (key, value, distance))| {
            let tags = mem
                .get(key)
                .ok()
                .flatten()
                .map(|entry| render_tags(&entry.tags))
                .unwrap_or_default();

            format!(
                "{}. {}{}\n   Similarity distance: {:.4}\n   {}",
                index + 1,
                key,
                tags,
                distance,
                trim_memory_value(value)
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");

    Ok(format!(
        "Found {} relevant memories for the current task:\n\n{}",
        results.len(),
        rendered
    ))
}

fn store(args: &Value) -> Result<String, String> {
    let key = args["key"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'key' is required and must be a non-empty string")?;

    let value = args
        .get("content")
        .or_else(|| args.get("value"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or("'content' is required and must be a non-empty string")?;

    let tags: Vec<String> = args
        .get("tags")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();

    memory::memory().set(key, value, &tags)?;

    let out = json!({
        "status":  "stored",
        "key":     key,
        "tags":    tags,
    });
    Ok(out.to_string())
}

fn retrieve(args: &Value) -> Result<String, String> {
    let key = args["key"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'key' is required")?;

    match memory::memory().get(key)? {
        Some(entry) => serde_json::to_string(&entry)
            .map_err(|e| format!("Serialisation error: {e}")),
        None => Err(format!("No memory entry found for key '{key}'")),
    }
}

fn search(args: &Value) -> Result<String, String> {
    let tag = args
        .get("tag")
        .or_else(|| args.get("query"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or("'tag' is required for action='search'")?;

    let entries = memory::memory().search_by_tag(tag)?;

    if entries.is_empty() {
        return Ok(format!("No memory entries found with tag '{tag}'"));
    }

    serde_json::to_string(&entries)
        .map_err(|e| format!("Serialisation error: {e}"))
}

fn semantic_search_basic(args: &Value) -> Result<String, String> {
    let query = args["query"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'query' is required for action='semantic_search'")?;

    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or(3)
        .max(1);

    let results = memory::memory().semantic_search(query, limit)?;

    if results.is_empty() {
        return Ok(format!("No semantic memory matches found for '{query}'"));
    }

    let rendered = results
        .iter()
        .enumerate()
        .map(|(index, (key, value, distance))| {
            format!(
                "{}. key: {}\n   distance: {:.4}\n   value: {}",
                index + 1,
                key,
                distance,
                value
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");

    Ok(rendered)
}

fn semantic_search_router(args: &Value, workspace_roots: &[PathBuf]) -> Result<String, String> {
    if uses_memory_retriever(args) {
        semantic_search_decisions(args, workspace_roots)
    } else {
        semantic_search_basic(args)
    }
}

fn uses_memory_retriever(args: &Value) -> bool {
    args.get("project_path").and_then(|v| v.as_str()).is_some()
        || args.get("start_date").and_then(|v| v.as_str()).is_some()
        || args.get("end_date").and_then(|v| v.as_str()).is_some()
        || args.get("top_k").and_then(|v| v.as_u64()).is_some()
        || args.get("tags").and_then(|v| v.as_array()).is_some()
}

fn semantic_search_decisions(args: &Value, workspace_roots: &[PathBuf]) -> Result<String, String> {
    let mut remapped = args.clone();
    if let Some(project_path) = args.get("project_path").and_then(|v| v.as_str()) {
        remapped["project_path"] = Value::String(
            cortex_act::act::pathing::resolve_path_string(workspace_roots, project_path),
        );
    }
    let top_k = args.get("top_k").cloned().or_else(|| args.get("limit").cloned());
    if let Some(top_k) = top_k {
        remapped["top_k"] = top_k;
    }

    cortex_act::act::memory_retriever::run(&remapped)
        .map_err(|e| format!("cortex_memory_manager semantic_search failed: {e}"))
}

fn delete(args: &Value) -> Result<String, String> {
    let key = args["key"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'key' is required")?;

    if memory::memory().delete(key)? {
        Ok(json!({ "status": "deleted", "key": key }).to_string())
    } else {
        Err(format!("No memory entry found for key '{key}'"))
    }
}

fn list() -> Result<String, String> {
    let entries = memory::memory().list_all()?;

    if entries.is_empty() {
        return Ok("No memory entries stored yet.".to_string());
    }

    serde_json::to_string(&entries)
        .map_err(|e| format!("Serialisation error: {e}"))
}

fn render_tags(tags: &[String]) -> String {
    if tags.is_empty() {
        String::new()
    } else {
        format!(" ({})", tags.join(", "))
    }
}

fn trim_memory_value(value: &str) -> String {
    const MAX_CHARS: usize = 280;

    let compact = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let char_count = compact.chars().count();

    if char_count <= MAX_CHARS {
        compact
    } else {
        let truncated: String = compact.chars().take(MAX_CHARS).collect();
        format!("{}...", truncated.trim_end())
    }
}

// ── Schemas ───────────────────────────────────────────────────────────────────

pub fn register_tools() -> Vec<CortexTool> {
    vec![
        // ── cortex_context_preflight ─────────────────────────────────────
        CortexTool {
            name: "cortex_context_preflight".to_string(),
            schema: json!({
                "name": "cortex_context_preflight",
                "description": "ALWAYS CALL THIS TOOL FIRST at the start of a new task or conversation. It retrieves relevant long-term memory, architectural constraints, and recent context for the current workspace based on the user's initial task description.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "current_task": {
                            "type": "string",
                            "description": "The user's initial prompt, task description, or current objective so memory retrieval can find semantically relevant prior context."
                        }
                    },
                    "required": ["current_task"]
                }
            }),
            handler:       ToolHandler::Sync(memory_handler),
            is_mutation:   false,
            is_rules_reader: false,
        },

        // ── cortex_memory_manager ────────────────────────────────────────
        CortexTool {
            name: "cortex_memory_manager".to_string(),
            schema: json!({
                "name": "cortex_memory_manager",
                "description": "Router tool for all long-term memory operations. Select an action from the enum and provide the corresponding parameters. Actions: store, retrieve, search, semantic_search, delete, list. For action='semantic_search', providing project_path, tags, start_date, end_date, or top_k routes to the existing decision-memory retriever; otherwise it runs vector semantic search over long-term memory entries.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "action": {
                            "type": "string",
                            "enum": ["store", "retrieve", "search", "semantic_search", "delete", "list"],
                            "description": "store: persist a memory entry. retrieve: fetch one entry by key. search: search by tag. semantic_search: vector search or decision retriever. delete: remove a key. list: list all entries."
                        },
                        "key": {
                            "type": "string",
                            "description": "Exact memory key for actions store, retrieve, or delete."
                        },
                        "content": {
                            "type": "string",
                            "description": "Memory content for action='store'. Preferred canonical field name."
                        },
                        "value": {
                            "type": "string",
                            "description": "Backward-compatible alias for content when action='store'."
                        },
                        "tag": {
                            "type": "string",
                            "description": "Tag to search when action='search'."
                        },
                        "query": {
                            "type": "string",
                            "description": "Query text for action='search' or action='semantic_search'."
                        },
                        "tags": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Classification tags for action='store', or retriever filters for action='semantic_search'."
                        },
                        "limit": {
                            "type": "integer",
                            "description": "Max results for vector semantic search. Default 3.",
                            "default": 3
                        },
                        "project_path": {
                            "type": "string",
                            "description": "Workspace-prefixed or absolute project filter for action='semantic_search' decision retrieval mode."
                        },
                        "start_date": {
                            "type": "string",
                            "description": "ISO-8601 lower time bound for decision retrieval mode."
                        },
                        "end_date": {
                            "type": "string",
                            "description": "ISO-8601 upper time bound for decision retrieval mode."
                        },
                        "top_k": {
                            "type": "integer",
                            "description": "Max results for decision retrieval mode. Default 5.",
                            "default": 5
                        }
                    },
                    "required": ["action"]
                }
            }),
            handler:       ToolHandler::Sync(memory_handler),
            is_mutation:   true,
            is_rules_reader: true,
        },
    ]
}
