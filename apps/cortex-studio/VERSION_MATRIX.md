# Cortex-Works Version Matrix & Lifecycle Rules

Due to the decoupled "Data Triad" architecture, modules within the Cortex-Works ecosystem operate independently but share strict dependency boundaries. AI Agents and Human Developers must respect these boundaries before issuing updates.

## 📖 Current Phase Compatibility (Phase 2 Roadmap)
Because `cortex-studio` acts as the unifying Graphical User Interface, it dictates the required daemon versions needed to parse its API calls correctly.

| Component (Repo) | Current Version | Role | Relationship |
|---|---|---|---|
| **cortex-studio** | `v1.0.0` | Frontend GUI | **The Anchor** |
| **cortex-sync** | `v0.5.0` | Memory & IDE Daemon | *Required API backend* |
| **cortex-ast** | `v2.0.4` | MCP Server (Omni-AST) | *Required context provider* |

> **Agent Rule:** Before attempting to update any data contract (like adding a new field to `MemoryEntry`), agents **must** ensure both the Writer (`cortex-sync`) and the Reader/GUI (`cortex-studio`, `cortex-ast`) are updated synchronously.

## ⚡ Solo Developer Quick Start (`setup_solo.sh`)
For solo developers who only want to *use* the software without manually compiling the Rust backend daemons:

We provide `setup_solo.sh`. It automatically reads `cortex-versions.json`, downloads the pre-built `cortex-sync` binary matching your `cortex-studio` version from GitHub Releases, boots it in the background, and launches the Tauri GUI in one click.
