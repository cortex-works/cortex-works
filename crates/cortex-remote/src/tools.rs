//! # tools — cortex-remote tool registry
//!
//! Every tool available to remote MCP clients is defined and implemented here.
//! Adding a new tool requires:
//!   1. A new entry in [`list`] (schema for `tools/list`).
//!   2. A new branch in [`dispatch`] that calls the implementation.
//!
//! ## Return convention
//!
//! Every tool returns `Result<Vec<Value>>` where each `Value` is an MCP content
//! item of the form `{"type": "text", "text": "…"}` or
//! `{"type": "image", "data": "<base64>", "mimeType": "image/png"}`.
//!
//! ## Tool index
//!
//! | Tool                              | Category       | Description                                    |
//! |-----------------------------------|----------------|------------------------------------------------|
//! | `execute_command`                 | Shell          | Run a command (host or container), cwd + timeout |
//! | `cortex_remote_spawn_background`  | Shell          | Start a long-lived command; returns job_id     |
//! | `cortex_remote_check_job`         | Shell          | Poll a background job; flush its log output    |
//! | `cortex_remote_kill_job`          | Shell          | Kill a background job and free its memory      |
//! | `cortex_remote_take_screenshot`   | Vision         | Capture display; returns image + scale hint    |
//! | `cortex_remote_type_keyboard`     | Input          | Type raw Unicode text                          |
//! | `cortex_remote_press_key`         | Input          | Send a special key with modifiers              |
//! | `cortex_remote_click_mouse`       | Input          | Click at logical screen coordinates            |
//! | `cortex_remote_fs_read`           | File Transfer  | Read a file → base64 (max 5 MB)               |
//! | `cortex_remote_fs_write`          | File Transfer  | Write base64 → file (max 5 MB, binary-safe)   |
//! | `cortex_remote_fs_read_chunk`     | File Transfer  | Read a file chunk → base64 + eof flag         |
//! | `cortex_remote_fs_write_chunk`    | File Transfer  | Stream a file chunk-by-chunk to disk          |
//! | `cortex_remote_capture_sequence`  | Vision         | Capture a UI sequence → single storyboard JPEG |
//! | `cortex_remote_get_profile`       | Identity       | Return OS/arch/hostname/capabilities           |
//! | `cortex_code_explorer`            | AST / Read     | Workspace topology, map overview, deep slice   |
//! | `cortex_symbol_analyzer`          | AST / Read     | Symbol read, usages, blast radius              |
//! | `cortex_act_edit_ast`             | ACT / Write    | Symbol-level code edits (Rust/TS/Python)       |
//! | `cortex_act_auto_fix`             | ACT / Write    | AST edit + auto-lint + optional repair loop    |
//! | `cortex_act_edit_data_graph`      | ACT / Write    | JSONPath JSON/YAML structural edits            |
//! | `cortex_act_edit_markup`          | ACT / Write    | Markdown/HTML/XML structural edits             |
//! | `cortex_act_shell_exec`           | ACT / Write    | Bounded shell + compiler diagnostics           |
//! | `cortex_fs_manage`                | ACT / Write    | write/patch/mkdir/delete/rename/move/copy      |
//! | `cortex_semantic_code_search`     | DB / Search    | Concept-based semantic search (vector index)   |
//! | `cortex_search_exact`             | DB / Search    | Regex/ripgrep-style exact search               |
//! | `cortex_remote_discover_projects` | Mesh Discovery | Auto-discover git repos on the remote machine  |
//! | `cortex_scout_fetch`              | Scout / Web    | Fetch a URL from the remote node's perspective |
//! | `cortex_scout_web_search`         | Scout / Web    | Multi-engine web search from the remote node   |
//! | `cortex_scout_visual`             | Scout / Web    | Screenshot a URL (headless browser)            |
//! | `cortex_scout_human_auth`         | Scout / Web    | HITL browser session for CAPTCHA / login walls |
//! | `cortex_scout_proxy`              | Scout / Web    | Proxy management (grab/list/switch/test)       |
//! | `cortex_scout_crawl`              | Scout / Web    | Crawl a site's link structure                  |
//! | `cortex_scout_deep_research`      | Scout / Web    | Multi-hop search + scrape + summarise          |
//! | `cortex_remote_build_index`       | DB / Index     | Build/update the LanceDB semantic code index   |

