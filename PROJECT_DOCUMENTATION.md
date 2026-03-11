# cortex-works — Project Documentation

Comprehensive project document for architecture, components, build/run workflows, and operational references.

---

## 1) Project Overview

`cortex-works` is a monorepo for AI-native engineering tooling centered on a single MCP gateway binary (`cortex-mcp`) plus supporting crates/apps for AST intelligence, code actions, cross-project mesh, data/storage, sync/memory, and desktop UX.

Core mission:
- Deliver a full-cycle agentic toolchain that is more token-efficient than typical IDE-native tool flows.
- Practical target: reduce tool-call/token overhead by ~50–80% depending on task shape (exploration/edit/debug/research).
- Keep agent execution strict, deterministic, and DB-rule-governed.

Highlight features:
- Surgical AST/Data/Markup editing to avoid expensive full-file context churn.
- Batch execution + semantic retrieval to minimize redundant tool round-trips.
- Runtime rule gate: mutation blocked until active rules are read.
- Cross-project mesh operations without switching workspace context.
- Embedded proxy transform path for compression/decompression and traffic policy control.

Primary goals:
- Single integration surface for MCP-compatible IDEs.
- Surgical, AST-safe code operations.
- Persistent agent memory across sessions/projects.
- Cross-project navigation and remote execution.
- Strict DB-driven rules enforcement with runtime modification gate.

---

## 2) High-Level Architecture

```text
┌─────────────────────────────────────────────────────────┐
│                    cortex-mcp  (Gateway)               │
│             Single binary · MCP tools · STDIO          │
└───────┬──────────────────┬─────────────────┬───────────┘
        │                  │                 │
   ┌────▼────┐        ┌────▼────┐      ┌────▼────┐
   │cortex-  │        │cortex-  │      │cortex-  │
   │  ast    │        │  act    │      │  mesh   │
   │ (Eyes)  │        │ (Hands) │      │(Router) │
   └────┬────┘        └────┬────┘      └─────────┘
        │                  │
   ┌────▼──────────────────▼────┐
   │         cortex-db          │
   │   (SQLite · DuckDB · Lance)│
   └────────────────────────────┘
        ▲
   ┌────┴────┐
   │cortex-  │
   │  sync   │
   │(Memory) │
   └─────────┘

Apps:
- apps/cortex-daemon    → CortexDaemon tray app (cortex-sync + cortex-proxy control)
- apps/cortex-studio     → CortexStudio desktop dashboard
```

---

## 3) Workspace Structure

```text
cortex-works/
├── Cargo.toml                          # Workspace root
├── README.md                           # Public quick-start
├── PROJECT_DOCUMENTATION.md            # This document
├── crates/
│   ├── cortex-mcp/                     # Gateway MCP server
│   ├── cortex-ast/                     # AST intelligence
│   ├── cortex-act/                     # Actions/editing/shell
│   ├── cortex-mesh/                    # Cross-project router
│   ├── cortex-db/                      # Shared data layer
│   ├── cortex-sync/                    # Memory daemon
├── apps/
│   ├── cortex-daemon/                  # System tray: cortex-sync + cortex-proxy control
│   ├── cortex-studio/
│   │   └── src-tauri/                  # CortexStudio desktop app
│   └── cortex-sync-ext/                # VS Code extension
```

---

## 4) Core Components

### 4.1 `cortex-mcp`
- Unified MCP tool gateway over STDIO.
- Exposes tool catalog for code exploration, edits, diagnostics, memory, mesh routing, and research workflows.

### 4.2 `cortex-ast`
- AST parsing and symbol-level analysis.
- Semantic code navigation and blast-radius style impact workflows.

### 4.3 `cortex-act`
- Safe code/data operations (symbol edits, config graph edits, markup edits).
- Controlled shell and batch execution pathways.

### 4.4 `cortex-mesh`
- Cross-project map/discovery and remote tool dispatch.
- Enables multi-repo workflows without switching active workspace.

### 4.5 `cortex-db`
- Shared data access layer.
- SQLite/DuckDB/Lance-backed persistence depending on feature domain.

