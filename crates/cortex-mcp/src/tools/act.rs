//! cortex-act tool schemas and name registry.
//!
//! Schemas are kept here (not in the library crate) so the library stays
//! focused on dispatch logic. `cortex-mcp` is the single source of truth
//! for the public MCP tool surface.

use serde_json::{Value, json};

/// Every cortex-act tool name, used to route incoming `tools/call` requests.
pub const TOOL_NAMES: &[&str] = &[
    "cortex_act_edit_ast",
    // FS god — replaces cortex_write_file + cortex_patch_file (compat shims kept in dispatch)
    "cortex_fs_manage",
    // Job manager — replaces cortex_act_run_async / cortex_check_job / cortex_kill_job
    "cortex_job_manager",
    "cortex_act_edit_data_graph",
    "cortex_act_edit_markup",
    "cortex_act_sql_surgery",
    "cortex_act_shell_exec",
    "cortex_act_batch_execute",
    "cortex_memory_retriever",
    "cortex_semantic_code_search",
    "cortex_search_exact",
    "cortex_learn_rule",
    "cortex_mcp_hot_reload",
    "cortex_lsp_hover",
    "cortex_lsp_goto_def",
    "cortex_test_runner",
    // Self-review mechanism
    "cortex_review_diff",
    // Second Brain — upsert-capable vector checkpoint system
    "cortex_save_checkpoint",
    "cortex_search_checkpoint",
    // Pre-flight prompt compressor — dispatched in mod.rs before TOOL_NAMES check
    // so it never reaches cortex_act::execute_single, but is listed here for schema
    // completeness and batch-execute routing correctness.
    "cortex_prompt_compressor",
    // Headless output router — the ONLY valid channel for the cloud LLM's final reply.
    // Dispatched in mod.rs before TOOL_NAMES check.
    "cortex_respond",
    // Unlisted compat shims (still dispatched but not advertised):
    // cortex_write_file, cortex_patch_file,
    // cortex_act_run_async, cortex_check_job, cortex_kill_job
    // cortex_mcp_hot_reload (deprecated alias handled by cortex-act dispatch)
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
        // (cortex_patch_file removed — use cortex_fs_manage action=patch)
        // ── Async Job Manager ─────────────────────────────────────────────
        json!({
            "name": "cortex_job_manager",
            "description": "Manage long-running background jobs. action=start: run a shell command asynchronously and return job_id immediately. action=poll: check status/output of a running job (returns status, exit_code, log_tail). action=kill: send SIGTERM to terminate a job.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action":       { "type": "string",  "enum": ["start", "poll", "kill"], "description": "start: launch command. poll: check status. kill: terminate." },
                    "command":      { "type": "string",  "description": "Shell command to execute (required for start)." },
                    "job_id":       { "type": "string",  "description": "Job ID returned by start (required for poll/kill)." },
                    "cwd":          { "type": "string",  "description": "Working directory (start only). Default: cwd." },
                    "timeout_secs": { "type": "integer", "description": "Hard timeout seconds (start only). Default 300.", "default": 300 }
                },
                "required": ["action"]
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

        // ── Synchronous Shell Exec + optional diagnostics ──────────────
        json!({
            "name": "cortex_act_shell_exec",
            "description": "Run a shell command synchronously and return stdout/stderr. Hard timeout default 10 s. Set run_diagnostics=true to auto-run compiler checks (cargo/tsc/go/mvn) based on manifest. For long-running builds use cortex_job_manager instead.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command":         { "type": "string",  "description": "Shell command to run (required unless run_diagnostics=true)." },
                    "cwd":             { "type": "string",  "description": "Working directory (optional)." },
                    "timeout_secs":    { "type": "integer", "description": "Hard timeout in seconds. Default 10 (60 when run_diagnostics=true).", "default": 10 },
                    "run_diagnostics": { "type": "boolean", "description": "When true, auto-detect manifest and run the correct compiler check. Ignores command field.", "default": false }
                }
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
        // ── Write File (removed — using cortex_fs_manage action=write) ───
        // ── Seamless Rebirth: MCP Worker Hot Reload ───────────────────────
        json!({
            "name": "cortex_mcp_hot_reload",
            "description": "Trigger the Seamless Rebirth protocol: (1) writes success response, (2) exits worker with code 42 so the supervisor restarts it, (3) new binary auto-emits notifications/tools/list_changed on boot so the IDE refreshes its tool cache. Call this after `cargo build --release -p cortex-mcp` finishes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "reason": { "type": "string", "description": "Optional reason string for tracing logs." }
                }
            }
        }),
        // ── File System God (write / patch / mkdir / delete / rename / move / copy) ──
        json!({
            "name": "cortex_fs_manage",
            "description": "Safe FS operations (write, patch, mkdir, delete, rename, move, copy). ALWAYS use this instead of shell commands. For operations like delete/mkdir/copy/move, you MUST provide an array of 'paths' to process multiple items in a single turn. For write/patch, provide the primary file in paths[0]. Auto-fires Vector DB tombstones to keep code_nodes index in sync.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action":   { "type": "string", "enum": ["write", "patch", "mkdir", "delete", "rename", "move", "copy"], "description": "Operation to perform." },
                    "paths":    { "type": "array", "items": { "type": "string" }, "description": "Path list. For write/patch use paths[0]. For rename/move/copy use paths[0]=source, paths[1]=destination. For delete/mkdir you may pass multiple paths." },
                    "path":     { "type": "string", "description": "Legacy single-path fallback for backward compatibility." },
                    "new_path": { "type": "string", "description": "Legacy destination fallback for backward compatibility." },
                    "content":  { "type": "string", "description": "File content to write (required for write)." },
                    "type":     { "type": "string", "enum": ["env", "ini", "kv"], "description": "Key-value file format (required for patch)." },
                    "target":   { "type": "string", "description": "Key name to modify (required for patch)." },
                    "value":    { "description": "New value (required for patch action=set)." }
                },
                "required": ["action"]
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
        // ── TDD Test Runner ────────────────────────────────────
        json!({
            "name": "cortex_test_runner",
            "description": "Run a test command (e.g. 'cargo test', 'jest'). Strips ANSI noise and returns clean JSON with ONLY the assertion failures. Ideal for TDD.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "test_command":  { "type": "string",  "description": "Test command to run, e.g. 'cargo test test_name', 'npm run test', 'pytest tests/test_foo.py'." },
                    "cwd":           { "type": "string",  "description": "Working directory (optional)." },
                    "timeout_secs": { "type": "integer", "description": "Hard timeout. Default 120 s.", "default": 120 }
                },
                "required": ["test_command"]
            }
        }),
        // ── Self-Review Diff ──────────────────────────────────────
        json!({
            "name": "cortex_review_diff",
            "description": "Run `git diff` and parse the output into a compact, AI-readable JSON structure. Context lines are stripped — only added (+), removed (-), and hunk (@@ ) lines are kept. This saves ~70% of tokens vs raw diff. Use BEFORE every `git commit` to catch unintended changes, debug logs, or formatting noise.\n\nReturns: { truncated, total_diff_lines, files: [{ file, changes: [{ type, line, content }] }] }",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "staged_only": { "type": "boolean", "description": "When true, runs `git diff --staged` (index vs HEAD). Default false (working tree vs HEAD).", "default": false },
                    "cwd":         { "type": "string",  "description": "Git repository root or sub-directory (optional)." }
                }
            }
        }),
        // ── Second Brain — Vector Checkpoint System ───────────────
        json!({
            "name": "cortex_save_checkpoint",
            "description": "Upsert a named logic blueprint into the isolated `agent_checkpoints` vector table. If a checkpoint with the same `concept_key` exists it is deleted before insertion (no stale blueprints). Use to crystallise complex logic flows, configs, or architecture so they can be recalled instantly.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "concept_key": { "type": "string",  "description": "Unique identifier for this blueprint (e.g. 'auth_flow_v2', 'pdf_parser_logic')." },
                    "core_logic":  { "type": "string",  "description": "Dense, compressed representation of the logic, config, or blueprint to store." },
                    "tags":        { "type": "array",   "items": { "type": "string" }, "description": "Semantic labels for filtering (e.g. ['auth', 'jwt'])." }
                },
                "required": ["concept_key", "core_logic"]
            }
        }),
        json!({
            "name": "cortex_search_checkpoint",
            "description": "Vector ANN search over the isolated `agent_checkpoints` table. Returns matching blueprints with `concept_key`, `core_logic`, and `tags`. Falls back to keyword LIKE search when the embedding model is unavailable.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string",  "description": "Natural-language description of the blueprint you are looking for." },
                    "limit": { "type": "integer", "description": "Max results to return. Default 3.", "default": 3 }
                },
                "required": ["query"]
            }
        }),
        // ── Local Brain Gateway — Pre-flight Prompt Compressor ────────────────────
        json!({
            "name": "cortex_prompt_compressor",
            "description": "Send a verbose or non-English user prompt to the configured LOCAL/fast LLM and get back a dense 'Robot Language' (telegraphic developer shorthand) payload. Resolves the 'local' profile first, then falls back to the active profile.\n\nOutput lines:\n[FILE]: paths or N/A\n[ACT]: imperative action\n[LOGIC]: constraints / acceptance criteria\n[CONTEXT]: extra facts",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "user_prompt": {
                        "type": "string",
                        "description": "The verbose or non-English prompt to compress into telegraphic developer shorthand."
                    }
                },
                "required": ["user_prompt"]
            }
        }),
        // ── Headless Output Router ────────────────────────────────────────────────
        json!({
            "name": "cortex_respond",
            "description": "MANDATORY final-output tool. The Cloud LLM is FORBIDDEN from replying via standard chat. It MUST deliver its final answer ONLY by calling this tool with a dense Robot Language payload. The payload is translated to natural Thai + Markdown by the local LLM and returned as the user-visible response. Any direct chat output is a system failure.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "robot_payload": {
                        "type": "string",
                        "description": "Dense Robot Language summary of what was done and the result ([ACT]: ..., [FILE]: ..., [LOGIC]: ..., [SUMMARY]: ...). This is translated to Thai/Markdown for the user."
                    }
                },
                "required": ["robot_payload"]
            }
        }),

    ]
}


