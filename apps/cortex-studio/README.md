# Cortex Studio

The Omni-AST GUI and Dashboard for CortexSync. Moved from the `cortex-sync` monorepo to its own dedicated repository.

> **⚠️ IMPORTANT REQUIREMENT**
> Cortex Studio is simply the foreground graphical interface. It **requires the `cortex-sync` background daemon to be running** on your local machine to function. Without the daemon, Cortex Studio cannot retrieve agent memories, connect to IDE telemetry, or orchestrate AST data.

> [!WARNING]
> **🚧 Alpha Version (Under Active Development)**
> This project is currently in early alpha stage and is undergoing heavy development. Features, APIs, and CLI commands are subject to breaking changes without notice. 
> 
> **Current Testing Environment (As of 25 Feb 2026):**
> Testing is exclusively performed on a developer machine running **macOS Sequoia 15.7.4** with the latest versions of compatible IDEs (Cursor/VS Code/Windsurf). 
> 
> *If you are cloning this repository to run on Windows, Linux, or older IDE versions, you may encounter instability or broken features. Cross-platform testing will be expanded in future releases.*

![Studio Screenshot](screenshots/Screenshot%202569-02-25%20at%2014.10.24.png)

## Running Locally

1. Ensure you have `cortex-sync` running first.
2. Inside this repository:

```bash
bun install
bun run tauri dev

```

## Runtime Rule Contract (Mar 2026)

`Cortex Studio` Rules Engine now follows strict runtime enforcement:

* **DB-only active rules:** runtime rules are sourced from Cortex DB (`agent_rules`) and are no longer read from fallback local files.
* **Mutation gate:** tools that modify code/files are blocked until at least one rules-read path succeeds (`cortex_memory_retriever`, `cortex_get_rules`, or resource `cortex://rules/active`).
* **Pointer-only compile output:** compile action writes lightweight bootloader/pointer instructions, not full expanded rule payloads.
* **Headless responder path:** standardized output flow is available via `cortex_respond` for strict non-chat execution contexts.

## Currently Available Features

*   **Memory Timeline View:** Visualizes tracked AI Agent interactions, parsed tool calls, and architecture decisions across all active workspaces.
*   **Topic Engine Dashboard:** Browse and manage sync histories from non-codebase clients, such as Claude Desktop and Web Browsers.
*   **Unified Settings Dashboard:** Graphical management for the `cortex-sync` daemon, including port configurations and startup settings.
*   **Global Rules Engine (Requires CortexAST):** Manage the 3-tier rule hierarchy (Super Global, IDE Profiles, Codebase Rules) that is dynamically injected into agents.
*   **Network Map / Omni-AST Dashboard (Requires CortexAST):** View and manage the whitelist of active codebases available for Agents to roam across during cross-project tasks.

## 🚀 Phase 2 Roadmap

Currently, Cortex Studio is moving into **Phase 2**, shifting the focus from simply displaying timeline memories toward managing and orchestrating AST behavior across codebases.

**Upcoming Phase 2 Features:**

* **Full AST Orchestration:** Directly view, edit, and sync parsed AST sub-trees across different projects via the Omni-AST engine.
* **Rules Engine Dashboard:** Create, update, and deploy AST-based global and project-specific rules via graphical interface.
* **Team Cloud (Network Map UI):** Setup network mapping between your locally tracked codebases, view available models, and manage cross-project boundaries easily.
* **Import/Export Tooling:** Advanced backup/restore UI for memory ledgers and project states.
* **Detailed Tool Stats:** Metrics and performance indicators mapping which tools AI agents rely on the most in your workflow.

*(Note: Certain sections in the sidebar are currently mocked and labeled as "Phase 2" while the underlying API bridges are being completed.)*

---

## 🚀 Cortex-Works Ecosystem Roadmap

![Diagram](screenshots/diagram.jpg)

**Vision:** To build the ultimate "AI-Native Software House" platform. We are bringing Agile and Scrum methodologies directly to AI Agents, complete with mid-flight interrupts, cross-codebase roaming, and centralized token-optimized rule management.

### 📍 Phase 1: Foundation & Centralized Control (The Brain)
*Goal: Establish a centralized AI control hub that maximizes token efficiency and simplifies management.*

