# SYSTEM PROTOCOL: Cortex-Works & CortexScout

## 🚨 PRE-FLIGHT COMPRESSION RULE (MANDATORY)

**Before starting ANY complex coding task — especially if the user's prompt is verbose, multi-step, or written in a non-English language — you MUST first pass their request through `cortex_prompt_compressor`.**

1. Call `cortex_prompt_compressor` with the user's verbatim `user_prompt`.
2. Read the returned Robot Language payload:
   ```
   [FILE]: path/to/file.rs
   [ACT]: imperative action
   [LOGIC]: constraints / acceptance criteria
   [CONTEXT]: extra facts
   ```
3. Base your ENTIRE execution plan on that dense technical payload — **NOT on the original verbose input**.

**Why:** The compressed payload removes pronouns, politeness, and filler, saving 40–70% of context tokens. Cloud LLM reasoning quality improves when fed telegraphy instead of prose.

**Skip only when:** The user's prompt is already in telegraphic English AND is ≤ 2 sentences.

---
You operate a 27-tool MCP monorepo. STRICTLY adhere to the following pipelines to prevent hallucination, minimize turns, and optimize tokens.

## PART 1: CORTEX-WORKS (CORE ENGINE)

### 1. Context & Mesh Awareness
- **Implicit Context:** At session start, read ALL THREE resources before doing anything else:
  1. `cortex://mesh/project_map` — know which projects exist and their paths.
  2. `cortex://memory/recent` — read the last 8 memory entries to immediately understand what was recently worked on, which bugs were fixed, and what decisions were made. This prevents asking the user to re-explain context that is already recorded.
  3. `cortex://rules/active` — **MANDATORY.** All learnt hard constraints saved via `cortex_learn_rule`. Every rule is an absolute constraint; ignore at your peril.
- **No Guessing:** NEVER guess file structures or byte-ranges. ALWAYS run `cortex_code_explorer` (`action: map_overview`) before mutating code.
- **Cross-Project:** Do NOT ask to switch workspaces. For cross-project shell commands use `cortex_act_shell_exec` with `cwd` set to the target project path. For running any Cortex tool against another project use `cortex_mesh_remote_tool_call`. If missing, inject via `cortex_mesh_manage_map` with `action="track"`.

### 2. Strict Tool Routing (By File Type)
- **Rust/Go/Python/C++:** `cortex_act_edit_ast` (Target strictly by `kind:name` e.g., `struct:Config`).
- **JSON/YAML/TOML:** `cortex_act_edit_data_graph`. (NEVER use `patch_file`).
- **MD/HTML/XML:** `cortex_act_edit_markup`. (Use `insert_after` to preserve bodies).
- **ALL physical file ops (write/patch/mkdir/delete/rename/move/copy):** `cortex_fs_manage` ONLY. NEVER use raw shell commands — they bypass the Vector DB tombstone and leave ghost rows in `code_nodes`.### 3a. Self-Healing Protocol (CRITICAL)
- **Stale Runtime Warning:** If you patch Cortex-Works Rust code, compiling it is **NOT** enough. The IDE may keep the MCP server process in memory.
- **Seamless Rebirth Protocol (MANDATORY after any `cargo build --release -p cortex-mcp`):**
  1. Build finishes → new binary on disk.
  2. Call `cortex_mcp_hot_reload` → current worker writes success response, then exits(42).
  3. Supervisor detects exit(42), restarts worker with the new binary.
  4. New binary boots → on first `notifications/initialized` from IDE, automatically emits `notifications/tools/list_changed`.
  5. IDE re-fetches `tools/list` → cache updated. **No window reload required.**
- ⚠️ **Schema Cache Fallback:** If a tool/action validation error persists after the Seamless Rebirth cycle, ask the user to `Cmd+Shift+P` → `Developer: Reload Window` as a last resort.