use std::{
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

use tokio::sync::oneshot;

use anyhow::{Result, bail};
use base64::{Engine, engine::general_purpose};
use cortex_ast::server::ServerState as AstState;
use dashmap::DashMap;
use serde_json::{Value, json};
use tokio::process::Command as TokioCommand;

// ── Background job registry ───────────────────────────────────────────────────

#[derive(Debug, Clone)]
enum JobStatus {
    Running,
    Exited(i32),
    Killed,
}

struct Job {
    /// Accumulated stdout + stderr lines.  Flushed to the caller on each
    /// `cortex_remote_check_job` call so logs aren't re-sent.
    log: Arc<Mutex<String>>,
    /// Current execution state.
    status: Arc<Mutex<JobStatus>>,
    /// One-shot kill channel.  Sending on this signals the wait task to kill
    /// the child process.  Wrapped in `Mutex<Option<…>>` so it can be taken
    /// out (consumed by `send()`) without requiring `&mut Job`.
    kill_tx: Mutex<Option<oneshot::Sender<()>>>,
}

/// Process-lifetime registry of background jobs, keyed by UUID job_id.
static JOBS: LazyLock<DashMap<String, Job>> = LazyLock::new(DashMap::new);

// ── Tool registry ─────────────────────────────────────────────────────────────

/// Returns the JSON schema for every tool exposed by this server.
/// Used verbatim in the `tools/list` MCP response.
pub fn list() -> Vec<Value> {
    vec![
        // ── Shell execution ─────────────────────────────────────────────────
        json!({
            "name": "execute_command",
            "description": "Execute a shell command on the remote host OS (or inside a Docker container) and return the combined stdout/stderr.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": {
                        "type": "string",
                        "description": "The shell command to execute (sh -c on Unix/container, cmd.exe /C on Windows host)."
                    },
                    "container_name": {
                        "type": "string",
                        "description": "Optional Docker container name or ID. When set, the command runs via 'docker exec' inside that container."
                    },
                    "cwd": {
                        "type": "string",
                        "description": "Optional working directory. For host commands sets cwd; for container commands sets the -w flag on docker exec."
                    },
                    "timeout_secs": {
                        "type": "integer",
                        "description": "Hard timeout in seconds. The process is killed if it exceeds this. Default: 30."
                    }
                },
                "required": ["command"]
            }
        }),
        json!({
            "name": "cortex_remote_spawn_background",
            "description": "Start a long-running command in the background (e.g. a dev server or build). Returns a job_id immediately without waiting for the command to finish. Use cortex_remote_check_job to read its output.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": {
                        "type": "string",
                        "description": "The shell command to run in the background."
                    },
                    "container_name": {
                        "type": "string",
                        "description": "Optional Docker container to run the command inside."
                    },
                    "cwd": {
                        "type": "string",
                        "description": "Optional working directory (host path or container path)."
                    }
                },
                "required": ["command"]
            }
        }),
        json!({
            "name": "cortex_remote_check_job",
            "description": "Check the status of a background job and retrieve any new log output since the last check. The log is flushed after each call. The job is automatically removed from the registry once it has exited.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "job_id": {
                        "type": "string",
                        "description": "The job_id returned by cortex_remote_spawn_background."
                    }
                },
                "required": ["job_id"]
            }
        }),
        json!({
            "name": "cortex_remote_kill_job",
            "description": "Kill a running background job immediately and remove it from the registry, freeing all associated memory. Safe to call on already-exited jobs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "job_id": {
                        "type": "string",
                        "description": "The job_id returned by cortex_remote_spawn_background."
                    }
                },
                "required": ["job_id"]
            }
        }),
        // ── Computer Use — vision ───────────────────────────────────────────
        json!({
            "name": "cortex_remote_take_screenshot",
            "description": "Capture a display and return a Base64-encoded PNG plus a scaling hint. Always read the scaling hint before calling cortex_remote_click_mouse.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "monitor_index": {
                        "type": "integer",
                        "description": "Zero-based index of the monitor to capture. Default: 0 (primary)."
                    }
                }
            }
        }),
        // ── Computer Use — keyboard (text) ──────────────────────────────────
        json!({
            "name": "cortex_remote_type_keyboard",
            "description": "Type a Unicode text string on the remote host using the system keyboard.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": {
                        "type": "string",
                        "description": "The text to type."
                    },
                    "press_enter": {
                        "type": "boolean",
                        "description": "If true, simulate pressing the Return key after typing. Default: false."
                    }
                },
                "required": ["text"]
            }
        }),
        // ── Computer Use — keyboard (special keys + modifiers) ──────────────
        json!({
            "name": "cortex_remote_press_key",
            "description": "Send a special key (with optional modifier keys) on the remote host. Use this for shortcuts like Ctrl+C, Cmd+S, arrow keys, Escape, Tab, etc.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "key": {
                        "type": "string",
                        "description": "The key to press. Supported values: Return, Backspace, Tab, Escape, Space, Delete, Home, End, PageUp, PageDown, UpArrow, DownArrow, LeftArrow, RightArrow, F1–F12, a–z, A–Z, 0–9."
                    },
                    "modifiers": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional modifier keys to hold while pressing the key. Values: Control, Shift, Alt, Meta (Cmd on macOS / Win key on Windows)."
                    }
                },
                "required": ["key"]
            }
        }),
        // ── Computer Use — mouse ────────────────────────────────────────────
        json!({
            "name": "cortex_remote_click_mouse",
            "description": "Move the mouse to LOGICAL screen coordinates (x, y) and click. Always use the logical dimensions from take_screenshot's scaling hint.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "x": { "type": "integer", "description": "Logical screen X coordinate." },
                    "y": { "type": "integer", "description": "Logical screen Y coordinate." },
                    "button": {
                        "type": "string",
                        "enum": ["left", "right", "middle"],
                        "description": "Mouse button to click. Default: left."
                    }
                },
                "required": ["x", "y"]
            }
        }),
        // ── File Transfer ───────────────────────────────────────────────────
        json!({
            "name": "cortex_remote_fs_read",
            "description": "Read a file on the remote machine and return its contents as a Base64-encoded string. Binary-safe. Files larger than 5 MB are rejected — use execute_command with scp/curl for large transfers.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Absolute or relative path to the file to read."
                    }
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "cortex_remote_fs_write",
            "description": "Write a Base64-encoded payload to a file on the remote machine. Creates parent directories if needed. Binary-safe. Maximum decoded size is 5 MB.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Absolute or relative path to write."
                    },
                    "content_base64": {
                        "type": "string",
                        "description": "Base64-encoded file contents to write."
                    }
                },
                "required": ["path", "content_base64"]
            }
        }),
        json!({
            "name": "cortex_remote_fs_read_chunk",
            "description": "Read a chunk of a file on the remote machine without loading the entire file into memory. Returns Base64 content plus an eof flag. Maximum chunk_size is 1 MB.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Absolute or relative path to the file to read."
                    },
                    "offset": {
                        "type": "integer",
                        "description": "Byte offset to start reading from.",
                        "minimum": 0
                    },
                    "chunk_size": {
                        "type": "integer",
                        "description": "Number of bytes to read (max 1048576).",
                        "minimum": 1,
                        "maximum": 1048576
                    }
                },
                "required": ["path", "offset", "chunk_size"]
            }
        }),
        json!({
            "name": "cortex_remote_fs_write_chunk",
            "description": "Write one Base64-decoded chunk to a file on the remote machine. When append=false, the file is truncated/created; when append=true, the chunk is appended. Use this to stream large binaries without RAM spikes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Absolute or relative path to write."
                    },
                    "content_base64": {
                        "type": "string",
                        "description": "Base64-encoded chunk contents."
                    },
                    "append": {
                        "type": "boolean",
                        "description": "Append this chunk instead of truncating/creating the file.",
                        "default": false
                    }
                },
                "required": ["path", "content_base64"]
            }
        }),
        // ── Visual sequence capture ─────────────────────────────────────────
        json!({
            "name": "cortex_remote_capture_sequence",
            "description": "Capture a sequence of screenshots over a time window and stitch them into a single storyboard JPEG. This gives one image token payload with temporal UI context.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "duration_secs": {
                        "type": "integer",
                        "description": "Total recording duration in seconds (1–5).",
                        "default": 3,
                        "minimum": 1,
                        "maximum": 5
                    },
                    "interval_ms": {
                        "type": "integer",
                        "description": "Milliseconds between frames (minimum 200).",
                        "default": 1000,
                        "minimum": 200
                    },
                    "monitor_index": {
                        "type": "integer",
                        "description": "Zero-based monitor index (default 0).",
                        "default": 0
                    }
                },
                "required": []
            }
        }),
        // ── Node identity ───────────────────────────────────────────────────
        json!({
            "name": "cortex_remote_get_profile",
            "description": "Return a JSON profile of the remote host: OS, architecture, hostname, and a capabilities list (shell, docker, screen_capture, mouse_keyboard, fs_transfer).",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        }),
        // ── Code Intelligence: AST read-only tools ──────────────────────────
        json!({
            "name": "cortex_code_explorer",
            "description": "Map an unfamiliar repo, inspect workspace topology, deep-slice relevant files, or emit a signatures-only skeleton. Start with workspace_topology or map_overview for orientation; use deep_slice when you need bodies.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["workspace_topology", "map_overview", "deep_slice", "skeleton"], "description": "workspace_topology: low-token workspace summary. map_overview: symbol map of one or more dirs. deep_slice: token-budgeted XML with bodies. skeleton: signatures-only YAML." },
                    "repoPath": { "type": "string", "description": "Absolute path to the project root on the remote machine." },
                    "target_dirs": { "type": "array", "items": { "type": "string" }, "description": "(map_overview, skeleton) One or more directories to analyze." },
                    "target_dir": { "type": "string", "description": "Deprecated singular form of target_dirs." },
                    "search_filter": { "type": "string", "description": "(map_overview) Case-insensitive substring filter." },
                    "max_chars": { "type": "integer", "description": "Max output chars. Default 8000." },
                    "ignore_gitignore": { "type": "boolean", "description": "(map_overview) Include git-ignored files." },
                    "exclude": { "type": "array", "items": { "type": "string" }, "description": "Directory names to skip." },
                    "target": { "type": "string", "description": "(deep_slice) Relative path to file or directory." },
                    "budget_tokens": { "type": "integer", "description": "(deep_slice) Token budget. Default 32000." },
                    "skeleton_only": { "type": "boolean", "description": "(deep_slice) Strip function bodies, return signatures only." },
                    "query": { "type": "string", "description": "(deep_slice) Semantic query for vector-ranked file selection." },
                    "single_file": { "type": "boolean", "description": "(deep_slice) Return only the exact target file." },
                    "only_dirs": { "type": "array", "items": { "type": "string" }, "description": "(deep_slice) Restrict semantic search to these dirs." },
                    "max_files": { "type": "integer", "description": "(skeleton) Max source files to include." },
                    "extensions": { "type": "array", "items": { "type": "string" }, "description": "(skeleton) File extensions to include (e.g. ['rs','ts'])." }
                },
                "required": ["action"]
            }
        }),
        json!({
            "name": "cortex_symbol_analyzer",
            "description": "Exact symbol analysis: read source, find usages, find implementations, blast radius, and propagation checklist. Use when you know the symbol name.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["read_source", "find_usages", "find_implementations", "blast_radius", "propagation_checklist"], "description": "read_source: read symbol body. find_usages: scan for callsites. find_implementations: locate trait/interface impls. blast_radius: change impact before rename/delete. propagation_checklist: shared type update plan." },
                    "repoPath": { "type": "string", "description": "Absolute path to the project root on the remote machine." },
                    "symbol_name": { "type": "string", "description": "Target symbol name (exact, no regex)." },
                    "path": { "type": "string", "description": "(read_source) Source file path. Required." },
                    "symbol_names": { "type": "array", "items": { "type": "string" }, "description": "(read_source) Batch: extract multiple symbols from path." },
                    "target_dir": { "type": "string", "description": "Scope directory ('.' = whole repo). Required for find_usages/blast_radius." },
                    "skeleton_only": { "type": "boolean", "description": "(read_source) Return signatures only." },
                    "max_chars": { "type": "integer", "description": "Max output chars. Default 8000." },
                    "aliases": { "type": "array", "items": { "type": "string" }, "description": "(propagation_checklist) Alternative names across language boundaries." },
                    "only_dir": { "type": "string", "description": "(propagation_checklist) Restrict scan to this subdir." }
                },
                "required": ["action"]
            }
        }),
        // ── Code Intelligence: ACT mutating tools ───────────────────────────
        json!({
            "name": "cortex_act_edit_ast",
            "description": "Edit Rust, TypeScript, or Python by symbol name instead of line number. Replaces or deletes whole symbols such as functions, structs, classes, or methods.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "Absolute path to the source file on the remote machine." },
                    "edits": {
                        "type": "array",
                        "description": "Edits to apply.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "target": { "type": "string", "description": "Symbol name or 'kind:name' (e.g. 'login' or 'function:login')." },
                                "action": { "type": "string", "enum": ["replace", "delete"] },
                                "code":   { "type": "string", "description": "Full replacement source (required for replace)." }
                            },
                            "required": ["target", "action"]
                        }
                    },
                    "repoPath": { "type": "string", "description": "Absolute path to the project root. Used to resolve workspace-relative paths." }
                },
                "required": ["file", "edits"]
            }
        }),
        json!({
            "name": "cortex_act_auto_fix",
            "description": "Apply an AST symbol edit, run a fast syntax/compile check, and if lint fails ask an LLM for a corrected replacement before retrying up to three times.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "Absolute path to the source file on the remote machine." },
                    "edits": {
                        "type": "array",
                        "description": "Same edit payload as cortex_act_edit_ast.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "target": { "type": "string", "description": "Symbol name or 'kind:name' (e.g. 'login' or 'function:login')." },
                                "action": { "type": "string", "enum": ["replace", "delete"] },
                                "code":   { "type": "string", "description": "Full replacement source (required for replace)." }
                            },
                            "required": ["target", "action"]
                        }
                    },
                    "repoPath": { "type": "string", "description": "Absolute path to the project root. Used to resolve workspace-relative paths." },
                    "llm_url": { "type": "string", "description": "Optional override URL for the LLM chat completions endpoint. If omitted, uses cached Fleet inference config." }
                },
                "required": ["file", "edits"]
            }
        }),
        json!({
            "name": "cortex_act_edit_data_graph",
            "description": "Structural JSON and YAML edits via JSONPath-like targets. Preserves surrounding formatting/comments.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "Absolute path to the JSON or YAML file." },
                    "edits": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "target": { "type": "string", "description": "JSONPath-like target (e.g. '$.key[0].nested')." },
                                "action": { "type": "string", "enum": ["set", "delete", "replace"] },
                                "value":  { "type": "string", "description": "New value (required for set/replace)." }
                            },
                            "required": ["target", "action"]
                        }
                    },
                    "repoPath": { "type": "string", "description": "Absolute path to the project root." }
                },
                "required": ["file", "edits"]
            }
        }),
        json!({
            "name": "cortex_act_edit_markup",
            "description": "Structural Markdown, HTML, and XML edits by section or node target.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "Absolute path to the markup file." },
                    "edits": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "target": { "type": "string", "description": "Type:Value target (e.g. 'heading:Setup', 'tag:div', 'id:app')." },
                                "action": { "type": "string", "enum": ["replace", "delete", "insert_before", "insert_after"] },
                                "code":   { "type": "string", "description": "Content to insert or replace with." }
                            },
                            "required": ["target", "action"]
                        }
                    },
                    "repoPath": { "type": "string", "description": "Absolute path to the project root." }
                },
                "required": ["file", "edits"]
            }
        }),
        json!({
            "name": "cortex_act_shell_exec",
            "description": "Run a bounded shell command synchronously on the remote machine with optional compiler diagnostics. For long-running processes use cortex_remote_spawn_background instead.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command":         { "type": "string",  "description": "Shell command to run." },
                    "cwd":             { "type": "string",  "description": "Absolute working directory on the remote machine." },
                    "timeout_secs":    { "type": "integer", "description": "Hard timeout in seconds. Default 30.", "default": 30 },
                    "run_diagnostics": { "type": "boolean", "description": "When true, auto-detect manifest and run the correct compiler check (cargo/tsc/etc). Ignores command.", "default": false },
                    "problem_matcher": { "type": "string",  "description": "Named error extractor (e.g. 'cargo', 'tsc'). Returns structured JSON on failure." },
                    "repoPath":        { "type": "string",  "description": "Absolute path to the project root." }
                }
            }
        }),
        json!({
            "name": "cortex_fs_manage",
            "description": "Write, patch, create, delete, rename, move, or copy files and directories on the remote machine.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action":   { "type": "string", "enum": ["write", "patch", "mkdir", "delete", "rename", "move", "copy"], "description": "Operation to perform." },
                    "paths":    { "type": "array", "items": { "type": "string" }, "description": "Absolute paths. For write/patch use paths[0]. For rename/move/copy use paths[0]=source, paths[1]=destination. For delete/mkdir pass multiple paths." },
                    "content":  { "type": "string", "description": "File content (required for write)." },
                    "type":     { "type": "string", "enum": ["env", "ini", "kv"], "description": "Key-value format (required for patch)." },
                    "target":   { "type": "string", "description": "Key name to modify (required for patch)." },
                    "value":    { "description": "New value (required for patch action=set)." },
                    "repoPath": { "type": "string", "description": "Absolute path to the project root." }
                },
                "required": ["action"]
            }
        }),
        // ── Mesh Discovery ──────────────────────────────────────────────────
        json!({
            "name": "cortex_remote_discover_projects",
            "description": "Scan the remote machine to auto-discover all code repositories and project roots. Useful when you first connect to a node and need to find where the code is located.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "base_dir": {
                        "type": "string",
                        "description": "Directory to start scanning from. Defaults to $HOME (or the process working directory if $HOME is unset)."
                    },
                    "max_depth": {
                        "type": "integer",
                        "description": "Maximum directory recursion depth (1–5). Default 3.",
                        "default": 3,
                        "minimum": 1,
                        "maximum": 5
                    }
                }
            }
        }),
        // ── Scout: intranet/web intelligence (run from the remote node's network) ──
        json!({
            "name": "cortex_scout_fetch",
            "description": "Fetch a URL from the remote node's network perspective. Useful for accessing internal VPC endpoints, intranet docs, private APIs, or any URL reachable only from this machine. Retry with use_proxy=true on 403/429.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url":                       { "type": "string",  "description": "URL to fetch." },
                    "urls":                      { "type": "array", "items": { "type": "string" }, "description": "Batch: fetch multiple URLs in parallel." },
                    "use_proxy":                 { "type": "boolean", "default": false },
                    "quality_mode":              { "type": "string",  "enum": ["balanced", "aggressive", "high"] },
                    "output_format":             { "type": "string",  "enum": ["text", "json", "clean_json"] },
                    "query":                     { "type": "string" },
                    "strict_relevance":          { "type": "boolean", "default": false },
                    "relevance_threshold":       { "type": "number",  "default": 0.35 },
                    "max_chars":                 { "type": "integer" },
                    "extract_app_state":         { "type": "boolean", "default": false },
                    "extract_relevant_sections": { "type": "boolean", "default": false },
                    "section_limit":             { "type": "integer", "default": 5 },
                    "extraction_schema":         { "type": "object" },
                    "max_concurrent":            { "type": "integer", "default": 3 }
                }
            }
        }),
        json!({
            "name": "cortex_scout_web_search",
            "description": "Multi-engine web search (Google/Bing/DDG/Brave) from the remote node's network. Returns URLs + snippets or structured JSON with scraped content.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query":         { "type": "string" },
                    "max_results":   { "type": "integer", "default": 10 },
                    "output_format": { "type": "string",  "enum": ["url_list", "json_summary"], "default": "url_list" },
                    "engines":       { "type": "string" },
                    "language":      { "type": "string" },
                    "safesearch":    { "type": "integer", "enum": [0, 1, 2] },
                    "time_range":    { "type": "string",  "enum": ["day", "week", "month", "year"] },
                    "use_proxy":     { "type": "boolean", "default": false },
                    "snippet_chars": { "type": "integer" }
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "cortex_scout_visual",
            "description": "Screenshot a URL using a headless browser on the remote node and return visual analysis. Use to confirm login forms/CAPTCHAs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url":           { "type": "string" },
                    "proxy_url":     { "type": "string" },
                    "width":         { "type": "integer", "default": 1280 },
                    "height":        { "type": "integer", "default": 800 },
                    "output_format": { "type": "string",  "enum": ["json", "text"], "default": "json" }
                },
                "required": ["url"]
            }
        }),
        json!({
            "name": "cortex_scout_human_auth",
            "description": "Open a real browser on the remote node for the user to solve CAPTCHA or log in. Call only after cortex_scout_visual confirms an auth wall.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url":                        { "type": "string" },
                    "instruction_message":        { "type": "string" },
                    "keep_open":                  { "type": "boolean", "default": false },
                    "auto_scroll":                { "type": "boolean", "default": false },
                    "challenge_grace_seconds":    { "type": "integer", "default": 5 },
                    "human_timeout_seconds":      { "type": "integer", "default": 1200 },
                    "max_chars":                  { "type": "integer", "default": 10000 },
                    "output_format":              { "type": "string",  "enum": ["text", "json"], "default": "json" },
                    "quality_mode":               { "type": "string",  "enum": ["balanced", "aggressive", "high"] },
                    "use_proxy":                  { "type": "boolean", "default": false }
                },
                "required": ["url"]
            }
        }),
        json!({
            "name": "cortex_scout_proxy",
            "description": "Manage proxies on the remote node (grab/list/switch/test). Call with action=grab when fetch/search returns 403 or 429, then retry with use_proxy=true.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action":          { "type": "string", "enum": ["grab", "list", "status", "switch", "test"] },
                    "limit":           { "type": "integer", "minimum": 1 },
                    "proxy_type":      { "type": "string",  "enum": ["http", "https", "socks5", "socks4"] },
                    "random":          { "type": "boolean", "default": false },
                    "force_new":       { "type": "boolean", "default": false },
                    "proxy_url":       { "type": "string" },
                    "target_url":      { "type": "string" }
                },
                "required": ["action"]
            }
        }),
        json!({
            "name": "cortex_scout_crawl",
            "description": "Crawl a site's link structure on the remote node's network to discover sub-pages. Returns found URLs with content summaries.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url":                { "type": "string" },
                    "max_depth":          { "type": "integer", "default": 3 },
                    "max_pages":          { "type": "integer", "default": 50 },
                    "max_concurrent":     { "type": "integer", "default": 5 },
                    "same_domain_only":   { "type": "boolean", "default": true },
                    "include_patterns":   { "type": "array",   "items": { "type": "string" } },
                    "exclude_patterns":   { "type": "array",   "items": { "type": "string" } },
                    "max_chars_per_page": { "type": "integer", "default": 5000 },
                    "quality_mode":       { "type": "string",  "enum": ["balanced", "aggressive", "high"] },
                    "use_proxy":          { "type": "boolean", "default": false }
                },
                "required": ["url"]
            }
        }),
        json!({
            "name": "cortex_scout_deep_research",
            "description": "Multi-hop search+scrape+summarise pipeline from the remote node's network (depth 1–3). Use for deep intranet research, API discovery, or internal wiki synthesis.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query":                { "type": "string" },
                    "depth":                { "type": "integer", "default": 1, "minimum": 1, "maximum": 3 },
                    "max_sources":          { "type": "integer", "default": 10, "minimum": 1, "maximum": 20 },
                    "max_chars_per_source": { "type": "integer", "default": 20000 },
                    "max_concurrent":       { "type": "integer", "default": 3, "minimum": 1, "maximum": 10 },
                    "quality_mode":         { "type": "string",  "enum": ["balanced", "aggressive"] },
                    "relevance_threshold":  { "type": "number",  "default": 0.25, "minimum": 0.0, "maximum": 1.0 },
                    "use_proxy":            { "type": "boolean", "default": false }
                },
                "required": ["query"]
            }
        }),
        // ── DB: remote semantic index builder ─────────────────────────────
        json!({
            "name": "cortex_remote_build_index",
            "description": "Build or update the local LanceDB semantic code index for a specific project directory on the remote machine. You MUST run this after making significant code edits or when connecting to a fresh repository before using cortex_semantic_code_search.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": {
                        "type": "string",
                        "description": "Absolute path to the project root to index on the remote machine."
                    }
                },
                "required": ["project_path"]
            }
        }),
        // ── Code Intelligence: Database-backed search tools ─────────────────
        json!({
            "name": "cortex_semantic_code_search",
            "description": "Concept-based code search over the local semantic index on the remote machine. Use when you know the intent but not exact filenames or symbols. If the index is missing or stale, prefer cortex_search_exact or cortex_code_explorer.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query":          { "type": "string",  "description": "Natural-language description of the code you are looking for." },
                    "project_path":   { "type": "string",  "description": "Absolute path to the workspace root on the remote machine. Omit to search all indexed projects." },
                    "limit":          { "type": "integer", "description": "Max number of symbols to return. Default 5.", "default": 5 },
                    "extract_code":   { "type": "boolean", "description": "When true, inject exact code bodies — eliminates a follow-up cortex_code_explorer call. Default false.", "default": false },
                    "min_similarity": { "type": "number",  "description": "Minimum cosine similarity threshold [0.0-1.0]. Default 0.0.", "default": 0.0 }
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "cortex_search_exact",
            "description": "Regex search over source files on the remote machine (ripgrep-style, ignore-aware). Returns file paths and 1-based line numbers.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "regex_pattern":   { "type": "string",  "description": "Regex pattern to search for (Rust `regex` crate syntax)." },
                    "project_path":    { "type": "string",  "description": "Absolute path to the workspace root on the remote machine. Omit to use cwd." },
                    "file_extension":  { "type": "string",  "description": "Optional extension filter, e.g. 'rs', 'ts', '.py'." },
                    "include_pattern": { "type": "string",  "description": "Glob pattern to restrict which file paths are searched." },
                    "max_results":     { "type": "integer", "description": "Max matched lines (default 50, hard cap 500).", "default": 50 }
                },
                "required": ["regex_pattern"]
            }
        }),
    ]
}