### 4.6 `cortex-sync`
- Global memory daemon and IDE adapter ingestion.
- API/dashboard services and memory persistence.

### 4.7 Desktop apps
- `apps/cortex-daemon`: CortexDaemon tray app (cortex-sync + cortex-proxy daemon controls, launch-on-login, macOS tray).
- `apps/cortex-studio/src-tauri`: CortexStudio dashboard app for operational UX.

---

## 5) Build & Run Matrix

From repository root:

```bash
# Gateway binary
cargo build --release -p cortex-mcp

# Workspace checks/tests
cargo check --workspace
cargo test --workspace
```

Root aliases (configured in `.cargo/config.toml`):

```bash
# CortexSync daemon + CortexSync Tauri app
cargo tauri-sync

# CortexStudio Tauri app
cargo studio
```

Important Cargo CLI note:
- `cargo build tauri-sync` and `cargo build studio` are not valid Cargo syntax.
- Use alias form: `cargo tauri-sync`, `cargo studio`.

---

## 6) Runtime Endpoints & Paths

### 6.1 Notable local endpoints
- `cortex-sync` dashboard/API commonly on `127.0.0.1:47474`.
- `cortex-proxy` dynamic local bind (default search window around `8080` range unless overridden).

### 6.2 Common data/config locations
- Global memory journal: `~/.cortexast/global_memory.jsonl` (default behavior in sync flows).
- LLM config cascade:
  - project: `.cortex_llm_config.json`
  - global: `~/.cortex/llm_config.json`
- Embedded model cache path (proxy embedded engine): `~/.cortex/models/`.

---

## 7) LLM/Proxy + Rules Flow (Current State)

- `cortex-mcp` starts embedded `cortex-proxy` in a dedicated runtime/thread.
- Proxy intercepts `/v1/chat/completions`, compresses plain user text with local engine, forwards to cloud profile, and optionally reverse-decompresses stream output.
- Prompt instruction for `compressor` / `responder` / `cloud_enforce` is now loaded from Cortex DB scopes at runtime (no hardcoded language-specific rule payloads).
- If DB rule scope is missing/unavailable, tool/proxy path returns explicit system error instead of fallback instructions.
- Local transform cache remains enabled for repeated `(system_prompt + text + max_tokens)` combinations.

### 7.1 Runtime Modification Gate (Strict)

- Session state `HAS_READ_RULES` starts `false`.
- Any successful **one** action below unlocks mutation tools (**OR**, not AND):
     1. `cortex_memory_retriever`
     2. `cortex_get_rules`
     3. MCP resource read `cortex://rules/active`
- Mutation tools are hard-blocked pre-dispatch until unlocked (edit/data/markup/sql/fs/shell + legacy mutation shims).

### 7.2 Single Source of Truth

- Active rules source of truth: Cortex DB (`agent_rules`).
- `compile_rules` now writes pointer-only directives into IDE rule files (no embedded long technical rules text).
- Bootstrap payload is DB-backed (`bootstrap_payload` scope), not file-default backed.

---

## 8) Development Conventions

- Workspace-level dependency/version control is centralized in root `Cargo.toml`.
- Prefer root commands/aliases for reproducibility in team workflows.
- Keep commits scoped by subsystem (gateway/ast/act/mesh/db/sync/studio).

---

## 9) Suggested Onboarding Sequence

1. Build gateway: `cargo build --release -p cortex-mcp`.
2. Verify workspace health: `cargo check --workspace`.
3. Build desktop apps from root:
   - `cargo tauri-sync`
   - `cargo studio`
4. Connect MCP binary in IDE config.
5. Validate memory/sync flow from dashboard and API.

---

## 10) Related Docs

- Root quick-start: [README.md](README.md)
- Sync daemon docs: [crates/cortex-sync/README.md](crates/cortex-sync/README.md)
- Architecture proposal (historical/planning): [ARCHITECTURE_V2_PROPOSAL.md](ARCHITECTURE_V2_PROPOSAL.md)