* **Monorepo Restructuring:** Organize the ecosystem under `cortex-works` (CortexStudio, CortexSync, CortexAST, CortexScout).
* **Centralized Rules Engine:** A UI for managing a 3-tier rule hierarchy (Super Global, IDE Profiles, Codebase Rules).
* **The "Rule Bootloader" Architecture:** Replace massive `.cursorrules` files with a lightweight "Bootloader" injection that forces the AI to fetch rules dynamically via the `cortex_get_rules` MCP tool.
* **Minified JSON Payload:** Compress rules into minified JSON before sending them to the AI to maximize Context Window token efficiency.

### 📍 Phase 2: Omni-Awareness & Execution (The Eyes & Hands)
*Goal: Empower Agents to instantly analyze, refactor, and execute commands across multiple codebases simultaneously via AST-driven tooling.*

* **Hybrid "Map & Roam" Architecture:** `CortexSync` network map and `CortexAST` upgrades to allow Agents to securely hop between whitelisted local projects.
* **CortexAct (The Execution Hand):** Introduction of the localized execution engine for high-efficiency, token-saving operations:
    * *AST-Driven Multi-Repo Refactoring:* Execute precise JSON-based instructions to rename or modify structures across multiple codebases in milliseconds without regenerating entire files.
    * *Atomic Cross-Codebase Commits:* Synchronized Git orchestration (branch creation, staging, commits) across interconnected microservices.
    * *Sandboxed Terminal & Log Summarizer:* Execute standard commands (`npm`, `cargo`) with auto-summarized outputs to prevent context window flooding.
* **Mid-flight Prompt Injection:** Inbox system for humans to send real-time `⚡ Interrupt` commands to redirect Agent tasks mid-execution.

### 📍 Phase 3: The "Data Triad" Architecture (The Memory Upgrade)
*Goal: Upgrade the local database infrastructure to support complex, enterprise-grade relationships and state management.*

* **Local-First Relational DBs:** Migrate from JSONL to SQLite for robust task, epic, and state management.
* **Embedded LanceDB:** Isolate Vector Storage for zero-config, millisecond-latency Semantic Search.
* **One-Click Local Backup:** Seamlessly compress and snapshot local databases for easy backup or machine migration.

### 📍 Phase 4: The Ultimate IDE Control (The Matrix Sandbox)
*Goal: Achieve universal, interference-free control over proprietary AI IDEs on the local machine.*

* **CortexOS Base Image:** A hyper-optimized, headless containerized desktop environment (Docker + Xvfb) to run Agents in total isolation from user interference.
* **The "Sniper" Fast Path (YOLO + Macro):** Ultra-fast local YOLO models to detect IDE chat inputs and execute OS-level macros, maximizing LLM subscription usage.
* **The Silent Validator:** A lightweight IDE extension to monitor workspace events and definitively validate execution success.
* **The VLM Auditor:** Vision-Language Model fallback protocol to auto-resolve unexpected UI blockages (e.g., popups, updates).

### 📍 Phase 5: AgentOps & Scrum for AI
*Goal: Unlock team-based workflows and multi-agent collaboration using Scrum Methodology.*

* **Jira for Agents:** Dedicated UI for Product Backlogs, Sprint Planning, and Kanban boards specifically built for AI tasks.
* **Agent Daily Sync:** Automated stand-up reporting via `CortexSync`.
* **CRDT-based Team Collaboration:** Peer-to-peer database synchronization across team members' machines without data corruption using Automerge/Loro.

### 📍 Phase 6: Universal Automation & ChatOps (The Ultimate Remote)
*Goal: Expand the ecosystem's reach via universal GUI automation, cross-device remote orchestration, and messenger integrations.*

* **Advanced CortexAct (Universal GUI Control):** Upgrade the Execution Hand to support Vision-based app control, allowing Agents to click and navigate any non-API desktop application via screenshots and coordinate targeting.
* **Remote Puppet Execution:** Enable `CortexAct` to act as a secure daemon on remote servers, executing localized GUI/Terminal commands sent from the primary Agent.
* **CortexRelay (The Secure Tunnel):** Establish WebSocket tunnels bridging local daemons with cloud-based endpoints.
* **CortexCommand & Push Notifications:** Integrate with messaging platforms (Slack, Telegram) for ubiquitous ChatOps control, remote task approvals, and HITL alerts from any device.