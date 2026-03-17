//! Memory tools exposed to the AI agent via MCP (Phase 37).
//!
//! | Tool                    | What it does                                        |
//! |-------------------------|-----------------------------------------------------|
//! | `cortex_memory_store`   | Persist a key-value entry with optional tags.       |
//! | `cortex_memory_retrieve`| Retrieve a single entry by exact key.               |
//! | `cortex_memory_search`  | Full-text tag search; returns all matching entries. |
//! | `cortex_memory_delete`  | Remove an entry by key.                             |
//! | `cortex_memory_list`    | List all stored entries for inspection.             |
//! | `cortex_memory_semantic_search` | ANN search over value embeddings.          |
//! | `cortex_context_preflight` | Pull relevant prior context at task start.      |

use std::path::PathBuf;

use serde_json::{Value, json};

use super::registry::{CortexTool, ToolHandler};
use crate::memory;

// ── Handler ───────────────────────────────────────────────────────────────────

pub fn memory_handler(
    name: &str,
    args: &Value,
    _workspace_roots: &[PathBuf],
    _workspace_names: &[String],
) -> Result<String, String> {
    match name {
        "cortex_context_preflight" => context_preflight(args),
        "cortex_memory_store"    => store(args),
        "cortex_memory_retrieve" => retrieve(args),
        "cortex_memory_search"   => search(args),
        "cortex_memory_semantic_search" => semantic_search(args),
        "cortex_memory_delete"   => delete(args),
        "cortex_memory_list"     => list(),
        _ => Err(format!("Unknown memory tool: {name}")),
    }
}

// ── Tool implementations ──────────────────────────────────────────────────────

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

    let value = args["value"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'value' is required and must be a non-empty string")?;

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
    let tag = args["tag"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'tag' is required")?;

    let entries = memory::memory().search_by_tag(tag)?;

    if entries.is_empty() {
        return Ok(format!("No memory entries found with tag '{tag}'"));
    }

    serde_json::to_string(&entries)
        .map_err(|e| format!("Serialisation error: {e}"))
}

fn semantic_search(args: &Value) -> Result<String, String> {
    let query = args["query"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'query' is required")?;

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

        // ── cortex_memory_store ───────────────────────────────────────────
        CortexTool {
            name: "cortex_memory_store".to_string(),
            schema: json!({
                "name": "cortex_memory_store",
                "description": "Persist a long-term memory entry that survives context-window resets. \
                    Use this to remember architectural decisions, user preferences, successful \
                    commands, project conventions, or any knowledge the agent should retain \
                    across sessions. Entries are retrievable by key or by tag.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "key": {
                            "type": "string",
                            "description": "Unique identifier for this memory entry (e.g. \
                                'user.prefers_tabs', 'arch.decision.db_choice', \
                                'cmd.deploy_frontend')."
                        },
                        "value": {
                            "type": "string",
                            "description": "The content to remember. Can be plain text, Markdown, \
                                or a JSON-encoded structured object."
                        },
                        "tags": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Optional classification tags for later retrieval via \
                                cortex_memory_search (e.g. [\"preference\", \"rust\", \"deploy\"])."
                        }
                    },
                    "required": ["key", "value"]
                }
            }),
            handler:       ToolHandler::Sync(memory_handler),
            is_mutation:   true,
            is_rules_reader: false,
        },

        // ── cortex_memory_retrieve ────────────────────────────────────────
        CortexTool {
            name: "cortex_memory_retrieve".to_string(),
            schema: json!({
                "name": "cortex_memory_retrieve",
                "description": "Retrieve a single long-term memory entry by its exact key. \
                    Returns the stored value, tags, and timestamp. \
                    Use cortex_memory_search to find entries by tag when the exact key is unknown.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "key": {
                            "type": "string",
                            "description": "The exact key to look up."
                        }
                    },
                    "required": ["key"]
                }
            }),
            handler:       ToolHandler::Sync(memory_handler),
            is_mutation:   false,
            is_rules_reader: false,
        },

        // ── cortex_memory_search ──────────────────────────────────────────
        CortexTool {
            name: "cortex_memory_search".to_string(),
            schema: json!({
                "name": "cortex_memory_search",
                "description": "Search long-term memory for all entries that carry a specific tag. \
                    Returns all matching entries sorted by last-updated time (newest first). \
                    Useful for 'what do I know about X?' style recall at the start of a session.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "tag": {
                            "type": "string",
                            "description": "Tag to search for (e.g. 'rust', 'preference', 'deploy')."
                        }
                    },
                    "required": ["tag"]
                }
            }),
            handler:       ToolHandler::Sync(memory_handler),
            is_mutation:   false,
            is_rules_reader: false,
        },

        // ── cortex_memory_semantic_search ───────────────────────────────
        CortexTool {
            name: "cortex_memory_semantic_search".to_string(),
            schema: json!({
                "name": "cortex_memory_semantic_search",
                "description": "Run semantic search over long-term memory using native model2vec embeddings and LanceDB ANN. \
                    Returns the nearest memory entries by embedding distance, which is useful when the exact key \
                    or tag is unknown but the concept is similar.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Natural-language query to embed and search for similar memories."
                        },
                        "limit": {
                            "type": "number",
                            "description": "Maximum number of semantic matches to return. Defaults to 3."
                        }
                    },
                    "required": ["query"]
                }
            }),
            handler:       ToolHandler::Sync(memory_handler),
            is_mutation:   false,
            is_rules_reader: false,
        },

        // ── cortex_memory_delete ──────────────────────────────────────────
        CortexTool {
            name: "cortex_memory_delete".to_string(),
            schema: json!({
                "name": "cortex_memory_delete",
                "description": "Permanently delete a long-term memory entry by key. \
                    Use when a stored fact is no longer relevant or has been superseded.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "key": {
                            "type": "string",
                            "description": "The exact key of the memory entry to remove."
                        }
                    },
                    "required": ["key"]
                }
            }),
            handler:       ToolHandler::Sync(memory_handler),
            is_mutation:   true,
            is_rules_reader: false,
        },

        // ── cortex_memory_list ────────────────────────────────────────────
        CortexTool {
            name: "cortex_memory_list".to_string(),
            schema: json!({
                "name": "cortex_memory_list",
                "description": "List all entries currently stored in long-term memory. \
                    Returns key, value preview, tags, and last-updated timestamp for each entry. \
                    Useful for a full inventory review at the start of a session.",
                "inputSchema": {
                    "type": "object",
                    "properties": {}
                }
            }),
            handler:       ToolHandler::Sync(memory_handler),
            is_mutation:   false,
            is_rules_reader: false,
        },
    ]
}
