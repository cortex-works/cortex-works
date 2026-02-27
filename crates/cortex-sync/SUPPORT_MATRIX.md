# Cortex-Works Support Matrix

Welcome to the Cortex-Works Compatibility Guide! Because our agentic ecosystem relies on interacting with IDEs, AI models, and native Operating Systems, compatibility can vary sharply based on the tool you choose.

## 💻 Operating System Support
| OS | Status | Notes |
|:---|:---:|:---|
| **macOS (Apple Silicon)** | ✅ **Native** | Primary development platform. Full FileSystem and AgentOps support. |
| **macOS (Intel)** | ✅ **Supported** | Fully supported, albeit slightly slower local vector searches. |
| **Windows / WSL2** | ⏳ **Beta** | Core daemons run, but path-bridging (`C:\` vs `/mnt/c/`) requires manual tuning. |
| **Linux (Ubuntu/Debian)** | ⏳ **Beta** | Core daemons run. GUI (AppImage) is being tested. |

---

## 🛠️ IDE & AI Assistant Integration (`cortex-sync`)
Our core daemon (`cortex-sync`) tracks your AI interactions by reading IDE storage. Here is the current support status for various IDEs.

### Codebase Engine (Workspace-bound Chats)

| IDE / Assistant | Engine / Mode | Sync Status | Notes |
|:---|:---|:---:|:---|
| **Cursor** | Agent Mode (Composer) | ✅ **Perfect** | Tracks all multi-file edits and tool calls perfectly. |
| **Cursor** | Normal Chat | ⚠️ **Partial** | Sync sometimes drops context. Fix planned via global `state.vscdb` polling. |
| **VS Code** | GitHub Copilot Edits | ✅ **Perfect** | Native integration via `cortex-sync-extension`. |
| **Trae IDE** | Builder Mode | 🚧 **In Dev** | Obfuscated SQLite. Integration planned via VS Code extension bridge. |
| **Trae IDE** | Chat Mode | 🚧 **In Dev** | Obfuscated SQLite. Integration planned via VS Code extension bridge. |
| **Windsurf** | Cascade | 🚧 **In Dev** | Encrypted `.pb` storage. Integration planned via VS Code extension bridge / Artifact Fusion. |
| **Windsurf** | Normal Chat | 🚧 **In Dev** | Encrypted `.pb` storage. Integration planned via VS Code extension bridge. |

---

## 🌐 Standalone AI Clients (Non-Codebase)
For AI clients that do not operate within a specific IDE workspace (e.g., standalone apps or web browsers), Cortex-Works utilizes a **Topic-Based Engine**.

| Client | Type | Sync Status | Notes |
|:---|:---|:---:|:---|
| **Claude Desktop** | Desktop App | 🚧 **In Dev** | Being integrated via the new generic `/api/sync/topic` endpoint. |
| **ChatGPT** | Web Browser | 🚧 **Planned** | Will require a future Chrome/Firefox Extension to bridge the Web API to local `cortex-sync`. |
| **Gemini** | Web Browser | 🚧 **Planned** | Similar to ChatGPT, pending Browser Extension. |

> **Last Updated:** February 2026