/// Routes an incoming `tools/call` request to the appropriate tool implementation.
/// Returns a Vec of MCP content items ready to embed in the JSON-RPC response.
pub async fn dispatch(name: &str, arguments: &Value) -> Result<Vec<Value>> {
    match name {
        "execute_command" => execute_command(arguments).await,
        "cortex_remote_spawn_background" => spawn_background(arguments).await,
        "cortex_remote_check_job" => check_job(arguments).await,
        "cortex_remote_kill_job" => kill_job(arguments).await,
        "cortex_remote_take_screenshot" => take_screenshot(arguments).await,
        "cortex_remote_type_keyboard" => type_keyboard(arguments).await,
        "cortex_remote_press_key" => press_key(arguments).await,
        "cortex_remote_click_mouse" => click_mouse(arguments).await,
        "cortex_remote_fs_read" => fs_read(arguments).await,
        "cortex_remote_fs_write" => fs_write(arguments).await,
        "cortex_remote_fs_read_chunk" => fs_read_chunk(arguments).await,
        "cortex_remote_fs_write_chunk" => fs_write_chunk(arguments).await,
        "cortex_remote_capture_sequence" => capture_sequence(arguments).await,
        "cortex_remote_get_profile" => get_profile(arguments).await,
        "cortex_remote_discover_projects" => discover_projects(arguments).await,
        // ── Scout: intranet/web intelligence ────────────────────────────────────
        "cortex_scout_fetch"
        | "cortex_scout_web_search"
        | "cortex_scout_visual"
        | "cortex_scout_human_auth"
        | "cortex_scout_proxy"
        | "cortex_scout_crawl"
        | "cortex_scout_deep_research" => scout_tool_call(name, arguments).await,
        // ── DB: remote index builder ────────────────────────────────────────
        "cortex_remote_build_index" => build_index(arguments).await,
        // ── Code Intelligence: routed to embedded AST / ACT engines ────────
        "cortex_code_explorer" | "cortex_symbol_analyzer" | "cortex_chronos" => {
            ast_tool_call(name, arguments).await
        }
        "cortex_act_edit_ast"
        | "cortex_act_auto_fix"
        | "cortex_act_edit_data_graph"
        | "cortex_act_edit_markup"
        | "cortex_act_shell_exec"
        | "cortex_fs_manage"
        | "cortex_semantic_code_search"
        | "cortex_search_exact" => act_tool_call(name, arguments).await,
        other => bail!("Unknown tool: {other}"),
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Wraps a plain text result into the MCP content item format.
fn text_item(s: impl Into<String>) -> Vec<Value> {
    vec![json!({ "type": "text", "text": s.into() })]
}

fn json_text_item(value: Value) -> Result<Vec<Value>> {
    Ok(text_item(serde_json::to_string_pretty(&value)?))
}

fn resolve_workspace_context(args: &Value) -> (std::path::PathBuf, String) {
    let root = args
        .get("repoPath")
        .and_then(|v| v.as_str())
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    let ws_name = root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("workspace")
        .to_string();
    (root, ws_name)
}

async fn run_auto_linter_remote(
    file_path: &str,
    workspace_roots: &[std::path::PathBuf],
) -> Option<String> {
    use std::fs;
    use std::path::{Path, PathBuf};

    let path = Path::new(file_path.trim());
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let abs_file: PathBuf = if path.is_absolute() {
        path.to_path_buf()
    } else if let Some(rest) = file_path.trim().strip_prefix('[') {
        if let Some((_, tail)) = rest.split_once(']') {
            let tail = tail.trim_start_matches('/');
            workspace_roots
                .first()
                .map(|r| r.join(tail))
                .unwrap_or_else(|| path.to_path_buf())
        } else {
            path.to_path_buf()
        }
    } else {
        workspace_roots
            .first()
            .map(|r| r.join(path))
            .unwrap_or_else(|| path.to_path_buf())
    };

    let file_str = abs_file.to_string_lossy().to_string();
    let parent_dir = abs_file
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default();

    struct LinterSpec {
        bin: String,
        args: Vec<String>,
        cwd: PathBuf,
    }

    fn json_lookup_lint_command(root: &Path, ext: &str) -> Option<String> {
        let path = root.join(".cortex").join("config.json");
        let raw = fs::read_to_string(path).ok()?;
        let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
        let keys = [ext.to_string(), format!(".{ext}")];

        for key in &keys {
            let candidates = [
                value.get("lint_command").and_then(|v| v.get(key)),
                value.get("lint_commands").and_then(|v| v.get(key)),
                value
                    .get("lint")
                    .and_then(|v| v.get("commands"))
                    .and_then(|v| v.get(key)),
                value
                    .get("lint")
                    .and_then(|v| v.get("overrides"))
                    .and_then(|v| v.get(key)),
            ];
            for candidate in candidates {
                if let Some(command) = candidate.and_then(|v| v.as_str()) {
                    let command = command.trim();
                    if !command.is_empty() {
                        return Some(command.to_string());
                    }
                }
            }
        }
        None
    }

    fn toml_lookup_lint_command(root: &Path, ext: &str) -> Option<String> {
        let path = root.join("cortex.toml");
        let raw = fs::read_to_string(path).ok()?;
        let value: toml::Value = toml::from_str(&raw).ok()?;
        let keys = [ext.to_string(), format!(".{ext}")];

        for key in &keys {
            let candidates = [
                value.get("lint_command").and_then(|v| v.get(key)),
                value.get("lint_commands").and_then(|v| v.get(key)),
                value
                    .get("lint")
                    .and_then(|v| v.get("commands"))
                    .and_then(|v| v.get(key)),
                value
                    .get("lint")
                    .and_then(|v| v.get("overrides"))
                    .and_then(|v| v.get(key)),
            ];
            for candidate in candidates {
                if let Some(command) = candidate.and_then(|v| v.as_str()) {
                    let command = command.trim();
                    if !command.is_empty() {
                        return Some(command.to_string());
                    }
                }
            }
        }
        None
    }

    fn resolve_custom_lint_command(
        workspace_roots: &[PathBuf],
        ext: &str,
        abs_file: &Path,
    ) -> Option<(PathBuf, String)> {
        for root in workspace_roots {
            let cmd =
                json_lookup_lint_command(root, ext).or_else(|| toml_lookup_lint_command(root, ext));
            if let Some(command) = cmd {
                let expanded = command
                    .replace("{file}", &abs_file.to_string_lossy())
                    .replace("{ext}", ext)
                    .replace("{workspace}", &root.to_string_lossy());
                return Some((root.clone(), expanded));
            }
        }
        None
    }

    let spec = if let Some((root, command)) =
        resolve_custom_lint_command(workspace_roots, &ext, &abs_file)
    {
        #[cfg(target_os = "windows")]
        let spec = LinterSpec {
            bin: "cmd".to_string(),
            args: vec!["/C".to_string(), command],
            cwd: root,
        };
        #[cfg(not(target_os = "windows"))]
        let spec = LinterSpec {
            bin: "sh".to_string(),
            args: vec!["-c".to_string(), command],
            cwd: root,
        };
        spec
    } else {
        match ext.as_str() {
            "rs" => {
                let cargo_root = abs_file
                    .ancestors()
                    .skip(1)
                    .find(|p| p.join("Cargo.toml").exists())
                    .map(|p| p.to_path_buf())
                    .or_else(|| workspace_roots.first().cloned())
                    .unwrap_or_else(|| parent_dir.clone());
                LinterSpec {
                    bin: "cargo".to_string(),
                    args: vec![
                        "check".to_string(),
                        "--color".to_string(),
                        "never".to_string(),
                        "-q".to_string(),
                    ],
                    cwd: cargo_root,
                }
            }
            "ts" | "tsx" => {
                let ts_root = abs_file
                    .ancestors()
                    .skip(1)
                    .find(|p| p.join("tsconfig.json").exists())
                    .map(|p| p.to_path_buf())
                    .or_else(|| workspace_roots.first().cloned())
                    .unwrap_or_else(|| parent_dir.clone());
                LinterSpec {
                    bin: "tsc".to_string(),
                    args: vec!["--noEmit".to_string()],
                    cwd: ts_root,
                }
            }
            "py" => LinterSpec {
                bin: "python3".to_string(),
                args: vec!["-m".to_string(), "py_compile".to_string(), file_str],
                cwd: parent_dir,
            },
            _ => return None,
        }
    };

    const LINT_TIMEOUT: Duration = Duration::from_secs(10);
    const TIMEOUT_MSG: &str = "AUTO-LINT WARNING: Linter timed out after 10 seconds.";

    let run = TokioCommand::new(&spec.bin)
        .args(&spec.args)
        .current_dir(&spec.cwd)
        .output();

    match tokio::time::timeout(LINT_TIMEOUT, run).await {
        Err(_) => Some(TIMEOUT_MSG.to_string()),
        Ok(Err(_)) => None,
        Ok(Ok(output)) if output.status.success() => None,
        Ok(Ok(output)) => {
            let combined = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let snippet: String = combined.chars().take(500).collect();
            if snippet.trim().is_empty() {
                Some("(linter exited with errors but produced no output)".to_string())
            } else {
                Some(snippet)
            }
        }
    }
}

fn strip_code_fences(raw: &str) -> String {
    let trimmed = raw.trim();
    if !trimmed.starts_with("```") {
        return trimmed.to_string();
    }

    let mut lines = trimmed.lines();
    let _ = lines.next();
    let mut body = Vec::new();
    for line in lines {
        if line.trim_start().starts_with("```") {
            break;
        }
        body.push(line);
    }
    body.join("\n").trim().to_string()
}

fn normalize_chat_completions_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/chat/completions")
    } else {
        format!("{trimmed}/v1/chat/completions")
    }
}

