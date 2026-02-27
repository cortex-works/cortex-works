# Cortex Sync Extension

The IDE Bridge for VS Code Copilot and Claude Code, bridging your IDE state into CortexSync.

> [!WARNING]
> **🚧 Alpha Version (Under Active Development)**
> This project is currently in early alpha stage and is undergoing heavy development. Features, APIs, and CLI commands are subject to breaking changes without notice. 
> 
> **Current Testing Environment (As of 25 Feb 2026):**
> Testing is exclusively performed on a developer machine running **macOS Sequoia 15.7.4** with the latest versions of compatible IDEs (Cursor/VS Code/Windsurf). 
> 
> *If you are cloning this repository to run on Windows, Linux, or older IDE versions, you may encounter instability or broken features. Cross-platform testing will be expanded in future releases.*
## About This Project
**Cortex Sync Extension** is a dedicated VS Code extension that acts as a live data bridge between your IDE's AI assistant and the CortexSync background daemon. 

### Why is this needed? (Why can't CortexSync do this alone?)
`cortex-sync` operates as an independent background process that scans the filesystem for raw chat logs and local database files left behind by AI agents (like Cursor or Windsurf). 

However, some agents—such as **VS Code Copilot**—manage their contexts and chat histories entirely within the IDE's live memory or in proprietary, inaccessible formats. A background daemon cannot simply "read" these conversations from a file. 

This extension solves that limitation by running directly inside the IDE. It listens for active agent events and streams the context out to `cortex-sync`, ensuring that no memory is lost, regardless of how the IDE stores its internal data.

## Running

Launch it via VS Code's extension debugger.
