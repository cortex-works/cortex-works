# cortex-sync

**The Global Agentic Memory Daemon for AI Developers.**

[![CortexStudio](https://img.shields.io/badge/Repo-CortexStudio-orange?style=for-the-badge&logo=github)](https://github.com/cortex-works/cortex-studio)
[![CortexAST](https://img.shields.io/badge/Repo-CortexAST-blue?style=for-the-badge&logo=github)](https://github.com/cortex-works/cortex-ast)

> **TL;DR** — Run cortex-sync in the background. It silently captures every agent task from Cursor, Claude Code, and VS Code Copilot, vectorizes the summaries, and writes them to a local JSONL journal. Pair it with [CortexAST](https://github.com/cortex-works/CortexAST) to give any MCP-compatible AI agent persistent, cross-session memory.

> [!WARNING]
> **🚧 Alpha Version (Under Active Development)**
> This project is currently in early alpha stage and is undergoing heavy development. Features, APIs, and CLI commands are subject to breaking changes without notice. 
> 
> **Current Testing Environment (As of 25 Feb 2026):**
> Testing is exclusively performed on a developer machine running **macOS Sequoia 15.7.4** with the latest versions of compatible IDEs (Cursor/VS Code/Windsurf). 
> 
> *If you are cloning this repository to run on Windows, Linux, or older IDE versions, you may encounter instability or broken features. Cross-platform testing will be expanded in future releases.*

![Architecture](https://img.shields.io/badge/Architecture-Local--First-success) ![Rust](https://img.shields.io/badge/Built_with-Rust-orange) ![Status](https://img.shields.io/badge/Status-Alpha_Prototype-orange) ![License](https://img.shields.io/badge/License-MIT-blue)

**cortex-sync** is a lightweight, headless background daemon that solves **AI Amnesia** — the inability of AI coding assistants to remember context across sessions, projects, or IDEs. It operates in two complementary modes simultaneously:

1. **Agent-driven (active):** The [CortexAST](https://github.com/cortex-works/CortexAST) MCP server calls `POST /api/remember` at the end of every agent task, writing a compressed, intentional summary.
2. **Passive adapters (background):** Three built-in adapters silently watch Cursor, Claude Code, and VS Code Copilot IDE storage — extracting `(intent, decision)` pairs automatically without any agent cooperation.

Either path embeds the intent as a 512-dim vector and appends the record to an append-only JSONL ledger.

---

## The Reader/Writer Symbiosis

| Role | Repo | What it does |
|---|---|---|
| **Writer** | **cortex-sync** (this repo) | Receives, vectorizes, and persists agent memories |
| **Reader** | **[CortexAST](https://github.com/cortex-works/CortexAST)** | Searches the journal and injects relevant past context into agents |
| **Hands**  | **[cortex-act](https://github.com/cortex-works/cortex-act)** | Performs surgical edits and executes shell commands |
| **Bridge** | **[cortex-sync-extension](https://github.com/cortex-works/cortex-sync-extension)** | VS Code Extension for IDE state bridging |
| **Dashboard** | **[cortex-studio](https://github.com/cortex-works/cortex-studio)** | GUI for timeline and centralized rules |

Together they eliminate the need for massive static `.cursorrules` files by providing **dynamic, just-in-time context.**

---

## Architecture

```text
+------------------------------------------------------------------+
|                    cortex-sync  (port 47474)                      |
|                                                                  |
|  Passive adapters (background threads)                           |
|  +- CursorWatcher        -- 2 s poll + 7 s debounce             |
|  +- ClaudeWatcher        -- notify (kqueue / inotify)            |
|  +- VSCodeCopilotWatcher -- notify (kqueue / inotify)            |
|                         |                                        |
|  Agent-driven (HTTP)    |                                        |
|  +- POST /api/remember -+                                        |
|                         v                                        |
|  JournalWriter  -->  global_memory.jsonl  (append-only)          |
|  Embedder       -->  512-dim float32 vectors per entry           |
|  Axum dashboard -->  http://127.0.0.1:47474                      |
+------------------------------------------------------------------+
                         |
                         v
            CortexAST (MCP Server)
             +- cortex_memory_retriever  (hybrid cosine + keyword)
             +- cortex_remember          (writes back to /api/remember)
```

### Rule Runtime Contract (Mar 2026)

* **DB-only active rules:** runtime rule payloads are resolved from Cortex DB (`agent_rules`) instead of local fallback files.
* **Bootstrap payload from DB:** bootloader/bootstrap text is loaded from DB scope (`bootstrap_payload`) and managed as data, not hardcoded constants.
* **Pointer-only compile strategy:** generated rule files keep compact fetch pointers/bootloader instructions rather than embedding large rule bodies.
* **Mutation safety gate:** write/mutation tool paths are blocked until a valid rules-read action succeeds at runtime.

---

## Features

| Feature | Status |
|---|---|
| Agent-driven memory via `POST /api/remember` | 🚧 Alpha / Dev Only |
| Passive Cursor adapter (2 s poll, SQLite WAL) | 🚧 Alpha / Dev Only |
| Passive Claude Code adapter (notify, flat JSONL) | 🚧 Alpha / Dev Only |
| Passive VS Code Copilot adapter (notify, delta JSONL) | 🚧 Alpha / Dev Only |
| 512-dim vector embedding (`model2vec-rs`) | 🚧 Alpha / Dev Only |
| Append-only JSONL journal | 🚧 Alpha / Dev Only |
| Local HTTP dashboard | 🚧 Alpha / Dev Only |
| Graceful `Ctrl-C` shutdown with session summary | 🚧 Alpha / Dev Only |
| AST Rules Engine & Hybrid Bootloader (Desktop) | 🚧 Alpha / Dev Only |
| Multi-Agent Cluster Sync (LAN / Cloud) | 🔜 Planned |

---

## 🚀 Cortex-Works Ecosystem Roadmap

**Vision:** To build the ultimate "AI-Native Software House" platform. We are bringing Agile and Scrum methodologies directly to AI Agents, complete with mid-flight interrupts, cross-codebase roaming, and centralized token-optimized rule management.

### 📍 Phase 1: Foundation & Centralized Control (The Brain)
*Goal: Create an AI command center that is token-efficient and simple to manage.*
* **Monorepo Restructuring:** Organize the ecosystem under `cortex-works` (CortexStudio, CortexSync, CortexAST, CortexRecon).
* **Centralized Rules Engine:** UI for managing rules across 3 levels (Super Global, IDE Profiles, Codebase Rules).
* **The "Rule Bootloader" Architecture:** Stop injecting massive rules into `.cursorrules`; instead use a short "Bootloader" forcing the AI to fetch rules dynamically via MCP (`cortex_get_rules`).
* **Minified JSON Payload:** Compress rules into minified JSON before sending to the AI to maximize Context Window Tokens.

### 📍 Phase 2: Omni-Awareness & Seamless Communication (The Nervous System)
*Goal: Give the Agent broad visibility, cross-project capabilities, and real-time prompt injection.*
* **Mid-flight Prompt Injection (Interrupts):** Inbox and Notification system allowing humans to hit `⚡ Send Interrupt` to change the Agent's plan mid-flight without cancelling the request (via Piggyback Badge & MCP Resource Push).
* **Hybrid "Map & Roam" Architecture:**
  * *Network Map:* `CortexSync` maintains a map of all whitelisted codebases.
  * *Omni-AST:* Upgrade `CortexAST` to support the `target_project` parameter, allowing the Agent to jump across and scan other folders as if they were a single project.

### 📍 Phase 3: The "Data Triad" Architecture (The Memory Upgrade)
*Goal: Upgrade the database to handle complex, enterprise-level relations.*
* **Migration from JSONL to Local-First DBs:** Decouple the Data Layer from the Sync Engine.
* **SQLite Integration:** Store relational data to prepare for the workflow structure system (Epic, Ticket, Agent Assignment).
* **Embedded LanceDB:** Isolate Vector Storage for millisecond semantic search (Zero-config).
* **One-Click Local Backup:** Local database compression system for seamless zero-friction backups and machine migrations.

### 📍 Phase 4: AgentOps & Scrum for AI (The Ultimate Vision)
*Goal: Unlock team collaboration (Human + Multi-Agents) via Scrum Methodology.*
* **Jira for Agents:** UI for creating Product Backlogs, Sprint Planning, and Kanban boards specifically for AI.
* **Agent Daily Sync:** System enabling Agents to stand up and report their status and blockers via `CortexSync`.
* **CRDT-based Team Collaboration:** Leverage CRDTs (Conflict-free Replicated Data Type) like Automerge/Loro to sync databases (Tickets/Status) peer-to-peer between team machines without corrupting data.

---

## Installation

Build from source (not yet on crates.io):

```bash
git clone https://github.com/cortex-works/cortex-sync
cd cortex-sync
cargo build --release
```

The binary is at `target/release/cortex_sync`.

From workspace root (`cortex-works`), you can also use cargo aliases:

```bash
# Build CortexDaemon Tauri tray app (manifest: apps/cortex-daemon)
cargo tauri-daemon   # or: cargo tauri-sync (backward-compat alias)

# Build CortexStudio Tauri desktop app (manifest: apps/cortex-studio/src-tauri)
cargo studio
```

### Build + Install macOS App (CortexDaemon Desktop)

The native macOS tray app has moved to `apps/cortex-daemon` and now manages
both `cortex-sync` (memory) and `cortex-proxy` (local LLM middleware).

1. Install prerequisites:

```bash
xcode-select --install
rustup default stable
cargo install tauri-cli --version "^2"
```

2. Build desktop app bundle:

```bash
# From workspace root — uses alias in .cargo/config.toml
cargo tauri-daemon
```

3. Install app:

```bash
cp -R target/release/bundle/macos/CortexDaemon.app /Applications/
open /Applications/CortexSync.app
```

Optional: once opened, use tray menu **Launch on Login** to auto-start via LaunchAgent.

---

## Usage

```bash
# Start with defaults — journal at ~/.cortexast/global_memory.jsonl
./target/release/cortex_sync

# Override the journal path
CORTEXSYNC_OUTPUT_PATH=/path/to/journal.jsonl ./target/release/cortex_sync
```

Startup output:

```
[cortex_sync] ═══════════════════════════════════════════
[cortex_sync]  cortex-sync -- Cortex Command Center
[cortex_sync]  Schema    : v1.0
[cortex_sync]  Session   : <uuid>
[cortex_sync]  Journal   : /Users/<you>/.cortexast/global_memory.jsonl
[cortex_sync]  Dashboard : http://127.0.0.1:47474
[cortex_sync] ═══════════════════════════════════════════
[cortex_sync] Loading embedding model 'minishlab/potion-retrieval-32M' ...
[cortex_sync] Model loaded -- 512-dim vectors enabled.
[cortex_sync] CursorWatcher started for /Users/<you>/my-project
[cortex_sync] ClaudeWatcher started for /Users/<you>/my-project
[cortex_sync] VSCodeCopilotWatcher started
```

Press `Ctrl-C` to stop gracefully.

---

## Environment Variables

| Variable | Default | Description |
|---|---|---|
| `CORTEXSYNC_OUTPUT_PATH` | `~/.cortexast/global_memory.jsonl` | Append-only journal output path |
| `CORTEXSYNC_MODEL_ID` | `minishlab/potion-retrieval-32M` | Model2Vec model for vector embedding |

---

## Dashboard & API

Open `http://127.0.0.1:47474` in your browser once the daemon is running.

### Endpoints

| Method | Path | Description |
|---|---|---|
| `GET` | `/` | Timeline dashboard SPA |
| `GET` | `/api/memory` | Full journal as JSON array (vectors stripped) |
| `GET` | `/api/status` | `{ paused, entry_count, journal_path }` |
| `POST` | `/api/pause` | Toggle pause flag; returns `{ paused }` |
| `POST` | `/api/remember` | Append a new memory entry |

#### `POST /api/remember` payload

```jsonc
{
  "intent":        "Add JWT auth to Express API",        // required, max 250 chars
  "decision":      "Used passport-jwt with RS256 keys",  // required, max 250 chars
  "project_path":  "/Users/you/my-project",              // optional
  "files_touched": ["src/auth.ts"],                      // optional
  "tags":          ["auth", "feature"],                  // optional
  "tool_calls":    ["create_file", "replace_string"],    // optional
  "source_ide":    "cursor"                              // optional: cursor|vscode|claude_code
}
```

Returns `{"ok": true, "id": "<uuid>"}` on success.

---

## Rules Engine & Hybrid Bootloader (Tauri Desktop App)

The bundled Tauri application (`desktop/`) provides a powerful **Rules Engine UI** to overcome typical AI context window limits.

- **Category Tagging:** Organize rules by domains (e.g. `frontend`, `database`).
- **Hybrid Bootloader:** cortex-sync compiles your rules into an extremely small IDE file (like `.cursorrules`). Instead of placing thousands of lines of context in `.cursorrules`, it writes a **Bootloader Template** — a tiny file housing only global behaviors + a strict directive forcing the AI to call `cortex_get_rules` dynamically based on the file path it edits. 
- **Auto-Push (Bridge):** Edits in the UI can immediately re-compile and sync straight to your project’s `.cursorrules`, `.clinerules`, or `.windsurfrules`.

---

## Journal Schema

```jsonc
{
  "schema_version": "1.0",
  "id": "<uuid>",
  "session_id": "<uuid>",
  "timestamp": "2026-02-23T06:55:00Z",
  "source_ide": "vscode",
  "project_path": "/Users/you/my-project",
  "intent": "Cortex-Sync Co-Dev Core Directives",
  "decision": "Implemented notify-based watcher for VS Code Copilot",
  "tool_calls": [],
  "files_touched": [],
  "tags": ["vscode_copilot", "auto_captured"],
  "vector": [0.0728, 0.2384, "..."]
}
```

---

## Passive Adapter Details

| IDE | Storage location (macOS) | Strategy |
|---|---|---|
| **Cursor** | `~/.cursor/chats/<md5(cwd)>/` SQLite WAL | 2 s poll, `COUNT(*)` diff, 7 s debounce |
| **Claude Code** | `~/.claude/projects/<cwd-hash>/` | `notify` recursive watch, 7 s debounce |
| **VS Code Copilot** | `~/Library/Application Support/Code/User/workspaceStorage/` | `notify` recursive watch, 7 s debounce |

All adapters emit an `AdapterEvent` over a `tokio::sync::mpsc` channel to the main event loop,
which calls the same `JournalWriter` and `Embedder` used by the HTTP endpoint.

---

## Pairing with CortexAST

Install **[CortexAST](https://github.com/cortex-works/CortexAST)** as an MCP server in your IDE.
CortexAST's `cortex_get_rules` automatically injects a `MEMORY_PROTOCOL` mandate into every
response so agents always call `cortex_remember` at task-end without manual prompting.

If cortex-sync is offline, CortexAST returns a graceful warning instead of an error — the
task outcome is never disrupted.

---

## Tech Stack

| Component | Library |
|---|---|
| Language | Rust (Edition 2024) |
| Async runtime | `tokio` |
| File watching | `notify` 8 (kqueue / inotify / ReadDirectoryChanges) |
| Vector embeddings | `model2vec-rs` |
| HTTP server | `axum` 0.8 + `tower-http` 0.6 |
| Data format | Append-only JSONL |

---

## Related

- **[CortexAST](https://github.com/cortex-works/CortexAST)** — AI-native code intelligence MCP server. Provides `cortex_remember`, `cortex_memory_retriever`, `cortex_get_rules`, and a full suite of AST-based code analysis tools.

---

*Built for the next generation of AI-assisted software engineering.*
