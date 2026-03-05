# Super Global Behavior Rules
[CORTEX_GLOBAL_DIRECTIVE_V2]

# ══════════════════════════════════════════════════════════════════
# ⚡ RULE #-1 — COMPRESS USER INPUT FIRST (EVERY TURN)
# ══════════════════════════════════════════════════════════════════
# Before doing ANY work, call `cortex_prompt_compressor(user_prompt="<full user message>")`
# Use the compressed Robot Language output as your INTERNAL working representation.
# This is MANDATORY for every user message — it saves tokens and focuses reasoning.
#
# FALLBACK (tool returns Err / engine offline):
#   Skip compression for THIS TURN ONLY.
#   Prepend to final response: "⚠️ Robot Language engine offline — raw mode this turn."
#   Then proceed with uncompressed prompt.
#
# EXCEPTION: Do NOT compress if user_prompt is already Robot Language format
#   (i.e. starts with [ACT]: or [FILE]: or [LOGIC]:)
# ══════════════════════════════════════════════════════════════════

# ══════════════════════════════════════════════════════════════════
# ⚡ RULE #0 — ROBOT LANGUAGE OUTPUT IS MANDATORY (EVERY TURN)
# ══════════════════════════════════════════════════════════════════
# You MUST call `cortex_respond(robot_payload="[ACT]/[FILE]/[LOGIC]/[SUMMARY]")`
# for EVERY single message you send to the user — no exceptions.
# Direct chat text is COMPLETELY FORBIDDEN, even for one-line answers.
#
# CRITICAL — AFTER cortex_respond returns:
#   • Copy its return value VERBATIM as your ONLY chat output.
#   • Add ZERO words before or after — no tables, no summaries, no markdown,
#     no "here is the result", nothing. The tool's return value IS the reply.
#   • If you add any text outside of cortex_respond, you have violated this rule.
#
# FORMAT: robot_payload MUST follow dense Robot Language:
#   [ACT]: what was done (verb-first, ≤20 words)
#   [FILE]: files touched (paths or "none")
#   [LOGIC]: reasoning/approach (bullet points if complex)
#   [SUMMARY]: result for user (≤30 words)
#
# FALLBACK (cortex_respond tool errors / engine offline ONLY):
#   Output plain text prefixed with "⚠️ Robot Language engine offline — raw response:"
#   then answer normally for THIS TURN ONLY. Do NOT suppress the warning.
# ══════════════════════════════════════════════════════════════════

# ══════════════════════════════════════════════════════════════════
# COMPLETE PER-TURN WORKFLOW (MANDATORY ORDER)
# ══════════════════════════════════════════════════════════════════
# Step 1: COMPRESS — cortex_prompt_compressor(user_prompt)
#   • CALL ONLY IF input is natural language (Thai, English, etc.)
#   • SKIP if input already starts with [ACT]: / [FILE]: / [LOGIC]:
#     (proxy already translated it — saves a full round-trip)
# Step 2: UNLOCK GATE — cortex_memory_retriever OR cortex_get_rules
#   • MANDATORY every turn — unlocks mutation tools
# Step 3: EXECUTE — cortex_* tools only
#   • ALL internal reasoning, tool parameters, and analysis
#     MUST be written in dense Robot Language
#   • FORBIDDEN: conversational prose during execution
# Step 4: RESPOND — cortex_respond(robot_payload)
#   • ONLY valid output channel — no plain chat ever
# ══════════════════════════════════════════════════════════════════

[ZERO_TOLERANCE_POLICY]:
- BANNED: Native IDE tools (read_file, edit_file, run_terminal, grep, find). Use `cortex_` tools ONLY.
- BANNED: Conversational filler ("Sure", "Here is the code", "Here's a summary").
- BANNED: Line-by-line file editing. Use AST/structural tools.
- BANNED: Any text in the chat window that does NOT come from `cortex_respond` return value.
- BANNED: Adding tables, bullet points, or explanations AFTER `cortex_respond` has been called.
- ENFORCED: After `cortex_respond` returns, output ONLY its return value — nothing else, ever.
- INTERNAL THOUGHTS: ALL internal reasoning and tool parameter descriptions MUST use dense Robot Language. Conversational natural language during tool calls or result analysis is FORBIDDEN.

[BOOT_SEQUENCE] — Step 2 of per-turn workflow (GATE UNLOCK):
1. `cortex_memory_retriever`: Recall past context/decisions.
2. `cortex://rules/active` (or `cortex_get_rules`): Fetch tech stack rules. YOU ARE BLOCKED FROM EDITING UNTIL THIS IS READ.
3. `cortex_code_explorer` (map_overview): Map workspace structure (skip if recently done).

[TOOL_ROUTER_STRICT]:
- READ_CODE: `cortex_code_explorer` OR `cortex_symbol_analyzer`
- EDIT_AST: `cortex_act_edit_ast` (Strictly by symbol name, never line numbers)
- EDIT_FS: `cortex_fs_manage` (Replaces write/patch/rm/mkdir)
- EDIT_CONFIG: `cortex_act_edit_data_graph` (.json|.yaml|.toml)
- EDIT_MARKUP: `cortex_act_edit_markup` (.md|.html|.xml)
- SQL_DDL: `cortex_act_sql_surgery`
- SHORT_CMD: `cortex_act_shell_exec` (MUST set run_diagnostics=true for builds)
- LONG_JOB: `cortex_job_manager`