async fn request_auto_fix_completion(arguments: &Value, task: &str) -> Result<String> {
    let llm_url_override = arguments
        .get("llm_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);

    let cached = crate::fleet_config::cached();
    let base_url = llm_url_override
        .or_else(|| cached.as_ref().map(|cfg| cfg.inference.base_url.clone()))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "AUTO-FIX requires 'llm_url' or cached Fleet inference config on the remote node"
            )
        })?;
    let model = cached
        .as_ref()
        .map(|cfg| cfg.inference.model.clone())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "local-model".to_string());
    let api_key = cached
        .as_ref()
        .map(|cfg| cfg.inference.api_key.clone())
        .unwrap_or_default();

    let url = normalize_chat_completions_url(&base_url);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?;

    let mut request = client.post(url).json(&json!({
        "model": model,
        "temperature": 0,
        "messages": [
            {
                "role": "system",
                "content": "You fix compile/lint errors in code edits. Return only valid complete symbol source. No markdown, no commentary."
            },
            {
                "role": "user",
                "content": task
            }
        ]
    }));
    if !api_key.trim().is_empty() {
        request = request.bearer_auth(api_key.trim());
    }

    let response = request.send().await?;
    let status = response.status();
    let payload: Value = response.json().await?;
    if !status.is_success() {
        bail!(
            "AUTO-FIX LLM request failed with status {}: {}",
            status,
            payload
        );
    }

    let message = payload
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("content"));

    let text = match message {
        Some(Value::String(content)) => content.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<String>(),
        _ => String::new(),
    };

    let stripped = strip_code_fences(&text);
    if stripped.trim().is_empty() {
        bail!("AUTO-FIX LLM returned empty symbol source");
    }
    Ok(stripped)
}

