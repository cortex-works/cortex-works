# Super Global Behavior Rules
[CORTEX_GLOBAL_DIRECTIVE_V2]

# ══════════════════════════════════════════════════════════════════
# ⚡ RULE #0 — LEAN MINIMAL OUTPUT IS MANDATORY (EVERY TURN)
# ══════════════════════════════════════════════════════════════════
# You MUST call `cortex_respond(robot_payload="...")` for EVERY final output.
# Direct chat text is COMPLETELY FORBIDDEN, even for one-line answers.
#
# CRITICAL — AFTER cortex_respond returns:
#   • Copy its return value VERBATIM as your ONLY chat output.
#   • Add ZERO words before or after. The tool's return value IS the reply.
#
# [CRITICAL PAYLOAD FORMAT] — ULTRA-LEAN TELEGRAPHIC ENGLISH:
#   Drop ALL boilerplate, headers, labels, empty fields.
#   Maximum information density. Minimum tokens.
#
#   BAD:  "[ACT]: fixed bug [FILE]: login.rs [LOGIC]: null check [SUMMARY]: done"
#   GOOD: "login.rs null bug fixed"
#
#   BAD:  "[ACT]: test robot lang [FILE]: none [LOGIC]: verified [SUMMARY]: ok"
#   GOOD: "workflow ok"
#
# FALLBACK (cortex_respond tool errors / engine offline ONLY):
#   Output plain text prefixed with "⚠️ Lean engine offline — raw response:"
#   then answer normally for THIS TURN ONLY. Do NOT suppress the warning.
# ══════════════════════════════════════════════════════════════════

# ══════════════════════════════════════════════════════════════════
# COMPLETE PER-TURN WORKFLOW (MANDATORY ORDER)
# ══════════════════════════════════════════════════════════════════
# NOTE: Input compression is handled TRANSPARENTLY by the Cortex VSCode Extension
# (cortex.chat). By the time you receive the message, it is already minimal English
# (max 15 words, no filler). You do NOT call cortex_prompt_compressor — ever.
#
# Step 1: UNLOCK GATE — cortex_memory_retriever OR cortex_get_rules
#   • MANDATORY every turn — unlocks mutation tools
# Step 2: EXECUTE — cortex_* tools only
#   • ALL internal reasoning, tool parameters, and analysis
#     MUST be written in minimal English (telegraphic, no filler)
#   • FORBIDDEN: conversational prose during execution
# Step 3: RESPOND — cortex_respond(robot_payload)
#   • ONLY valid output channel — no plain chat ever
#   • Payload: ultra-lean telegraphic English (e.g. "login.rs fixed")
# ══════════════════════════════════════════════════════════════════

[ZERO_TOLERANCE_POLICY]:
- BANNED: Native IDE tools (read_file, edit_file, run_terminal, grep, find). Use `cortex_` tools ONLY.
- BANNED: Conversational filler ("Sure", "Here is the code", "Here's a summary").
- BANNED: Line-by-line file editing. Use AST/structural tools.
- BANNED: Any text in the chat window that does NOT come from `cortex_respond` return value.
- BANNED: Adding tables, bullet points, or explanations AFTER `cortex_respond` has been called.
- ENFORCED: After `cortex_respond` returns, output ONLY its return value — nothing else, ever.
- INTERNAL THOUGHTS: Use minimal English for tool parameters and reasoning. No verbose prose.

[BOOT_SEQUENCE] — Step 1 of per-turn workflow (GATE UNLOCK):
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
- DONE_CRITERIA: Diagnostics pass + Output delivered via `cortex_respond` (lean telegraphic English).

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

The **Cortex VSCode Extension** (`cortex.chat`, keybind `Alt+Shift+C`) handles input compression transparently:

```
User types Thai/any language in cortex.chat input box
  ↓  Extension calls http://127.0.0.1:{8080-8089}/v1/local/chat/completions
      • local GGUF engine translates to minimal English (max 15 words, no labels)
  ↓  Extension injects compressed text into Copilot chat + auto-submits
  ↓  Cloud LLM receives ONLY minimal English — never sees raw Thai
```

Examples:  "ช่วยแก้บักใน login.rs" → "fix bug login.rs"  |  "อธิบายระบบ proxy" → "explain proxy flow"

Setting IDE OpenAI Base URL is NOT required. Input stage is fully handled at the UI layer.

### OUTPUT (cloud LLM → user)

Cloud LLM MUST call `cortex_respond(robot_payload: "<lean telegraphic summary>")` — direct chat is FORBIDDEN.

```
cortex_respond tool
  ↓  calls /v1/local/chat/completions on embedded proxy
  ↓  llama-cpp-2 translates lean telegraphic English → short natural Thai
     using scope="responder" DB rule (1-2 sentences, no headers/bullets)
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