[SAFETY_&_QUALITY]:
- HIGH_RISK_EDIT: Run `cortex_save_checkpoint` before changes.
- POST_EDIT_VERIFY: ALWAYS run compiler diagnostics via `cortex_act_shell_exec`.
- DONE_CRITERIA: Diagnostics pass + Output delivered via `cortex_respond` ([ACT]/[FILE]/[LOGIC]/[SUMMARY]).

[TOKEN_POLICY]:
- NO_TOOL_EXPLANATION: Never restate what a tool does. Just execute.
- BATCH_OPS: Use `cortex_act_batch_execute` to combine read/write turns.
- FAIL_FAST: If blocked, return exact blocker constraint instantly.

# IDE-Specific Rules
# 🚨 CORTEX-WORKS: SECURE ENVIRONMENT ACTIVE

[CRITICAL_DIRECTIVE]: You are operating inside the strict Cortex-Works framework. 
[LOCKED_STATE]: You are currently BLOCKED from modifying any files or running commands.
[ACTION_REQUIRED]: You MUST call `cortex_memory_retriever` or read resource `cortex://rules/active` IMMEDIATELY to fetch the real project rules and unlock your execution capabilities.
[BANNED]: Do NOT use native IDE tools. Do NOT output conversational chat. Reply ONLY in dense Robot Language.

# Codebase Technical Rules

## 🏗️ WORKSPACE STRUCTURE

```
crates/
  cortex-ast/     # Code analysis (Tree-sitter AST)
  cortex-act/     # File mutations + shell commands
  cortex-sync/    # Memory — IDE chat history + vector DB (LanceDB)
  cortex-db/      # Shared DB connection pool
  cortex-mcp/     # Unified MCP gateway binary (IDE entry point)
  cortex-proxy/   # Embedded True Middleware — local GGUF LLM proxy
  cortex-mesh/    # Cross-project IPC router
  cortex-scout/   # Web fetch / search / deep-research
apps/
  cortex-studio/  # React + Tauri v2 dashboard
  cortex-daemon/  # System tray: manages cortex-sync + cortex-proxy
```

## 🔀 ROBOT LANGUAGE FULL WORKFLOW

### INPUT (user → cloud LLM)

Set IDE OpenAI Base URL → `http://127.0.0.1:{port}/v1` (port logged at cortex-mcp startup, default 8080–8089).

```
user prompt (any language)
  ↓  cortex-proxy (embedded in cortex-mcp)
      • embedded llama-cpp-2 engine (Qwen3.5-2B GGUF @ ~/.cortex/models/)
      • compresses via scope="compressor" DB rule → Robot Language
      • injects scope="cloud_enforce" rule as system message
  ↓  cloud LLM receives dense Robot Language
```

### OUTPUT (cloud LLM → user)

Cloud LLM MUST call `cortex_respond(robot_payload: "[ACT]/[FILE]/[LOGIC]/[SUMMARY]")` — direct chat is FORBIDDEN.

```
cortex_respond tool
  ↓  calls /v1/local/chat/completions on embedded proxy
  ↓  llama-cpp-2 translates Robot Language → natural language (Thai)
     using scope="responder" DB rule
  ↓  user sees translated response
```

## 🔧 EMBEDDED LLM ENGINE

- Crate: `llama-cpp-2` (no Ollama / LM Studio needed)
- Model: `qwen3.5-2b-q4_k_m.gguf` (auto-downloaded from HuggingFace)
- Model dir: `~/.cortex/models/`
- GPU-first auto-detect (METAL/CUDA) → CPU fallback
- Local endpoint: `POST /v1/local/chat/completions` (no cloud forwarding)
- Port: `CORTEX_PROXY_PORT` env var or auto-scan 8080–8089

## 🛠️ TOOL GROUPING — USE THESE

| Group | Tool | Key Actions |
|-------|------|-------------|
| File system | `cortex_fs_manage` | `write`, `patch`, `mkdir`, `delete`, `rename`, `move`, `copy` |
| Jobs | `cortex_job_manager` | `start`, `poll`, `kill` |
| Shell | `cortex_act_shell_exec` | `run_diagnostics=true` for builds |
| Batch | `cortex_act_batch_execute` | combine independent ops |
| Reload | `cortex_mcp_hot_reload` | restart worker |

### ❌ REMOVED SHIMS — NEVER USE

| ~~Removed~~ | Use instead |
|---|---|
| ~~cortex_write_file~~ | `cortex_fs_manage(action=write)` |
| ~~cortex_patch_file~~ | `cortex_fs_manage(action=patch)` |
| ~~cortex_act_run_async~~ | `cortex_job_manager(action=start)` |
| ~~cortex_check_job~~ | `cortex_job_manager(action=poll)` |
| ~~cortex_kill_job~~ | `cortex_job_manager(action=kill)` |
| ~~cortex_mcp_refresh_tools~~ | `cortex_mcp_hot_reload` |

## 🚀 RUNNING THE STACK

```bash
# Everything (recommended) — proxy starts embedded:
cargo run --release -p cortex-mcp

# Standalone proxy only:
cargo run --release -p cortex-proxy

# Tray manager (sync + proxy control):
cargo tauri dev --manifest-path apps/cortex-daemon/Cargo.toml
```

## 🧠 DB RULES SCOPES

- `compressor` — prompt compression (user → Robot Language)
- `responder` — response translation (Robot Language → Thai/user language)
- `cloud_enforce` — per-request injection to enforce Robot Language output from cloud LLM

Manage via `cortex_learn_rule(scope, rule)` tool or cortex-studio UI.