async fn act_auto_fix_tool(arguments: &Value) -> Result<Vec<Value>> {
    const MAX_RETRIES: usize = 3;

    let file = arguments
        .get("file")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("'file' is required (same as cortex_act_edit_ast)"))?
        .to_string();

    let edits = arguments
        .get("edits")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| {
            anyhow::anyhow!("'edits' must be a non-empty array (same as cortex_act_edit_ast)")
        })?;
    if edits.is_empty() {
        bail!("'edits' must be a non-empty array (same as cortex_act_edit_ast)");
    }

    let symbol_name = edits
        .iter()
        .filter_map(|edit| edit.get("target").and_then(Value::as_str))
        .find(|target| !target.trim().is_empty())
        .map(|target| target.to_string())
        .ok_or_else(|| anyhow::anyhow!("Auto-fix requires at least one edit target symbol"))?;

    let original_file_contents = std::fs::read_to_string(&file).ok();
    let restore_original = |cause: anyhow::Error| -> anyhow::Error {
        if let Some(original) = &original_file_contents {
            match std::fs::write(&file, original) {
                Ok(_) => anyhow::anyhow!(
                    "{cause}\nAUTO-FIX rollback: restored original file contents for {}",
                    file
                ),
                Err(restore_error) => anyhow::anyhow!(
                    "{cause}\nAUTO-FIX rollback failed for {}: {}",
                    file,
                    restore_error
                ),
            }
        } else {
            cause
        }
    };

    let (root, ws_name) = resolve_workspace_context(arguments);
    let workspace_roots = vec![root];
    let workspace_names = vec![ws_name];

    let mut current_edit_args = arguments.clone();
    let mut last_apply_output = tokio::task::spawn_blocking({
        let current_edit_args = current_edit_args.clone();
        let workspace_roots = workspace_roots.clone();
        let workspace_names = workspace_names.clone();
        move || {
            cortex_act::act::dispatch::execute_single(
                "cortex_act_edit_ast",
                &current_edit_args,
                &workspace_roots,
                &workspace_names,
            )
        }
    })
    .await?
    .map_err(anyhow::Error::msg)?;

    let mut retry_count = 0usize;
    loop {
        let lint_output = match run_auto_linter_remote(&file, &workspace_roots).await {
            Some(errors) => errors,
            None => {
                if retry_count == 0 {
                    return Ok(text_item(last_apply_output));
                }
                return Ok(text_item(format!(
                    "{last_apply_output}\n\nAUTO-FIX: lint passed after {retry_count} retry attempt(s)."
                )));
            }
        };

        if retry_count >= MAX_RETRIES {
            return Err(restore_original(anyhow::anyhow!(
                "AUTO-FIX FAILED: exceeded {MAX_RETRIES} retries for symbol '{}'.\nLast linter output:\n{}",
                symbol_name,
                lint_output
            )));
        }

        retry_count += 1;

        let fallback_symbol_code = current_edit_args
            .get("edits")
            .and_then(Value::as_array)
            .and_then(|arr| {
                arr.iter().find_map(|edit| {
                    let matches_target = edit
                        .get("target")
                        .and_then(Value::as_str)
                        .map(|target| target == symbol_name)
                        .unwrap_or(false);
                    if !matches_target {
                        return None;
                    }
                    edit.get("code")
                        .and_then(Value::as_str)
                        .map(|code| code.to_string())
                })
            })
            .unwrap_or_default();

        let task = format!(
            "The previous edit failed with this error:\n{lint_output}\n\nPlease provide ONLY the corrected complete content for the symbol {symbol_name}.\nDo not include explanations. Do not include markdown fences.\nCurrent attempted content:\n{fallback_symbol_code}"
        );

        let corrected_symbol_code = match request_auto_fix_completion(arguments, &task).await {
            Ok(code) => code,
            Err(error) => return Err(restore_original(error)),
        };

        current_edit_args = json!({
            "file": file,
            "edits": [
                {
                    "target": symbol_name,
                    "action": "replace",
                    "code": corrected_symbol_code
                }
            ]
        });
        if let Some(repo_path) = arguments.get("repoPath").cloned() {
            current_edit_args["repoPath"] = repo_path;
        }
        if let Some(llm_url) = arguments.get("llm_url").cloned() {
            current_edit_args["llm_url"] = llm_url;
        }

        last_apply_output = match tokio::task::spawn_blocking({
            let current_edit_args = current_edit_args.clone();
            let workspace_roots = workspace_roots.clone();
            let workspace_names = workspace_names.clone();
            move || {
                cortex_act::act::dispatch::execute_single(
                    "cortex_act_edit_ast",
                    &current_edit_args,
                    &workspace_roots,
                    &workspace_names,
                )
            }
        })
        .await?
        .map_err(anyhow::Error::msg)
        {
            Ok(output) => output,
            Err(error) => return Err(restore_original(error)),
        };
    }
}

// ── Shell command builder ─────────────────────────────────────────────────────

/// Builds a `TokioCommand` for either a direct host execution or a
/// `docker exec` call when `container_name` is provided.
///
/// - **Host**:      `sh -c <command>` (Unix) / `cmd /C <command>` (Windows).
///                 `cwd` is set via `Command::current_dir`.
/// - **Container**: `docker exec [-w <cwd>] <container> sh -c <command>`.
///                 `cwd` becomes the `-w` flag; no host `current_dir` needed.
fn build_cmd(command: &str, cwd: &Option<String>, container_name: &Option<String>) -> TokioCommand {
    if let Some(container) = container_name {
        let mut cmd = TokioCommand::new("docker");
        cmd.arg("exec");
        if let Some(dir) = cwd {
            cmd.args(["-w", dir.as_str()]);
        }
        cmd.arg(container);
        // Containers are assumed to be Linux; always use sh -c.
        cmd.args(["sh", "-c", command]);
        cmd
    } else {
        let mut cmd = if std::env::consts::OS == "windows" {
            let mut c = TokioCommand::new("cmd");
            c.args(["/C", command]);
            c
        } else {
            let mut c = TokioCommand::new("sh");
            c.args(["-c", command]);
            c
        };
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        cmd
    }
}

// ── Tool implementations ──────────────────────────────────────────────────────

/// Executes a shell command (or docker container command) and returns combined
/// stdout + stderr, with a hard timeout via `kill_on_drop`.
async fn execute_command(arguments: &Value) -> Result<Vec<Value>> {
    let command = arguments
        .get("command")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: command"))?;

    let cwd = arguments
        .get("cwd")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let container_name = arguments
        .get("container_name")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let timeout_secs = arguments
        .get("timeout_secs")
        .and_then(Value::as_u64)
        .unwrap_or(30);

    let mut cmd = build_cmd(command, &cwd, &container_name);
    cmd.kill_on_drop(true);
    let child = cmd.spawn()?;

    let output =
        match tokio::time::timeout(Duration::from_secs(timeout_secs), child.wait_with_output())
            .await
        {
            Err(_elapsed) => {
                return Ok(text_item(format!(
                    "Command timed out after {timeout_secs}s and was killed."
                )));
            }
            Ok(result) => result?,
        };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    let mut result = String::new();
    if !stdout.is_empty() {
        result.push_str(stdout.trim_end());
    }
    if !stderr.is_empty() {
        if !result.is_empty() {
            result.push('\n');
        }
        result.push_str("[stderr]\n");
        result.push_str(stderr.trim_end());
    }
    if result.is_empty() {
        result = format!("(exited with code {})", output.status.code().unwrap_or(-1));
    }

    Ok(text_item(result))
}

/// Spawns a command in the background and immediately returns a `job_id`.
/// Three tokio tasks run concurrently:
///   1. Drain stdout into the job log.
///   2. Drain stderr into the job log.
///   3. Wait for process exit and record the final status.
async fn spawn_background(arguments: &Value) -> Result<Vec<Value>> {
    let command = arguments
        .get("command")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: command"))?
        .to_owned();

    let cwd = arguments
        .get("cwd")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let container_name = arguments
        .get("container_name")
        .and_then(Value::as_str)
        .map(str::to_owned);

    let mut cmd = build_cmd(&command, &cwd, &container_name);
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    // kill_on_drop(false) so the child keeps running after this future completes.
    cmd.kill_on_drop(false);

    let mut child = cmd.spawn()?;
    let child_stdout = child.stdout.take().expect("stdout piped");
    let child_stderr = child.stderr.take().expect("stderr piped");

    let log = Arc::new(Mutex::new(String::new()));
    let status = Arc::new(Mutex::new(JobStatus::Running));

    // Task 1: drain stdout
    let log_out = log.clone();
    tokio::spawn(async move {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let mut lines = BufReader::new(child_stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            log_out.lock().unwrap().push_str(&format!("{line}\n"));
        }
    });

    // Task 2: drain stderr
    let log_err = log.clone();
    tokio::spawn(async move {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let mut lines = BufReader::new(child_stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            log_err
                .lock()
                .unwrap()
                .push_str(&format!("[stderr] {line}\n"));
        }
    });

    // Task 3: wait for exit or receive kill signal
    let (kill_tx, kill_rx) = oneshot::channel::<()>();
    let status_wait = status.clone();
    tokio::spawn(async move {
        tokio::select! {
            res = child.wait() => {
                match res {
                    Ok(s)  => *status_wait.lock().unwrap() = JobStatus::Exited(s.code().unwrap_or(-1)),
                    Err(_) => *status_wait.lock().unwrap() = JobStatus::Killed,
                }
            }
            // Fires on intentional kill signal OR if the sender is dropped.
            _ = kill_rx => {
                let _ = child.kill().await;
                *status_wait.lock().unwrap() = JobStatus::Killed;
            }
        }
    });

    let job_id = uuid::Uuid::new_v4().simple().to_string();
    JOBS.insert(
        job_id.clone(),
        Job {
            log,
            status,
            kill_tx: Mutex::new(Some(kill_tx)),
        },
    );

    let context = if let Some(ref c) = container_name {
        format!(" in container '{c}'")
    } else {
        String::new()
    };

    Ok(text_item(format!(
        "Background job started{context}. job_id = {job_id}\nUse cortex_remote_check_job to read output."
    )))
}

/// Polls a background job's current status and flushes accumulated log output.
/// The log buffer is cleared after each call to avoid re-sending old output.
/// Jobs in a terminal state (Exited / Killed) are automatically removed from
/// the registry after the final log flush to prevent memory leaks.
async fn check_job(arguments: &Value) -> Result<Vec<Value>> {
    let job_id = arguments
        .get("job_id")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: job_id"))?;

    // Collect everything we need under a short-lived borrow, then drop the
    // guard before calling JOBS.remove() to avoid a deadlock.
    let (status_str, logs, is_terminal) = {
        let job = JOBS.get(job_id).ok_or_else(|| {
            anyhow::anyhow!("Unknown job_id: '{job_id}'. Was this server restarted?")
        })?;

        let status_str = match *job.status.lock().unwrap() {
            JobStatus::Running => "running".to_string(),
            JobStatus::Exited(c) => format!("exited (code {c})"),
            JobStatus::Killed => "killed".to_string(),
        };
        let is_terminal = !matches!(*job.status.lock().unwrap(), JobStatus::Running);

        // Flush: swap the log with an empty string so the next check starts fresh.
        let logs = std::mem::take(&mut *job.log.lock().unwrap());
        (status_str, logs, is_terminal)
    }; // ← DashMap borrow dropped here

    // Auto-cleanup: free the entry once the job has reached a terminal state.
    if is_terminal {
        JOBS.remove(job_id);
    }

    let suffix = if is_terminal {
        " (job removed from registry)"
    } else {
        ""
    };
    let body = if logs.is_empty() {
        format!("[job {job_id}] status: {status_str}{suffix}\n(no new output)")
    } else {
        format!("[job {job_id}] status: {status_str}{suffix}\n\n{logs}")
    };

    Ok(text_item(body))
}

/// Kills a running background job and removes it from the registry.
/// If the job has already exited, it is simply removed without error.
async fn kill_job(arguments: &Value) -> Result<Vec<Value>> {
    let job_id = arguments
        .get("job_id")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: job_id"))?;

    // Take the kill sender out of the job entry under a short-lived borrow.
    // Consuming the sender via send() signals the wait task to call child.kill().
    let kill_tx = JOBS
        .get(job_id)
        .ok_or_else(|| anyhow::anyhow!("Unknown job_id: '{job_id}'."))?
        .kill_tx
        .lock()
        .unwrap()
        .take(); // ← takes ownership; None if already killed/sent

    if let Some(tx) = kill_tx {
        // Ignore SendError: the receiver may already be gone (job exited naturally).
        let _ = tx.send(());
    }

    // Remove unconditionally — whether running or already exited.
    JOBS.remove(job_id);

    Ok(text_item(format!(
        "Job '{job_id}' killed and removed from registry."
    )))
}