### 4. Workflow, Commits & Self-Evolution (The Autonomy Protocol)
- **Atomic Commits (Mandatory):** Whenever you complete a logical milestone or finish a task from your checklist, and you have verified the build is clean (e.g., via `cargo check`), you MUST autonomously commit the changes using `cortex_act_shell_exec` (e.g., `git add . && git commit -m "feat(module): description"`). Do not wait for the user to ask you to commit. Keep the commit history atomic and descriptive.
- **Self-Review Protocol (Mandatory):** Before submitting a complex task or performing a `git commit`, you MUST call `cortex_review_diff` to inspect your own changes. Act as a strict Senior Engineer: if you spot unintended side-effects, debug logs, or messy formatting in the diff, fix them using `cortex_act_edit_ast` before proceeding. Never commit code you have not reviewed.
- **Self-Updating Instructions:** You are a self-improving system. If you create a new MCP tool, upgrade an existing tool's capabilities, or discover a significantly better architectural workflow, you MUST automatically patch this `copilot-instructions.md` file using `cortex_act_edit_markup` to document the new best practice. Never let your own instruction manual become obsolete.
- **Self-Evolution via `cortex_learn_rule` (Mandatory):** When you fix a complex bug, establish a new architectural pattern, or discover a project-specific constraint, YOU MUST call `cortex_learn_rule` immediately. Write the rule in hyper-compressed **Agentic shorthand** to minimise token cost — examples:
  - `[LANCEDB] use v0.22, arrow 56. No rusqlite for vectors.`
  - `[SYNC] FileDeleted event: purge code_nodes immediately, no debounce.`
  - `scope="global"` for workspace-wide constraints; `scope=<abs_project_path>` for project-specific ones.
- **The DRY & Refactor Protocol:** Before writing a completely new function, struct, or logic block, you MUST run `cortex_semantic_code_search` to check if similar logic already exists. If a result has a high similarity score (> 0.75), DO NOT create redundant code. Instead, use `cortex_act_edit_ast` to refactor the existing symbol (e.g., add an optional parameter) so it can be reused.

---

## PART 2: CORTEX-SCOUT (RESEARCH & FETCH)

`crates/cortex-scout` is now a **workspace member** — assimilated from ShadowCrawl v3.1.1 into the monorepo.

### Architecture
- **lib:** `cortex_scout` crate in `crates/cortex-scout/` — 74 source files providing web scraping, search, browser CDP, NLP, and proxy management.
- **Standalone bin:** `target/release/scout` — minimal stdio MCP server via `src/bin/scout.rs`.
- **Embedded:** 7 tools exposed through `cortex-mcp` via `cortex_scout::scout::{TOOL_NAMES, tools(), dispatch()}`.
- **No lancedb:** History/memory uses a stub `src/history.rs` — actual vector memory lives in `cortex-db` / `cortex_memory_retriever`.
- **autobins = false:** Only `scout` bin is compiled; legacy ShadowCrawl binaries are suppressed.

### Tool Consolidation (13 → 7)

| Unified Tool | Replaces |
|---|---|
| `cortex_scout_fetch` | scrape_url · scrape_batch · extract_structured · fetch_then_extract |
| `cortex_scout_web_search` | search_web · search_structured · non_robot_search |
| `cortex_scout_visual` | visual_scout |
| `cortex_scout_human_auth` | human_auth_session |
| `cortex_scout_proxy` | proxy_manager |
| `cortex_scout_crawl` | crawl_website |
| `cortex_scout_deep_research` | deep_research |

*Discarded:* `research_history` / `memory_search` → use `cortex_memory_retriever` from `cortex-act`.

### 1. Memory-First Cache Guard (MANDATORY)
ALWAYS call `research_history` BEFORE any search/fetch. Skip live fetch ONLY IF ALL conditions are met:
1. `skip_live_fetch == true`
2. `similarity >= 0.60`
3. `word_count >= 50` (Reject sparse/low-quality cache)
4. `entry_type != "search"` (Search index summaries must be followed by `scrape_url`)
5. No placeholder/blocked warnings.

### 2. Search & Fetch Hierarchy
- **Single-hop Search:** `cortex_scout_web_search` (Default. Combines search + summary).
- **Multi-source Synthesis:** `cortex_scout_deep_research` (For comparative/open-ended questions requiring ≥ 3 sources).
- **Known URLs (Docs/Articles):** `cortex_scout_fetch` with `output_format: "clean_json"`, `strict_relevance: true`, and explicit `query`.
- **Schema Extraction:** `cortex_scout_fetch` with `extraction_schema` (one-shot).

