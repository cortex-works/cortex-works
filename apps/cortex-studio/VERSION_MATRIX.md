# Cortex Works Version Matrix

This file tracks the current desktop-facing compatibility target for the local Cortex Works stack.

## Current release line

| Component | Version | Notes |
|---|---|---|
| `cortex-mcp` | `0.2.0-alpha` | Unified MCP gateway and tool registry |
| `CortexDaemon` | `0.2.0-alpha` | Tray app for sync and proxy lifecycle |
| `cortex-studio` | `0.2.0-alpha` | Desktop dashboard |
| `cortex-chat-ext` | `0.2.0-alpha` | Prompt compression sidebar |
| `cortex-sync-ext` | `0.2.0-alpha` | IDE bridge extension |

## Compatibility rule

Keep Studio, Daemon, and the MCP gateway on the same release line when you change APIs, memory formats, or installer behavior. The UI and desktop tooling now assume the `0.2.0-alpha` contract.