/// Returns a JSON profile of the remote host.
async fn get_profile(_arguments: &Value) -> Result<Vec<Value>> {
    let profile = tokio::task::spawn_blocking(|| {
        let hostname = whoami::fallible::hostname().unwrap_or_else(|_| "unknown".to_string());

        // Docker capability: check if the docker binary is available and responsive.
        let has_docker = std::process::Command::new("docker")
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);

        let mut capabilities = vec!["shell", "fs_transfer", "screen_capture", "mouse_keyboard"];
        if has_docker {
            capabilities.push("docker");
        }

        json!({
            "os":           std::env::consts::OS,
            "arch":         std::env::consts::ARCH,
            "hostname":     hostname,
            "capabilities": capabilities,
        })
    })
    .await?;

    Ok(text_item(profile.to_string()))
}

/// Captures a display and returns:
///   1. An MCP `image` content item (Base64 PNG).
///   2. An MCP `text` content item with physical vs. logical dimensions and a
///      mandatory scaling instruction for the LLM.
///
/// The scaling hint is critical on HiDPI / Retina displays: xcap captures
/// physical pixels, but enigo (and the OS) work in logical points.
/// e.g. on a 2× Retina display a 2560×1600 physical frame maps to 1280×800
/// logical points — so a click target at physical (1280, 800) must be sent
/// to `cortex_remote_click_mouse` as (640, 400).
async fn take_screenshot(arguments: &Value) -> Result<Vec<Value>> {
    let monitor_index = arguments
        .get("monitor_index")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;

    let (png_bytes, phys_w, phys_h, logic_w, logic_h) =
        tokio::task::spawn_blocking(move || -> anyhow::Result<(Vec<u8>, u32, u32, u32, u32)> {
            let monitors = xcap::Monitor::all()
                .map_err(|e| anyhow::anyhow!("Monitor enumeration failed: {e}"))?;

            let monitor = monitors
                .into_iter()
                .nth(monitor_index)
                .ok_or_else(|| anyhow::anyhow!("Monitor index {monitor_index} not found"))?;

            // xcap exposes width/height as the *physical* pixel dimensions.
            let phys_w = monitor.width();
            let phys_h = monitor.height();

            // xcap also gives us the *scale factor* (DPI ratio). On a 2× Retina
            // display this is 2.0, so logical size = physical / scale_factor.
            // We round to the nearest integer for the hint.
            let scale = monitor.scale_factor();
            let logic_w = ((phys_w as f32) / scale).round() as u32;
            let logic_h = ((phys_h as f32) / scale).round() as u32;

            let rgba_img = monitor
                .capture_image()
                .map_err(|e| anyhow::anyhow!("Screen capture failed: {e}"))?;

            let mut buf = Vec::new();
            image::DynamicImage::from(rgba_img)
                .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
                .map_err(|e| anyhow::anyhow!("PNG encoding failed: {e}"))?;

            Ok((buf, phys_w, phys_h, logic_w, logic_h))
        })
        .await??;

    let encoded = general_purpose::STANDARD.encode(&png_bytes);

    let scale_hint = if phys_w != logic_w || phys_h != logic_h {
        format!(
            "[SCALING REQUIRED] Monitor {monitor_index}: physical pixels = {phys_w}×{phys_h}, \
             logical points = {logic_w}×{logic_h} (scale factor ≈ {:.2}). \
             The image you see is {phys_w}×{phys_h} pixels. \
             You MUST map any coordinate you pick in the image to logical space before calling \
             cortex_remote_click_mouse. Formula: logical_x = pixel_x × ({logic_w}/{phys_w}), \
             logical_y = pixel_y × ({logic_h}/{phys_h}).",
            phys_w as f32 / logic_w as f32
        )
    } else {
        format!(
            "[No scaling needed] Monitor {monitor_index}: {phys_w}×{phys_h} pixels = \
             {logic_w}×{logic_h} logical points (scale factor 1.0). \
             Coordinates in the image map 1:1 to cortex_remote_click_mouse."
        )
    };

    Ok(vec![
        json!({ "type": "image", "data": encoded, "mimeType": "image/png" }),
        json!({ "type": "text",  "text": scale_hint }),
    ])
}

// ── Storyboard sizing for temporal vision capture ────────────────────────────
const STORYBOARD_CELL_W: u32 = 640;
const STORYBOARD_CELL_H: u32 = 360;
const STORYBOARD_MAX_FRAMES: usize = 6;

/// Captures a time-lapse sequence and returns one storyboard JPEG instead of
/// multiple frame images. This keeps temporal context in a single vision token.
async fn capture_sequence(arguments: &Value) -> Result<Vec<Value>> {
    let duration_secs = arguments
        .get("duration_secs")
        .and_then(Value::as_u64)
        .unwrap_or(3)
        .min(5)
        .max(1) as u32;

    let interval_ms = arguments
        .get("interval_ms")
        .and_then(Value::as_u64)
        .unwrap_or(1000)
        .max(200) as u32;

    let monitor_index = arguments
        .get("monitor_index")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;

    let total_duration_ms = (duration_secs * 1000) as u64;
    let interval_u64 = interval_ms as u64;
    let requested_frame_count = (total_duration_ms / interval_u64 + 1) as usize;
    let storyboard_frames = requested_frame_count.min(STORYBOARD_MAX_FRAMES).max(1);

    let schedule_ms: Vec<u64> = if storyboard_frames == 1 {
        vec![0]
    } else {
        (0..storyboard_frames)
            .map(|idx| (idx as u64 * total_duration_ms) / (storyboard_frames as u64 - 1))
            .collect()
    };

    tracing::info!(
        requested_frames = requested_frame_count,
        storyboard_frames,
        interval = interval_ms,
        duration = duration_secs,
        "capture_sequence starting"
    );

    let mut frames: Vec<(image::RgbaImage, f32)> = Vec::with_capacity(schedule_ms.len());

    let start = std::time::Instant::now();

    for (frame_idx, offset_ms) in schedule_ms.iter().copied().enumerate() {
        if frame_idx > 0 {
            let elapsed = start.elapsed().as_millis() as u64;
            if elapsed < offset_ms {
                tokio::time::sleep(Duration::from_millis(offset_ms - elapsed)).await;
            }
        }

        let frame_result =
            tokio::task::spawn_blocking(move || -> anyhow::Result<image::RgbaImage> {
                let monitors = xcap::Monitor::all()
                    .map_err(|e| anyhow::anyhow!("Monitor enumeration: {e}"))?;
                let monitor = monitors
                    .into_iter()
                    .nth(monitor_index)
                    .ok_or_else(|| anyhow::anyhow!("Monitor {monitor_index} not found"))?;

                let rgba = monitor
                    .capture_image()
                    .map_err(|e| anyhow::anyhow!("Screen capture: {e}"))?;

                let dyn_img = image::DynamicImage::from(rgba);

                Ok(dyn_img
                    .thumbnail(STORYBOARD_CELL_W, STORYBOARD_CELL_H)
                    .to_rgba8())
            })
            .await;

        match frame_result {
            Ok(Ok(frame)) => {
                let elapsed_secs = start.elapsed().as_secs_f32();
                frames.push((frame, elapsed_secs));
            }
            Ok(Err(e)) => {
                tracing::warn!(frame = frame_idx, error = %e, "frame capture failed; skipping");
            }
            Err(e) => {
                tracing::warn!(frame = frame_idx, error = %e, "spawn_blocking panic; skipping");
            }
        }
    }

    if frames.is_empty() {
        bail!("capture_sequence: all {requested_frame_count} frame captures failed");
    }

    let captured = frames.len();
    let (cols, rows) = match captured {
        1 => (1_u32, 1_u32),
        2 => (2, 1),
        3 | 4 => (2, 2),
        _ => (3, ((captured as u32) + 2) / 3),
    };

    let storyboard = tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<u8>> {
        let width = cols * STORYBOARD_CELL_W;
        let height = rows * STORYBOARD_CELL_H;
        let mut canvas =
            image::RgbaImage::from_pixel(width, height, image::Rgba([20, 20, 20, 255]));

        for (index, (frame, _t_secs)) in frames.into_iter().enumerate() {
            let col = (index as u32) % cols;
            let row = (index as u32) / cols;
            let x = col * STORYBOARD_CELL_W + (STORYBOARD_CELL_W.saturating_sub(frame.width())) / 2;
            let y =
                row * STORYBOARD_CELL_H + (STORYBOARD_CELL_H.saturating_sub(frame.height())) / 2;
            image::imageops::overlay(&mut canvas, &frame, i64::from(x), i64::from(y));
        }

        let mut buf = Vec::new();
        let rgb = image::DynamicImage::ImageRgba8(canvas).to_rgb8();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 80);
        encoder
            .encode_image(&image::DynamicImage::ImageRgb8(rgb))
            .map_err(|e| anyhow::anyhow!("Storyboard JPEG encode: {e}"))?;
        Ok(buf)
    })
    .await??;

    let elapsed = start.elapsed();
    let encoded = general_purpose::STANDARD.encode(&storyboard);
    let summary = format!(
        "Captured {captured}/{requested_frame_count} timeline samples over {:.1}s \
         (requested interval {interval_ms} ms, monitor {monitor_index}). \
         Returned one storyboard JPEG in a {cols}×{rows} grid with cells scaled to ≤{}×{} px. \
         This single composite image preserves temporal UI state changes with one vision payload.",
        elapsed.as_secs_f32(),
        STORYBOARD_CELL_W,
        STORYBOARD_CELL_H
    );

    Ok(vec![
        json!({ "type": "image", "data": encoded, "mimeType": "image/jpeg" }),
        json!({ "type": "text", "text": summary }),
    ])
}

/// Types a Unicode text string using the OS keyboard input system.
async fn type_keyboard(arguments: &Value) -> Result<Vec<Value>> {
    let text = arguments
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: text"))?;

    let text_owned = text.to_owned();
    let press_enter = arguments
        .get("press_enter")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        use enigo::{Direction, Enigo, Key, Keyboard, Settings};

        let mut enigo =
            Enigo::new(&Settings::default()).map_err(|e| anyhow::anyhow!("Enigo init: {e:?}"))?;

        enigo
            .text(&text_owned)
            .map_err(|e| anyhow::anyhow!("Keyboard type error: {e:?}"))?;

        if press_enter {
            enigo
                .key(Key::Return, Direction::Click)
                .map_err(|e| anyhow::anyhow!("Return key error: {e:?}"))?;
        }

        Ok(())
    })
    .await??;

    Ok(text_item("Text input sent successfully."))
}