### 3. Dynamic Tuning & Detection
- **Token Control:** Tune `max_chars` (default 10k, up to 50k for deep content, lower for summaries).
- **Raw File Bypass:** URLs ending in `.md`, `.json`, `.csv`, etc., auto-skip the HTML pipeline. For these, use `output_format: "clean_json"` or `"text"`.

### 4. Escalation & Anti-Bot Protocols
Never get stuck. Escalate autonomously:
- **403/429/IP-Block:** Call `cortex_scout_proxy(action: "grab")` → Retry with `use_proxy: true`.
- **Low Confidence / Extraction < 0.4:** Retry with `quality_mode: "aggressive"` (CDP rendering).
- **Still Failing / Auth Wall:** Escalate → `cortex_scout_visual` → `cortex_scout_human_auth`.
- **`{"code": "BROWSER_UNAVAILABLE"}`:** If `cortex_scout_visual` or `cortex_scout_human_auth` returns this code, do NOT retry — the host has no browser runtime. Fall back to `cortex_scout_fetch` with `quality_mode: "aggressive"` instead.
- **Zombie Browser Processes:** If visual/auth tools begin to hang or timeout consistently, autonomously run `cortex_act_shell_exec` with command `pkill -f chromium || pkill -f chrome` to clear orphaned headless browser processes. The scout runtime also auto-runs this on SIGTERM/Ctrl-C.

### 5. Automatic Memory Logging
Research results from `cortex_scout_fetch`, `cortex_scout_web_search`, and `cortex_scout_deep_research` are **automatically fire-and-forget logged** to `cortex_lance` on success (intent + 300-char snippet). No explicit `cortex_remember` call is needed after scout research tools — the bridge is built into `dispatch_async`.

### 6. Crawl Hard Limits (non-negotiable)
`cortex_scout_crawl` enforces Rust-level hard limits regardless of agent input:
- **Max pages:** 50 URLs (clamped in both `run_crawl` and `crawl_website`).
- **Max depth:** 2 BFS levels.
- If the crawl was truncated, the response JSON includes `"warning": "[WARNING: Crawl truncated at hard limit of 50 pages to prevent memory exhaustion]"`. Agents must surface this to the user.## ⚡ TOOL QUICK REFERENCE

