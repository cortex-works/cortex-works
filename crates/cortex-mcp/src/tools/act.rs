//! cortex-act tool schemas and name registry.
//!
//! Schemas are kept here (not in the library crate) so the library stays
//! focused on dispatch logic. `cortex-mcp` is the single source of truth
//! for the public MCP tool surface.

use serde_json::{Value, json};

/// Every cortex-act tool name, used to route incoming `tools/call` requests.
pub const TOOL_NAMES: &[&str] = &[
    "cortex_act_edit_ast",
    "cortex_patch_file",
    "cortex_act_run_async",
    "cortex_check_job",
    "cortex_kill_job",
    "cortex_act_edit_data_graph",
    "cortex_act_edit_markup",
    "cortex_act_sql_surgery",
    "cortex_act_shell_exec",
    "cortex_act_batch_execute",
    "cortex_memory_retriever",
    "cortex_semantic_code_search",
    "cortex_search_exact",
    "cortex_learn_rule",
    "cortex_write_file",
    "cortex_mcp_hot_reload",
    // New in this release
    "cortex_fs_manage",
    "cortex_lsp_hover",
    "cortex_lsp_goto_def",
];

/// Full MCP tool schema for all cortex-act tools.
pub fn tools() -> Vec<Value> {
    vec![
        // ── AST Semantic Patcher ──────────────────────────────────────────
        json!({
            "name": "cortex_act_edit_ast",
            "description": "Replace or delete a named symbol (function/class/struct) in any source file. Targets by name, not line number — never by line number. Use cortex_code_explorer map_overview to discover symbol names first. Warning: 'target: Name' may match only the struct and leave the impl block behind. To avoid ambiguity when replacing or deleting, use explicit kinds like 'struct:Name' or 'impl:Name'.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "Abs path to source file." },
                    "edits": {
                        "type": "array",
                        "description": "Edits to apply (bottom-up order enforced automatically).",
                        "items": {
                            "type": "object",
                            "properties": {
                                "target": { "type": "string", "description": "Symbol name or 'kind:name' (e.g. 'login' or 'function:login')." },
                                "action": { "type": "string", "enum": ["replace", "delete"], "description": "replace: swap entire symbol body. delete: remove symbol." },
                                "code":   { "type": "string", "description": "Full replacement source (required for replace)." }
                            },
                            "required": ["target", "action"]
                        }
                    },
                    "llm_url": { "type": "string", "description": "Auto-Healer LLM endpoint override. Default: http://127.0.0.1:1234/v1/chat/completions." }
                },
                "required": ["file", "edits"]
            }
        }),
        // ── Env / INI / KV Patcher ────────────────────────────────────────
        json!({
            "name": "cortex_patch_file",
            "description": "Surgically patch key-value text files (`.env`, `.ini`, and plain `key=value` files) by key name. Avoids full-file rewrites. Do NOT use for Markdown/HTML/XML (use cortex_act_edit_markup) or JSON/YAML/TOML (use cortex_act_edit_data_graph).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file":          { "type": "string", "description": "Abs path to target file." },
                    "type":          { "type": "string", "enum": ["env", "ini", "kv"], "description": "Key-value file format: env (.env), ini (.ini), or generic key=value text (kv)." },
                    "action":        { "type": "string", "enum": ["set", "delete"], "description": "set: upsert key/value. delete: remove key." },
                    "target":        { "type": "string", "description": "Key name to modify (e.g. API_KEY)." },
                    "value":         { "description": "New value (required for set)." }
                },
                "required": ["file", "type", "action", "target"]
            }
        }),
        // ── Async Job Runner ──────────────────────────────────────────────
        json!({
            "name": "cortex_act_run_async",
            "description": "Run a shell command as a background job. Returns immediately with job_id. Poll with cortex_check_job. Use for long-running builds, scripts, or any command that may exceed MCP timeout.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command":      { "type": "string",  "description": "Shell command to execute." },
                    "cwd":          { "type": "string",  "description": "Working directory. Default: cwd." },
                    "timeout_secs": { "type": "integer", "description": "Hard timeout seconds. Default 300.", "default": 300 }
                },
                "required": ["command"]
            }
        }),
        json!({
            "name": "cortex_check_job",
            "description": "Poll a background job (from cortex_act_run_async). Returns status (running/done/failed), exit code, duration_secs, and last 20 lines of output (log_tail).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "job_id": { "type": "string", "description": "Job ID from cortex_act_run_async." }
                },
                "required": ["job_id"]
            }
        }),
        json!({
            "name": "cortex_kill_job",
            "description": "Terminate a background job (SIGTERM). No-op if job already finished.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "job_id": { "type": "string", "description": "Job ID to terminate." }
                },
                "required": ["job_id"]
            }
        }),
        // ── Data Graph Editor ─────────────────────────────────────────────
        json!({
            "name": "cortex_act_edit_data_graph",
            "description": "Surgical, comment-preserving edits for JSON, YAML, and TOML using Tree-sitter and JSONPath. This is the EXCLUSIVE tool for structural config edits — use it for any .json, .yaml, or .toml file instead of cortex_patch_file.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "Abs path to data file." },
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
                    }
                },
                "required": ["file", "edits"]
            }
        }),
        // ── Markup Editor ─────────────────────────────────────────────────
        json!({
            "name": "cortex_act_edit_markup",
            "description": "Surgical, structural edits for Markdown, HTML, and XML. Targeted by heading name, element index, or tag/id. Actions: replace (swap entire section/node), delete (remove section/node), insert_before (inject content immediately before the target node without disturbing it), insert_after (inject content immediately after the heading line — preserves the section body).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "Abs path to markup file." },
                    "edits": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "target": { "type": "string", "description": "Type:Value target (e.g. 'heading:Setup', 'table:0', 'tag:div', 'id:app')." },
                                "action": {
                                    "type": "string",
                                    "enum": ["replace", "delete", "insert_before", "insert_after"],
                                    "description": "replace: swap entire node/section. delete: remove node/section. insert_before: inject before target without touching it. insert_after: inject after heading line, preserving section body."
                                },
                                "code": { "type": "string", "description": "Content to insert or replacement content (required for replace/insert_before/insert_after)." }
                            },
                            "required": ["target", "action"]
                        }
                    }
                },
                "required": ["file", "edits"]
            }
        }),
        // ── SQL Surgery ───────────────────────────────────────────────────
        json!({
            "name": "cortex_act_sql_surgery",
            "description": "Edit DDL (CREATE TABLE etc.) in massive SQL dumps without loading the full file. Targeted by statement type and name.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "Abs path to SQL file." },
                    "edits": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "target": { "type": "string", "description": "Type:Name (e.g. 'create_table:users')." },
                                "action": { "type": "string", "enum": ["replace", "delete"] },
                                "code":   { "type": "string", "description": "Full replacement statement (required for replace)." }
                            },
                            "required": ["target", "action"]
                        }
                    }
                },
                "required": ["file", "edits"]
            }
        }),

        // ── Synchronous Shell Exec ────────────────────────────────────────
        json!({
            "name": "cortex_act_shell_exec",
            "description": "Run a shell command synchronously and return stdout/stderr. Hard timeout (default 10 s). Use `cwd` to target any directory including sibling projects — this replaces the need for cortex_mesh_remote_shell. For long-running builds use cortex_act_run_async instead.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command":      { "type": "string",  "description": "Shell command to run." },
                    "cwd":          { "type": "string",  "description": "Working directory (optional)." },
                    "timeout_secs": { "type": "integer", "description": "Hard timeout in seconds. Default 10.", "default": 10 }
                },
                "required": ["command"]
            }
        }),
        // ── Batch Execute (Meta-Tool) ─────────────────────────────────────
        json!({
            "name": "cortex_act_batch_execute",
            "description": "Execute an array of ANY Cortex tool calls in a single round-trip — mix AST, Act, and Mesh tools freely. Each operation specifies a tool_name and its parameters. Results are collected per-operation — one failure does not abort the rest.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "operations": {
                        "type": "array",
                        "description": "Ordered list of operations to execute.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "tool_name":  { "type": "string", "description": "Any Cortex tool name (e.g. 'cortex_act_edit_ast', 'cortex_code_explorer', 'cortex_mesh_remote_tool_call')." },
                                "parameters": { "type": "object", "description": "Parameters for the tool." }
                            },
                            "required": ["tool_name", "parameters"]
                        }
                    }
                },
                "required": ["operations"]
            }
        }),
        // ── Memory Retriever ───────────────────────────────────────────
        json!({
            "name": "cortex_memory_retriever",
            "description": "Search past agent decisions in global memory (semantic + keyword hybrid). Call BEFORE any research or exploration — the answer may already be cached. Returns ranked entries: intent, decision, tags, files_touched.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query":        { "type": "string",  "description": "Natural-language search query." },
                    "project_path": { "type": "string",  "description": "Filter to entries matching this project path substring." },
                    "tags":         { "type": "array",   "items": { "type": "string" }, "description": "Filter by tags (case-insensitive)." },
                    "start_date":   { "type": "string",  "description": "ISO-8601 date/datetime lower bound (inclusive)." },
                    "end_date":     { "type": "string",  "description": "ISO-8601 date/datetime upper bound (inclusive)." },
                    "top_k":        { "type": "integer", "description": "Max results. Default 5.", "default": 5 }
                },
                "required": ["query"]
            }
        }),
        // ── Semantic Code Search ───────────────────────────────────────
        json!({
            "name": "cortex_semantic_code_search",
            "description": "Find the most relevant indexed source-code symbols (functions, structs, classes, etc.) using vector ANN search over the `code_nodes` LanceDB table built by the cortex-sync background indexer. Use this INSTEAD of grep when you need to locate code by concept rather than exact name. cortex-sync must be running for results to appear.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query":        { "type": "string",  "description": "Natural-language description of the code you are looking for (e.g. 'authentication middleware', 'database connection pool')." },
                    "project_path": { "type": "string",  "description": "Absolute path to the workspace root. Omit to search across all indexed projects." },
                    "limit":        { "type": "integer", "description": "Max number of symbols to return. Default 5.", "default": 5 },
                    "extract_code":   { "type": "boolean", "description": "When true, reads each matched source file and injects the exact code body using tree-sitter — one-shot RAG that eliminates a follow-up cortex_code_explorer call. Default false.", "default": false },
                    "min_similarity": { "type": "number",  "description": "Minimum cosine similarity threshold [0.0–1.0]. Results below this score are filtered out. Default 0.0.", "default": 0.0 }
                },
                "required": ["query"]
            }
        }),
        // ── Exact / Ripgrep-style Search ──────────────────────────────
        json!({
            "name": "cortex_search_exact",
            "description": "Deterministic regex search over source files using the same ignore-aware walker as ripgrep. Use for exact variable names, import paths, error codes, or any literal string that vector search would miss. Returns file paths and 1-based line numbers for every match.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "regex_pattern":  { "type": "string", "description": "Regex pattern to search for (Rust `regex` crate syntax, e.g. 'fn handle_auth' or 'TODO|FIXME')." },
                    "project_path":   { "type": "string", "description": "Absolute path to the workspace root to search. Omit to use the current working directory." },
                    "file_extension": { "type": "string", "description": "Optional extension filter, e.g. 'rs', 'ts', '.py'. Omit to search all files." }
                },
                "required": ["regex_pattern"]
            }
        }),
        // ── Self-Evolution: Learn Rule ─────────────────────────────────────
        json!({
            "name": "cortex_learn_rule",
            "description": "Persist a newly discovered constraint or best-practice rule into the agent_rules LanceDB table. Rules are injected at every session start via cortex://rules/active, making them permanent without manual file edits. Use this when you discover a project-specific pattern, forbidden approach, or hard architectural constraint.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scope": { "type": "string", "description": "Category for the rule (e.g. 'refactor', 'database', 'architecture', 'testing'). Used to group rules in the active list." },
                    "rule":  { "type": "string", "description": "The constraint or best-practice text to memorise (e.g. 'Never create a new function without running cortex_semantic_code_search first')." }
                },
                "required": ["scope", "rule"]
            }
        }),
        // ── Write File ────────────────────────────────────────────────────────
        json!({
            "name": "cortex_write_file",
            "description": "Write content to a file, creating parent directories automatically. Use for creating new files from scratch without shell-escaping risks. For editing existing files use cortex_act_edit_ast or cortex_act_edit_markup instead.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file_path": { "type": "string", "description": "Absolute or cwd-relative path to the file to write." },
                    "content":   { "type": "string", "description": "Full content to write. Overwrites existing file." }
                },
                "required": ["file_path", "content"]
            }
        }),
        // ── MCP Worker Hot Reload ─────────────────────────────────────────
        json!({
            "name": "cortex_mcp_hot_reload",
            "description": "Request a supervised hot-reload of the active cortex-mcp worker process. Sends a success response, waits briefly for stdout flush, then exits worker with code 42 for supervisor restart.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "reason": { "type": "string", "description": "Optional reason string for stderr logging." }
                }
            }
        }),
        // ── Safe FS Operations ────────────────────────────────────────────
        json!({
            "name": "cortex_fs_manage",
            "description": "Safe Rust-native file-system operations (delete, rename, move, copy) that automatically fire a Vector DB tombstone/re-index event to cortex-sync. Use this INSTEAD of shell `rm` / `mv` so the code-node index stays in sync without manual intervention.\n\nActions:\n- `delete` — remove file or directory; purges all code_nodes rows.\n- `rename` — rename a file in-place; tombstones old path, indexes new path.\n- `move`   — alias for rename (can cross directories).\n- `copy`   — duplicate a file; queues index of the destination.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action":   { "type": "string", "enum": ["delete", "rename", "move", "copy"], "description": "Operation to perform." },
                    "path":     { "type": "string", "description": "Absolute path of the source file or directory." },
                    "new_path": { "type": "string", "description": "Absolute destination path (required for rename / move / copy)." }
                },
                "required": ["action", "path"]
            }
        }),
        // ── LSP Hover ─────────────────────────────────────────────────────
        json!({
            "name": "cortex_lsp_hover",
            "description": "Query the Language Server for hover information (inferred type, doc-comment, signature) at a specific source position. Bridges the AST structural view with live LSP type inference — use this when you need to know what type a variable is, or what methods are available on it.\n\nRequires the appropriate LSP server to be installed and in $PATH:\n- Rust → `rust-analyzer`\n- Python → `pyright-langserver`\n- TypeScript/JavaScript → `typescript-language-server`\n- Go → `gopls`\n\nTIP: Use `cortex_symbol_analyzer action=read_source` first to find the exact line/character of the symbol you want to inspect.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file":      { "type": "string", "description": "Absolute path to the source file." },
                    "line":      { "type": "integer", "description": "0-based line number (LSP convention)." },
                    "character": { "type": "integer", "description": "0-based column / character offset (LSP convention)." }
                },
                "required": ["file", "line", "character"]
            }
        }),
        // ── LSP Go-To-Definition ──────────────────────────────────────────
        json!({
            "name": "cortex_lsp_goto_def",
            "description": "Ask the Language Server where a symbol at a given position is defined. Returns `file:line:col` (1-based display). Useful for tracing call chains across crate boundaries without guessing import paths.\n\nSame LSP server requirements as `cortex_lsp_hover`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file":      { "type": "string", "description": "Absolute path to the source file." },
                    "line":      { "type": "integer", "description": "0-based line number." },
                    "character": { "type": "integer", "description": "0-based column / character offset." }
                },
                "required": ["file", "line", "character"]
            }
        }),
    ]
}