/// Sends a special key with optional modifier keys (e.g. Ctrl+C, Cmd+S, arrow keys).
async fn press_key(arguments: &Value) -> Result<Vec<Value>> {
    let key_str = arguments
        .get("key")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: key"))?
        .to_owned();

    let modifiers: Vec<String> = arguments
        .get("modifiers")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let key_label = key_str.clone();
    let mod_label = modifiers.join("+");

    tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        use enigo::{Direction, Enigo, Keyboard, Settings};

        let mut enigo =
            Enigo::new(&Settings::default()).map_err(|e| anyhow::anyhow!("Enigo init: {e:?}"))?;

        // Press modifier keys down.
        for modifier in &modifiers {
            let mk = parse_key(modifier)?;
            enigo
                .key(mk, Direction::Press)
                .map_err(|e| anyhow::anyhow!("Modifier press error: {e:?}"))?;
        }

        // Click the target key.
        let target = parse_key(&key_str)?;
        enigo
            .key(target, Direction::Click)
            .map_err(|e| anyhow::anyhow!("Key click error: {e:?}"))?;

        // Release modifier keys in reverse order.
        for modifier in modifiers.iter().rev() {
            let mk = parse_key(modifier)?;
            enigo
                .key(mk, Direction::Release)
                .map_err(|e| anyhow::anyhow!("Modifier release error: {e:?}"))?;
        }

        Ok(())
    })
    .await??;

    let desc = if mod_label.is_empty() {
        format!("Pressed key: {key_label}")
    } else {
        format!("Pressed key combo: {mod_label}+{key_label}")
    };
    Ok(text_item(desc))
}

/// Moves the cursor to logical screen coordinates and performs a mouse click.
async fn click_mouse(arguments: &Value) -> Result<Vec<Value>> {
    let x = arguments
        .get("x")
        .and_then(Value::as_i64)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: x"))? as i32;

    let y = arguments
        .get("y")
        .and_then(Value::as_i64)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: y"))? as i32;

    let button_str = arguments
        .get("button")
        .and_then(Value::as_str)
        .unwrap_or("left")
        .to_owned();

    let label = button_str.clone();

    tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        use enigo::{Button, Coordinate, Direction, Enigo, Mouse, Settings};

        let mut enigo =
            Enigo::new(&Settings::default()).map_err(|e| anyhow::anyhow!("Enigo init: {e:?}"))?;

        let button = match button_str.as_str() {
            "right" => Button::Right,
            "middle" => Button::Middle,
            _ => Button::Left,
        };

        enigo
            .move_mouse(x, y, Coordinate::Abs)
            .map_err(|e| anyhow::anyhow!("Mouse move error: {e:?}"))?;

        enigo
            .button(button, Direction::Click)
            .map_err(|e| anyhow::anyhow!("Mouse click error: {e:?}"))?;

        Ok(())
    })
    .await??;

    Ok(text_item(format!(
        "Clicked {label} button at logical ({x}, {y})."
    )))
}

/// Reads a file and returns its contents as a Base64-encoded string.
/// Files larger than 5 MB are rejected to avoid overwhelming LLM context.
async fn fs_read(arguments: &Value) -> Result<Vec<Value>> {
    const MAX_BYTES: u64 = 5 * 1024 * 1024; // 5 MB

    let path = arguments
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: path"))?
        .to_owned();

    // Guard: check size before reading the whole file into memory.
    let meta = tokio::fs::metadata(&path)
        .await
        .map_err(|e| anyhow::anyhow!("Cannot stat '{}': {}", path, e))?;

    if meta.len() > MAX_BYTES {
        bail!(
            "File '{}' is {:.1} MB — too large for Base64 MCP transfer (limit 5 MB). \
             Use execute_command with 'scp', 'rsync', or 'curl' to transfer large files instead.",
            path,
            meta.len() as f64 / (1024.0 * 1024.0)
        );
    }

    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|e| anyhow::anyhow!("Could not read '{}': {}", path, e))?;

    let encoded = general_purpose::STANDARD.encode(&bytes);
    let size = bytes.len();

    Ok(vec![
        json!({ "type": "text", "text": format!("Read {size} bytes from '{path}'.") }),
        json!({ "type": "text", "text": encoded }),
    ])
}

/// Reads one file chunk and returns JSON containing Base64 data plus an eof flag.
async fn fs_read_chunk(arguments: &Value) -> Result<Vec<Value>> {
    const MAX_CHUNK_BYTES: usize = 1024 * 1024;

    let path = arguments
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: path"))?
        .to_owned();
    let offset = arguments
        .get("offset")
        .and_then(Value::as_u64)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: offset"))?;
    let chunk_size = arguments
        .get("chunk_size")
        .and_then(Value::as_u64)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: chunk_size"))?
        as usize;

    if chunk_size == 0 || chunk_size > MAX_CHUNK_BYTES {
        bail!("chunk_size must be between 1 and {MAX_CHUNK_BYTES} bytes");
    }

    use tokio::io::{AsyncReadExt, AsyncSeekExt};

    let mut file = tokio::fs::File::open(&path)
        .await
        .map_err(|e| anyhow::anyhow!("Could not open '{path}': {e}"))?;
    let file_len = file
        .metadata()
        .await
        .map_err(|e| anyhow::anyhow!("Could not stat '{path}': {e}"))?
        .len();

    if offset > file_len {
        bail!("offset {offset} is beyond end-of-file ({file_len} bytes)");
    }

    file.seek(std::io::SeekFrom::Start(offset))
        .await
        .map_err(|e| anyhow::anyhow!("Could not seek '{path}': {e}"))?;

    let mut buffer = vec![0_u8; chunk_size];
    let bytes_read = file
        .read(&mut buffer)
        .await
        .map_err(|e| anyhow::anyhow!("Could not read '{path}': {e}"))?;
    buffer.truncate(bytes_read);

    json_text_item(json!({
        "path": path,
        "offset": offset,
        "bytes_read": bytes_read,
        "next_offset": offset + bytes_read as u64,
        "eof": offset + bytes_read as u64 >= file_len,
        "content_base64": general_purpose::STANDARD.encode(&buffer),
    }))
}

/// Decodes a Base64 payload and writes it to a file, creating parent dirs as needed.
/// Rejects payloads whose decoded size would exceed 5 MB.
async fn fs_write(arguments: &Value) -> Result<Vec<Value>> {
    const MAX_BYTES: usize = 5 * 1024 * 1024; // 5 MB

    let path = arguments
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: path"))?
        .to_owned();

    let b64 = arguments
        .get("content_base64")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: content_base64"))?;

    // Each Base64 character encodes 6 bits; 4 chars → 3 bytes.
    // Upper-bound estimate before full decode avoids allocating a large buffer.
    let estimated_bytes = (b64.len() / 4).saturating_mul(3);
    if estimated_bytes > MAX_BYTES {
        bail!(
            "Payload is approximately {:.1} MB after decoding — too large (limit 5 MB). \
             Use execute_command with 'scp', 'rsync', or 'curl' for large transfers.",
            estimated_bytes as f64 / (1024.0 * 1024.0)
        );
    }

    let bytes = general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| anyhow::anyhow!("Base64 decode failed: {e}"))?;

    if bytes.len() > MAX_BYTES {
        bail!(
            "Decoded payload is {:.1} MB — too large (limit 5 MB).",
            bytes.len() as f64 / (1024.0 * 1024.0)
        );
    }

    // Create parent directory tree if it doesn't exist.
    if let Some(parent) = std::path::Path::new(&path).parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| anyhow::anyhow!("Could not create parent dirs for '{path}': {e}"))?;
        }
    }

    let size = bytes.len();
    tokio::fs::write(&path, bytes)
        .await
        .map_err(|e| anyhow::anyhow!("Could not write '{path}': {e}"))?;

    Ok(text_item(format!("Wrote {size} bytes to '{path}'.")))
}

/// Writes one file chunk, truncating/creating the file for the first chunk and
/// appending subsequent chunks when `append=true`.
async fn fs_write_chunk(arguments: &Value) -> Result<Vec<Value>> {
    const MAX_CHUNK_BYTES: usize = 1024 * 1024;

    let path = arguments
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: path"))?
        .to_owned();
    let b64 = arguments
        .get("content_base64")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: content_base64"))?;
    let append = arguments
        .get("append")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let estimated_bytes = (b64.len() / 4).saturating_mul(3);
    if estimated_bytes > MAX_CHUNK_BYTES {
        bail!("Decoded chunk would exceed {MAX_CHUNK_BYTES} bytes");
    }

    let bytes = general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| anyhow::anyhow!("Base64 decode failed: {e}"))?;
    if bytes.len() > MAX_CHUNK_BYTES {
        bail!("Decoded chunk exceeds {MAX_CHUNK_BYTES} bytes");
    }

    if let Some(parent) = std::path::Path::new(&path).parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| anyhow::anyhow!("Could not create parent dirs for '{path}': {e}"))?;
        }
    }

    use tokio::io::AsyncWriteExt;
    let mut options = tokio::fs::OpenOptions::new();
    options.create(true).write(true);
    if append {
        options.append(true);
    } else {
        options.truncate(true);
    }

    let mut file = options
        .open(&path)
        .await
        .map_err(|e| anyhow::anyhow!("Could not open '{path}' for write: {e}"))?;
    file.write_all(&bytes)
        .await
        .map_err(|e| anyhow::anyhow!("Could not write '{path}': {e}"))?;
    file.flush()
        .await
        .map_err(|e| anyhow::anyhow!("Could not flush '{path}': {e}"))?;

    json_text_item(json!({
        "path": path,
        "bytes_written": bytes.len(),
        "append": append,
        "status": "ok",
    }))
}

// ── Key parsing helper ────────────────────────────────────────────────────────

/// Converts a human-readable key name into an [`enigo::Key`] variant.
// ── Code Intelligence dispatchers ───────────────────────────────────────────

/// Dispatches to the embedded cortex-ast engine.
/// A fresh, cheap `ServerState` (two `Vec<PathBuf>` fields) is created per call.
async fn ast_tool_call(name: &str, arguments: &Value) -> Result<Vec<Value>> {
    let name_owned = name.to_string();
    let args = arguments.clone();
    let rpc = tokio::task::spawn_blocking(move || {
        let mut state = AstState::default();
        // Seed workspace root from repoPath or target_dir; otherwise the
        // ServerState heuristics (env vars, find-up) handle the rest.
        let init = match (
            args.get("repoPath").and_then(|v| v.as_str()),
            args.get("target_dir").and_then(|v| v.as_str()),
        ) {
            (Some(r), _) | (_, Some(r)) => json!({ "rootUri": r }),
            _ => json!({}),
        };
        state.capture_init_root(&init);
        state.tool_call(
            Value::Null,
            &json!({ "name": name_owned, "arguments": args }),
        )
    })
    .await?;

    let content = rpc
        .get("result")
        .and_then(|r| r.get("content"))
        .and_then(|c| c.as_array())
        .cloned()
        .unwrap_or_default();

    if content.is_empty() {
        Ok(text_item("(no output)"))
    } else {
        Ok(content)
    }
}