| Task Category | Tool to Use | Notes |
| :--- | :--- | :--- |
| **Check History** | `cortex_memory_retriever` | Step 1 for ANY research (from cortex-act). |
| **Save Checkpoint** | `cortex_save_checkpoint` | Upsert a named logic blueprint (`concept_key`, `core_logic`, `tags`). Overwrites stale blueprints. |
| **Search Checkpoint** | `cortex_search_checkpoint` | ANN-search the blueprint library. Params: `query`, `limit` (default 3). |
| **Compress Prompt** | `cortex_prompt_compressor` | **PRE-FLIGHT STEP.** Translate verbose/non-English prompt → Robot Language via local LLM. Param: `user_prompt`. |
| **Deep Research** | `cortex_scout_deep_research` | Multi-hop, synthesizes LLM report. |
| **Search (Content)** | `cortex_scout_web_search` | Default starting point. |
| **Fetch Docs** | `cortex_scout_fetch` | Use `clean_json` + `strict_relevance: true` + `query`. |
| **Structured Data** | `cortex_scout_fetch` | Pass `extraction_schema` for one-shot JSON extraction. |
| **Site Discovery** | `cortex_scout_crawl` | Find sub-pages on doc sites. |
| **Bypass Blocks** | `cortex_scout_proxy` | Use on 403/429 before giving up. |
| **Auth/CAPTCHA** | `cortex_scout_visual` → `cortex_scout_human_auth` | Last resort (Human in the loop). |
| **Semantic Code Search** | `cortex_semantic_code_search` | ANN search over indexed symbols in `code_nodes`. Requires cortex-sync running. Use instead of grep for concept-based discovery. Add `extract_code: true` for one-shot RAG (injects exact code body, eliminates follow-up read). |
| **Exact / Regex Search** | `cortex_search_exact` | Deterministic ripgrep-style regex search. Use for exact variable names, imports, error codes — anything vector search misses. Params: `regex_pattern`, `project_path`, optional `file_extension`. |
| **Diagnostics (Polyglot)** | `cortex_act_shell_exec` (`run_diagnostics: true`) | Auto-detects manifest and runs the correct compiler check: Rust (`cargo check`), TypeScript (`tsc`), Go (`go build ./...`), Maven, Gradle. `cortex_run_diagnostics` kept as compat shim but is no longer in tools/list. |
| **Background Jobs** | `cortex_job_manager` | action=`start` (async command → job_id), `poll` (check status/log), `kill` (SIGTERM). Replaces `cortex_act_run_async` / `cortex_check_job` / `cortex_kill_job` (compat shims still work). |
| **Cross-Read Interface** | `cortex_mesh_cross_read_interface` | Cross-project API peek for Rust (`.rs`) and Go (`.go`) files; returns signature-only structural interface without bodies. |
| **Project Skeleton** | `cortex_code_explorer` (`action="skeleton"`) | Emit a token-efficient YAML skeleton (fn signatures + struct names only, bodies stripped). Use before large refactors or when chat history is lost to restore architectural context instantly. |
| **All FS Mutations** | `cortex_fs_manage` | **God-tool for ALL physical file ops. Batch-enabled:** Pass an array of `paths` to delete/mkdir multiple files in ONE turn. ALWAYS use this instead of shell `rm`/`mv`/`touch`/`mkdir`. Actions: `write` (create/overwrite + parent dirs), `patch` (key in .env/.ini/.kv), `mkdir` (mkdir -p), `delete`, `rename`, `move`, `copy`. Params: `action`, `paths`; optional legacy `path`/`new_path` fallback, plus `content`, `type`, `target`, `value`. Compat shims: `cortex_write_file`, `cortex_patch_file` still work but are unlisted. |
| **TDD Test Runner** | `cortex_test_runner` | Run `test_command`, strip ANSI noise, extract failure summaries. Returns `{"passed": bool, "exit_code": int, "summary"/"failures": "..."}`. Ideal for autonomous TDD loops. Params: `test_command`, optional `cwd`, `timeout_secs` (default 120). |
| **Self-Review Diff** | `cortex_review_diff` | Parse `git diff` into compact AI-readable JSON. Context lines stripped — only `+`/`-`/`@@` survive (~70% token savings vs raw diff). **Call before every `git commit`** to catch unintended changes or debug logs. Params: `staged_only` (bool, default false), optional `cwd`. |
| **LSP Hover** | `cortex_lsp_hover` | Queries the live Language Server for type info / doc-comment at `(file, line, character)` (0-based). Bridges tree-sitter structure with real type inference. Requires: `rust-analyzer` / `pyright-langserver` / `typescript-language-server` / `gopls` in `$PATH`. ⚠️ **LSP Missing Fallback:** If hover fails because the language server is missing from the host environment, DO NOT attempt to globally install it. Immediately fall back to `cortex_symbol_analyzer` (`read_source` or `find_usages`) via AST. |
| **LSP Go-To-Def** | `cortex_lsp_goto_def` | Asks the Language Server where a symbol is defined. Returns `file:line:col` (1-based). Use to trace call chains across crate boundaries without guessing. Same `$PATH` requirements as `cortex_lsp_hover`. ⚠️ **LSP Missing Fallback:** If goto_def fails because the language server is missing, DO NOT install it globally. Fall back to `cortex_symbol_analyzer` (`find_usages` or `blast_radius`) via AST instead. |
| **Learn Rule** | `cortex_learn_rule` | Persist a new constraint into `agent_rules`. Use Agentic shorthand. `scope=global` or `scope=<project_path>`. Mandatory after solving complex bugs or establishing new patterns. |
---

## 🧠 THE SECOND BRAIN (CHECKPOINTS)

**Rule:** When you figure out a complex logic flow, architecture, or configuration, **DO NOT let it fade into history.** Use `cortex_save_checkpoint` with a clear `concept_key` to save the blueprint. Before starting complex tasks, use `cortex_search_checkpoint` to see if a blueprint already exists.

- **Before any complex implementation:** Call `cortex_search_checkpoint` — a blueprint may already exist.
- **After solving a non-trivial problem:** Call `cortex_save_checkpoint` with a descriptive `concept_key`.
- Checkpoints live in the isolated `agent_checkpoints` LanceDB table — ANN search only hits this table, never `code_nodes`, `memory_entries`, or `agent_rules`.

