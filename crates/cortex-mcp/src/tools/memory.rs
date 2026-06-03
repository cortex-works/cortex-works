//! Memory tools exposed to the AI agent via MCP.
//!
//! Memory tools expose context preflight, CRUD memory management, and a
//! unified search interface.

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
        "cortex_memory_search" => memory_search(args, workspace_roots),
        _ => Err(format!("Unknown memory tool: {name}")),
    }
}

// ── Tool implementations ──────────────────────────────────────────────────────

fn memory_manager(args: &Value, _workspace_roots: &[PathBuf]) -> Result<String, String> {
    let action = args["action"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'action' is required and must be a non-empty string")?;

    match action {
        "store" => store(args),
        "retrieve" => retrieve(args),
        "delete" => delete(args),
        "list" => list(),
        _ => Err(format!(
            "Unsupported memory action '{action}'. Expected one of: store, retrieve, delete, list."
        )),
    }
}

fn memory_search(args: &Value, workspace_roots: &[PathBuf]) -> Result<String, String> {
    let query = args
        .get("query")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let tags: Vec<String> = args
        .get("tags")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let use_vector_search = args
        .get("use_vector_search")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    if use_vector_search {
        if query.is_empty() {
            return Err("'query' is required when use_vector_search=true".to_string());
        }

        let mut remapped = args.clone();
        remapped["query"] = Value::String(query);
        remapped["tags"] = serde_json::to_value(&tags).unwrap_or(Value::Array(vec![]));
        return semantic_search_decisions(&remapped, workspace_roots);
    }

    if query.is_empty() && tags.len() == 1 {
        let entries = memory::memory().search_by_tag(&tags[0])?;
        return serde_json::to_string(&entries).map_err(|e| format!("Serialisation error: {e}"));
    }

    let query_lc = query.to_lowercase();
    let tag_filters_lc: Vec<String> = tags.iter().map(|tag| tag.to_lowercase()).collect();

    let entries = memory::memory().list_all()?;
    let filtered: Vec<_> = entries
        .into_iter()
        .filter(|entry| {
            if !tag_filters_lc.is_empty() {
                let entry_tags: Vec<String> = entry.tags.iter().map(|t| t.to_lowercase()).collect();
                let has_tag = tag_filters_lc
                    .iter()
                    .any(|needle| entry_tags.iter().any(|tag| tag == needle));
                if !has_tag {
                    return false;
                }
            }

            if !query_lc.is_empty() {
                let haystack = format!(
                    "{} {} {}",
                    entry.key.to_lowercase(),
                    entry.value.to_lowercase(),
                    entry.tags.join(" ").to_lowercase()
                );
                if !haystack.contains(&query_lc) {
                    return false;
                }
            }

            true
        })
        .collect();

    serde_json::to_string(&filtered).map_err(|e| format!("Serialisation error: {e}"))
}

fn context_preflight(args: &Value) -> Result<String, String> {
    let current_task = args["current_task"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'current_task' is required and must be a non-empty string")?;

    let mem = memory::memory();
    let results = mem.semantic_search(current_task, 5)?;

    if results.is_empty() {
        return Ok(
            "No relevant prior context found. Proceed with standard instructions.".to_string(),
        );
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
        Some(entry) => {
            serde_json::to_string(&entry).map_err(|e| format!("Serialisation error: {e}"))
        }
        None => Err(format!("No memory entry found for key '{key}'")),
    }
}

fn semantic_search_decisions(args: &Value, workspace_roots: &[PathBuf]) -> Result<String, String> {
    let mut remapped = args.clone();
    if let Some(project_path) = args.get("project_path").and_then(|v| v.as_str()) {
        remapped["project_path"] = Value::String(cortex_act::act::pathing::resolve_path_string(
            workspace_roots,
            project_path,
        ));
    }
    let top_k = args
        .get("top_k")
        .cloned()
        .or_else(|| args.get("limit").cloned());
    if let Some(top_k) = top_k {
        remapped["top_k"] = top_k;
    }

    cortex_act::act::memory_retriever::run(&remapped)
        .map_err(|e| format!("cortex_memory_search failed: {e}"))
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

    serde_json::to_string(&entries).map_err(|e| format!("Serialisation error: {e}"))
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
            handler: ToolHandler::Sync(memory_handler),
            is_mutation: false,
            is_rules_reader: false,
        },
        // ── cortex_memory_manager ────────────────────────────────────────
        CortexTool {
            name: "cortex_memory_manager".to_string(),
            schema: json!({
                "name": "cortex_memory_manager",
                "description": "Router tool for memory CRUD operations. Select an action from the enum and provide the corresponding parameters. Actions: store, retrieve, delete, list.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "action": {
                            "type": "string",
                            "enum": ["store", "retrieve", "delete", "list"],
                            "description": "store: persist a memory entry. retrieve: fetch one entry by key. delete: remove a key. list: list all entries."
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
                        "tags": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Classification tags for action='store'."
                        }
                    },
                    "required": ["action"]
                }
            }),
            handler: ToolHandler::Sync(memory_handler),
            is_mutation: true,
            is_rules_reader: true,
        },
        // ── cortex_memory_search ───────────────────────────────────────
        CortexTool {
            name: "cortex_memory_search".to_string(),
            schema: json!({
                "name": "cortex_memory_search",
                "description": "Unified memory search tool. Supports keyword/tag filtering and optional vector search routing.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Optional keyword query. Required when use_vector_search=true."
                        },
                        "tags": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Optional tag filters. At least one matching tag is required."
                        },
                        "use_vector_search": {
                            "type": "boolean",
                            "description": "When true, route to vector-backed decision search.",
                            "default": false
                        },
                        "project_path": {
                            "type": "string",
                            "description": "Optional project path filter (vector mode)."
                        },
                        "start_date": {
                            "type": "string",
                            "description": "Optional ISO-8601 lower time bound (vector mode)."
                        },
                        "end_date": {
                            "type": "string",
                            "description": "Optional ISO-8601 upper time bound (vector mode)."
                        },
                        "top_k": {
                            "type": "integer",
                            "description": "Optional max results for vector mode. Default 5.",
                            "default": 5
                        }
                    }
                }
            }),
            handler: ToolHandler::Sync(memory_handler),
            is_mutation: false,
            is_rules_reader: true,
        },
    ]
}
