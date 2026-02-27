# Changelog

All notable changes to **cortex-sync** are documented here.  
Format follows [Keep a Changelog](https://keepachangelog.com/en/1.0.0/).

---

## [Unreleased]
### Changed
- Separated `cortex-sync-extension` and `cortex-studio` into their own dedicated repositories under `cortex-works` to simplify deployment and versioning.
- Enhanced README and documentation to clarify the background daemon role vs. the foreground desktop application.
- Removed obsolete files (e.g. `todo.md`, `AGENT_NOTES.md`).

---

## [0.5.0] — 2026-02-22

### Changed — Breaking: Architectural Pivot to Agent-Driven Memory

cortex-sync has pivoted from a **passive IDE-watcher daemon** to a **pure HTTP memory endpoint**. The agent (via CortexAST's `cortex_remember` MCP tool) is now the sole writer of memory entries.

#### Removed
- All passive IDE watchers: `src/adapters/` (vscode, cursor, claude_code), `src/ide_watcher.rs`, `src/watcher.rs`, `src/parser.rs`, `adapters.yml`
- Cargo dependencies: `rusqlite`, `glob`, `notify`, `notify-debouncer-full`, `serde_yaml`, `regex`
- Environment variable: `CORTEXSYNC_WATCH_PATH` (no longer needed)
- CLI flag: `--debug-config`

#### Added
- **`POST /api/remember`** endpoint in `src/api.rs`  
  Accepts `{ intent, decision, project_path, files_touched, tags, tool_calls, source_ide }`.  
  Enforces server-side truncation to 250 chars on `intent` and `decision` (guards the embedder against over-length LLM output).  
  Embeds intent with `model2vec-rs`, builds a `MemoryEntry`, and appends to the JSONL journal.
- **`AppState`** now carries `writer: Arc<Mutex<JournalWriter>>` and `embedder: Option<Arc<Embedder>>` — the main thread constructs both and injects them at startup.
- **Inline `truncate()` helper** in `src/api.rs` — Unicode-safe 250-char guard.

#### CortexAST (companion — [`v2.0.5`](https://github.com/cortex-works/CortexAST))
- New **`cortex_remember`** MCP tool: POSTs to `http://127.0.0.1:14333/api/remember`. Returns a graceful `[WARNING]` string (not an MCP error) when cortex-sync is offline so agent workflows are never interrupted.
- Added `ureq = "2.12"` (pure blocking HTTP — safe from the synchronous `run_stdio_server` loop).
- `cortex_get_rules` now injects `MEMORY_PROTOCOL` into every response: *"Always end your workflow by calling the `cortex_remember` tool. Do not ask for permission."*

---

## [0.2.0] — 2026-02-21

### Added

- **3-Tier Rule Engine config support** (`src/config.rs`)  
  New `CortexastConfig` and `RulesEngineConfig` structs (serde `Deserialize`) that
  parse `.cortexast.json` from the project root.  
  - `rules_engine.enable_sync` — boolean flag (default `true`) controlling whether
    CortexAST's `cortex_get_rules` tool loads the team-cluster tier.  
  - `rules_engine.team_cluster_id` — optional string identifying the shared team
    rule file under `~/.cortexast/cluster/`.  
  - `cortexast_cluster_dir()` — path helper returning `~/.cortexast/cluster/`.  
  - 4 unit tests covering: defaults-when-absent, full-block parse, `enable_sync=false`,
    and path-ends-in-`cluster`.

- **`~/.cortexast/cluster/` auto-init on startup** (`src/main.rs`)  
  `std::fs::create_dir_all` is called during the startup banner so the cluster
  directory exists before CortexAST ever tries to read from it.  
  The path is printed in the banner:  
  `[cortex_sync]  Cluster   : /Users/<you>/.cortexast/cluster`

- **Parser noise-opener stripping — Strategy B** (`src/parser.rs`)  
  `NOISE_OPENER_PREFIXES` static array (~60 entries) covering:  
  `"i will "`, `"i'll "`, `"let me "`, `"of course, i"`, `"sure, no problem"`,
  `"i'm going to"`, `"absolutely, i"`, `"happy to "`, `"i'd be glad"`, and more.  
  Added as Strategy B in `is_all_noise()`: a `starts_with(prefix)` check that
  fires _before_ the word-ratio heuristic (Strategy C), catching full planning
  sentences regardless of the tail content  
  (e.g. `"I will look into the terminal_mcp bug right away."` is now correctly
  classified as noise and stripped from `intent`).

### Fixed

- **`parse_intent` / `parse_decision` kept conversational preamble** (`src/parser.rs`)  
  The word-ratio heuristic (Strategy C) missed opener phrases where the majority
  of words were domain-specific (e.g. `"I will look into the terminal_mcp bug"`
  → ratio ≈ 0.22, below the 0.85 threshold).  
  Strategy B's prefix check resolves this; `intent` now starts with the first
  substantive sentence.

### Changed

- **`src/main.rs`** — added `mod config`; cluster dir init + banner line.
- **Startup banner** — phase label changed from `"Phase 4 (dashboard)"` to `"v0.2.0"`.
- **README.md** — features table updated: 3-Tier Rule Engine marked ✅ Production;
  two new rows added (`enable_sync` flag, `cluster/` auto-init); banner example
  updated with `Cluster` line and `v0.2.0` label.
- **stale `cortex_sync/` sub-directory removed** — untracked directory containing
  only a legacy `main.rs` and compiled artifacts; never committed. Deleted as dead code.

---

## [0.1.0] — 2026-02-18

### Added

- **Phase 1 — Raw Ledger Engine**  
  JSONL schema (`MemoryEntry`), zero-LLM parser (`src/parser.rs`), append-only writer
  (`src/writer.rs`), file watcher with debounce (`src/watcher.rs`), main loop.  
  18 tests covering schema, parser, writer.

- **Phase 2 — In-Memory Vectorization**  
  `src/embedder.rs` with `Embedder` struct wrapping `model2vec-rs` `StaticModel`.  
  Embeds `intent` text at write time using `"passage: "` prefix convention.  
  `MemoryEntry.vector: Option<Vec<f32>>` — 512-dim float32, skipped during serialisation
  when absent so Phase 1 and Phase 2 entries coexist in the same JSONL file.  
  3 new embedder tests (21/21 total).

- **Phase 3 — Local HTTP Dashboard**  
  Embedded axum 0.8 server at `http://127.0.0.1:14333`.  
  Endpoints: `GET /`, `GET /api/memory`, `GET /api/status`, `POST /api/pause`.  
  Single-page HTML/JS/CSS compiled into the binary (zero runtime file dependencies).

- **Cortex-Scout agent instructions hardening** (`.github/copilot-instructions.md`)  
  QA fixes applied:  
  - Borderline-score guard (similarity 0.55–0.65 requires verbatim keyword check before
    treating a cached entry as a cache hit).  
  - Session-specific query bypass (queries with session IDs, hashes, `"latest"`, version
    numbers → skip cache entirely).  
  - Rule 4b: GitHub repo root auto-retry via `raw.githubusercontent.com` README before
    escalating to HITL.