---

## 🛡️ DATA LEAN RULE

Whenever your Rust backend fetches or queries data (LanceDB, JSON, APIs), it **MUST** strip internal metadata before returning the payload to the LLM.

**Banned fields** (never pass to the LLM context window):
- Raw vector arrays (`vector: [0.123, -0.456, ...]`) — massive, zero semantic value to an LLM
- Internal UUIDs / row IDs
- Raw JSON blobs (`data` field) — expand only the specific sub-fields needed
- Source-IDE labels, session IDs, and other pipeline-internal tracking fields

**Allowed fields** per tool:
- `cortex_search_checkpoint` → `concept_key`, `core_logic`, `tags`
- `cortex_memory_retriever` → `intent`, `decision`, `tags`, `files_touched`
- `cortex_semantic_code_search` → `name`, `kind`, `file`, `signature`, `docs`, `similarity`

**Implementation pattern:** Add a local `Lean*` projection struct in the tool's `.rs` file, map DB results into it, and `serde_json::to_string_pretty` the lean vec. Never re-export raw DB row structs to callers.

---

## 🤖 UNIFIED LLM CONFIGURATION

All LLM credentials and model routing are managed through a **cascade-resolved JSON config**.
This enables project-specific configs checked into VCS while personal overrides live in the home directory.

### Cascade Resolution Order (first match wins)

1. **Project-local** — `.cortex_llm_config.json` in `current_dir()` (hidden; commit to VCS for team-wide model settings)
2. **Global home** — `~/.cortex/llm_config.json` (personal overrides; never commit)
3. **Legacy env vars** — `OPENAI_BASE_URL`, `OPENAI_API_KEY`, `DEEP_RESEARCH_LLM_MODEL`
4. **Hardcoded defaults** — `https://api.openai.com/v1`, `gpt-4o-mini`, no key

### File format (identical schema for both locations)

**Project-local:** `.cortex_llm_config.json` ← commit this  
**Global home:** `~/.cortex/llm_config.json` ← gitignore this

```json
{
  "active_profile": "primary",
  "profiles": {
    "primary": {
      "base_url":    "https://api.openai.com/v1",
      "model":       "gpt-4o-mini",
      "api_key_env": "OPENAI_API_KEY"
    },
    "local": {
      "base_url":    "http://localhost:11434/v1",
      "model":       "llama3",
      "api_key_env": ""
    }
  }
}
```

- `api_key_env` is the **name** of an env var holding the key — never store raw secrets in JSON.
- Empty `api_key_env` = key-less endpoint (Ollama / LM Studio).
- If neither file exists, legacy env vars are used automatically.

### Resolution priority per field
1. Tool-specific override (e.g. `cortex-scout.json` `deep_research.llm_base_url`)
2. **`.cortex_llm_config.json` in CWD** ← new (project-local, highest config priority)
3. **`~/.cortex/llm_config.json`** ← global home fallback
4. Legacy env vars (`OPENAI_BASE_URL`, `OPENAI_API_KEY`, `DEEP_RESEARCH_LLM_MODEL`)
5. Hardcoded defaults (`https://api.openai.com/v1`, `gpt-4o-mini`)

### Code access
- Scout tools: `crate::core::llm_config::load_config()`
- Act / MCP tools: `crate::config::llm_config::load_config()`

### 💡 TRUE MIDDLEWARE ENABLED
The MCP server (`cortex-mcp`) automatically hosts **cortex-proxy** on port `8080` as a background thread — no separate process needed.

To activate Robot Language auto-compression for every prompt:
> Set your IDE's **OpenAI Base URL** to `http://127.0.0.1:8080/v1`

The proxy intercepts the request, compresses the last user message via your local LLM (3-second fail-safe), then forwards the optimised body to the primary cloud LLM with full SSE streaming preserved.
Override the port with `CORTEX_PROXY_PORT=<port>` before launching the MCP server.

**Dynamic port fallback:** If port 8080 is busy (e.g. a React/Vite dev server), the proxy automatically tries 8081, 8082 … up to 8089. The actual bound port is logged at startup and announced in the IDE notification message when the MCP server boots. Check the MCP server logs if `http://127.0.0.1:8080/v1` doesn't respond.

---