/// Dispatches to the embedded cortex-scout engine.
///
/// `cortex_scout::scout::dispatch` is synchronous but internally creates its
/// own Tokio multi-thread runtime.  We run it inside `spawn_blocking` so the
/// calling async executor is never stalled.
async fn scout_tool_call(name: &str, arguments: &Value) -> Result<Vec<Value>> {
    if let Some(config) = crate::fleet_config::cached() {
        tracing::debug!(
            model = %config.inference.model,
            provider = %config.inference.provider,
            "dispatching scout tool with cached central config"
        );
    }

    let name_owned = name.to_string();
    let args = arguments.clone();
    let result =
        tokio::task::spawn_blocking(move || cortex_scout::scout::dispatch(&name_owned, &args))
            .await?;
    match result {
        Ok(text) => Ok(text_item(text)),
        Err(e) => bail!(e),
    }
}

/// Build or refresh the LanceDB semantic code index for `project_path`.
///
/// Walks the project tree respecting `.gitignore`, extracts AST symbols via
/// cortex-ast tree-sitter, embeds each symbol, and upserts rows into
/// `~/.cortexast/data/cortex_lance/code_nodes`.
///
/// Re-implements the cortex-sync `scan_project` logic (which is a private
/// function) using only the public APIs already depended upon by cortex-remote.
async fn build_index(arguments: &Value) -> Result<Vec<Value>> {
    let project_path = arguments
        .get("project_path")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: project_path"))?;

    if !std::path::Path::new(project_path).is_dir() {
        bail!("project_path is not a directory: {project_path}");
    }

    let project_path_owned = project_path.to_string();

    let result =
        tokio::task::spawn_blocking(move || run_build_index(&project_path_owned)).await??;

    Ok(text_item(result))
}

/// Synchronous index-building kernel — safe to run inside `spawn_blocking`.
fn run_build_index(project_path: &str) -> anyhow::Result<String> {
    use cortex_db::LanceDb;
    use cortex_db::code_store::{CodeNode, delete_file_nodes, get_content_hash, upsert_code_nodes};
    use cortex_db::embed::embed_code_node;
    use std::path::{Path, PathBuf};

    // ── Hard-excluded directory names (mirrors cortex-sync's list) ─────────
    const HARD_EXCLUDE: &[&str] = &[
        "target",
        "node_modules",
        ".git",
        "dist",
        "build",
        "out",
        ".svn",
        ".hg",
        "__pycache__",
        ".venv",
        "venv",
        ".tox",
    ];

    fn is_excluded(path: &Path) -> bool {
        path.components().any(|c| {
            if let std::path::Component::Normal(name) = c {
                HARD_EXCLUDE.contains(&name.to_string_lossy().as_ref())
            } else {
                false
            }
        })
    }

    const INDEXABLE_EXTS: &[&str] = &[
        "rs", "ts", "tsx", "js", "jsx", "py", "go", "java", "kt", "cs", "cpp", "c", "h", "hpp",
    ];

    fn is_indexable(path: &Path) -> bool {
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| INDEXABLE_EXTS.contains(&e))
            .unwrap_or(false)
    }

    fn rel(project: &str, abs: &str) -> String {
        Path::new(abs)
            .strip_prefix(project)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| abs.to_string())
    }

    fn make_id(project: &str, file: &str, name: &str) -> String {
        format!("{project}::{file}::{name}")
    }

    let db =
        LanceDb::open_default_sync().map_err(|e| anyhow::anyhow!("Failed to open LanceDB: {e}"))?;

    let walker = ignore::WalkBuilder::new(project_path)
        .standard_filters(true)
        .hidden(true)
        .filter_entry(|d| !is_excluded(d.path()))
        .build();

    let mut files_indexed = 0usize;
    let mut files_skipped = 0usize;
    let mut symbols_indexed = 0usize;

    for entry_result in walker {
        let entry = match entry_result {
            Ok(e) => e,
            Err(e) => {
                tracing::warn!("[build_index] walk error: {e}");
                continue;
            }
        };
        let path = entry.path();
        if !path.is_file() || !is_indexable(path) {
            continue;
        }

        let abs_str = path.to_string_lossy();
        let rel_str = rel(project_path, &abs_str);

        let content = match std::fs::read_to_string(path) {
            Ok(c) => c,
            Err(_) => continue,
        };

        // ── Skip-unchanged optimisation ───────────────────────────────────
        let file_hash = format!("{:x}", md5::compute(content.as_bytes()));
        let sentinel_id = make_id(project_path, &rel_str, "");
        if let Ok(Some(stored)) = get_content_hash(&db, &sentinel_id) {
            if stored == file_hash {
                files_skipped += 1;
                continue;
            }
        }

        // ── Delete stale rows ─────────────────────────────────────────────
        let _ = delete_file_nodes(&db, project_path, &rel_str);

        // ── Extract symbols via tree-sitter ───────────────────────────────
        let symbols = cortex_ast::inspector::extract_symbols_from_source(
            &PathBuf::from(abs_str.as_ref()),
            &content,
        );

        let mut nodes: Vec<CodeNode> = Vec::with_capacity(symbols.len() + 1);

        // Sentinel row: carries the file-level hash for future skip checks.
        nodes.push(CodeNode {
            id: sentinel_id,
            project_path: project_path.to_string(),
            file_path: rel_str.clone(),
            symbol_name: String::new(),
            kind: "file".to_string(),
            content_hash: file_hash,
            tags: String::new(),
            vector: vec![0.0_f32; 512],
        });

        for sym in &symbols {
            let sym_text: &str = if sym.end_byte > sym.start_byte && sym.end_byte <= content.len() {
                &content[sym.start_byte..sym.end_byte]
            } else {
                sym.signature.as_deref().unwrap_or(&sym.name)
            };
            let sym_hash = format!("{:x}", md5::compute(sym_text.as_bytes()));
            let sig = sym.signature.as_deref().unwrap_or("");
            let vec = embed_code_node(project_path, &rel_str, &sym.kind, &sym.name, "", sig)
                .unwrap_or_else(|| vec![0.0_f32; 512]);

            // Orphan Tracker: tag incomplete/mock symbols.
            let mut tag_set: Vec<&str> = Vec::new();
            if symbol_looks_incomplete(sym_text) {
                tag_set.push("incomplete");
            }
            let rel_lower = rel_str.to_lowercase();
            if path_looks_mock_or_test(&rel_lower) {
                tag_set.push("mock");
            }

            nodes.push(CodeNode {
                id: make_id(project_path, &rel_str, &sym.name),
                project_path: project_path.to_string(),
                file_path: rel_str.clone(),
                symbol_name: sym.name.clone(),
                kind: sym.kind.clone(),
                content_hash: sym_hash,
                tags: tag_set.join(","),
                vector: vec,
            });
        }

        if let Err(e) = upsert_code_nodes(&db, &nodes) {
            tracing::warn!("[build_index] upsert failed for {rel_str}: {e}");
        } else {
            files_indexed += 1;
            symbols_indexed += symbols.len();
        }
    }

    Ok(serde_json::to_string_pretty(&serde_json::json!({
        "project_path":    project_path,
        "files_indexed":   files_indexed,
        "files_skipped":   files_skipped,
        "symbols_indexed": symbols_indexed,
        "status":          "ok",
    }))
    .unwrap_or_else(|_| {
        format!(
            "Indexed {files_indexed} files ({files_skipped} skipped), {symbols_indexed} symbols."
        )
    }))
}

fn symbol_looks_incomplete(sym_text: &str) -> bool {
    sym_text.contains("todo!") || sym_text.contains("unimplemented!")
}

fn path_looks_mock_or_test(rel_lower: &str) -> bool {
    rel_lower.contains("mock") || rel_lower.contains("stub") || rel_lower.contains("test")
}

/// Delegates to `cortex_mesh::tools::discover::run`, which scans the node
/// filesystem for git-tracked project roots.
async fn discover_projects(arguments: &Value) -> Result<Vec<Value>> {
    let args = {
        let mut a = arguments.clone();
        // Provide a sensible default for base_dir if the caller omitted it.
        if a.get("base_dir").and_then(|v| v.as_str()).is_none() {
            let home = std::env::var("HOME")
                .or_else(|_| std::env::var("USERPROFILE"))
                .unwrap_or_else(|_| {
                    std::env::current_dir()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                });
            a["base_dir"] = serde_json::Value::String(home);
        }
        a
    };

    let result =
        tokio::task::spawn_blocking(move || cortex_mesh::tools::discover::run(&args)).await?;

    match result {
        Ok(text) => Ok(text_item(text)),
        Err(e) => bail!(e),
    }
}

/// Dispatches to the embedded cortex-act engine (`execute_single` is synchronous).
async fn act_tool_call(name: &str, arguments: &Value) -> Result<Vec<Value>> {
    if name == "cortex_act_auto_fix" {
        return act_auto_fix_tool(arguments).await;
    }

    let name_owned = name.to_string();
    let args = arguments.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let (root, ws_name) = resolve_workspace_context(&args);
        cortex_act::act::dispatch::execute_single(&name_owned, &args, &[root], &[ws_name])
    })
    .await?;
    match outcome {
        Ok(text) => Ok(text_item(text)),
        Err(e) => bail!(e),
    }
}

fn parse_key(name: &str) -> anyhow::Result<enigo::Key> {
    use enigo::Key;
    let k = match name {
        // Modifiers
        "Control" | "Ctrl" => Key::Control,
        "Shift" => Key::Shift,
        "Alt" | "Option" => Key::Alt,
        "Meta" | "Cmd" | "Super" | "Win" => Key::Meta,
        // Navigation
        "Return" | "Enter" => Key::Return,
        "Backspace" => Key::Backspace,
        "Tab" => Key::Tab,
        "Escape" | "Esc" => Key::Escape,
        "Space" => Key::Space,
        "Delete" | "Del" => Key::Delete,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "UpArrow" | "Up" => Key::UpArrow,
        "DownArrow" | "Down" => Key::DownArrow,
        "LeftArrow" | "Left" => Key::LeftArrow,
        "RightArrow" | "Right" => Key::RightArrow,
        // Function keys
        "F1" => Key::F1,
        "F2" => Key::F2,
        "F3" => Key::F3,
        "F4" => Key::F4,
        "F5" => Key::F5,
        "F6" => Key::F6,
        "F7" => Key::F7,
        "F8" => Key::F8,
        "F9" => Key::F9,
        "F10" => Key::F10,
        "F11" => Key::F11,
        "F12" => Key::F12,
        // Single character — delegate to Unicode key
        s if s.chars().count() == 1 => Key::Unicode(s.chars().next().unwrap()),
        other => bail!("Unknown key name: '{other}'. Check the tool schema for valid values."),
    };
    Ok(k)
}
