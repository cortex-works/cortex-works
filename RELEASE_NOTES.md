# Cortex Works 1.0.0-rc.1 Release Notes

## 🎯 Highlights

- **Zero-Touch Fleet Auto-Discovery**: Nodes broadcast themselves via mDNS for one-click pairing in Studio
- **Production-Grade Runtime Stability**: Panic boundaries on all tool dispatch + hardened async/sync context handling
- **Real-Time Log Streaming**: New SSE endpoint for live log viewing from fleet nodes
- **Keyring Integration**: Master key stored in OS keyring with encrypted-file fallback for key persistence
- Fleet setup now supports active connection verification with SSH dry-run probe before saving a profile
- Project Map is backend-driven graph visualization with node relationships and inspector panel
- Global LLM Settings and Global Rules persist to real backend APIs

## ✨ Fleet Auto-Discovery (Phase 104 — Final Polish)

- **mDNS Broadcasting**: Remote nodes automatically broadcast `_cortex-remote._tcp.local` service
  - Includes metadata: OS, architecture, version, username
  - No manual DNS configuration required
- **One-Click Pairing**: Studio discovers local nodes via `discover_fleet_nodes()` Tauri command
- **Graceful Fallback**: If mDNS unavailable, nodes still reachable via manual pairing

## 🔒 Runtime Hardening (Phase 104 — Stability)

- **Panic Boundaries**: All tool dispatch wrapped in `std::panic::catch_unwind`
  - Panicking tools return error via MCP instead of crashing server
  - Enables safe execution of untrusted tools
- **Tokio Context Fixes**: Removed non-async threading patterns in fleet operations
  - Replaces `std::thread::scope` with Tokio `JoinSet`
  - Eliminates "no reactor running" panics in timeout handlers
- **Test Environment Isolation**: OS keyring disabled in test mode to prevent cross-test interference
- **All 72 cortex_sync Tests Passing**: Test suite now stable after keyring fix

## 📊 Real-Time Log Streaming (Phase 104)

- **New Endpoint**: `GET /fleet/stream-logs?node=<name>&lines=<n>`
- **Server-Sent Events (SSE)**: Real-time log updates for active monitoring
- **Query Parameters**:
  - `node`: Fleet node name (required)
  - `lines`: Number of initial tail lines (default: 50)
- **Frontend Integration**: Ready for Studio dashboard real-time log viewer

## 🔐 Security & Encryption

- **Master Key in OS Keyring**: Automated enrollment into system credential store
  - macOS Keychain, Windows Credential Manager, Linux SecretService
  - Encrypted-file fallback (`~/.cortex/master.key`) for headless servers
- **Per-Environment Key Isolation**: Test environments use temporary master keys
- **Fleet Secrets**: `CORTEX_FLEET_SECRET` env var or ~/.cortex/fleet_secret for Bearer auth

## Fleet Auto-Probing

- Added Fleet Commander endpoint `POST /fleet/verify` for dry-run SSH validation
- Verification checks include:
  - Connectivity and authentication reachability
  - Workspace path existence and writability
- Added Sync API proxy endpoint `POST /api/fleet/verify` for Studio integration
- Added `Verify Connection` action in Add Machine modal

## Project Graph

- Added Sync API endpoint `GET /api/ast/project-graph`
- Graph nodes sourced from real `known_projects` store
- Graph edges model shared filesystem root relationships
- Project Map UI replaced with graph canvas rendering, filtering, and inspector

## Stability and Security

- Fleet verify output redacts sensitive auth material before returning probe details
- Secure persistence (0600 file writes) for all settings and rules
- Zero-knowledge bootstrap: node credentials never exposed to remote processes
- Service installation support: systemd (Linux), LaunchAgent (macOS), NSSM (Windows)

## 📦 Deployment Updates

- **Binary Size Optimization**: mDNS overhead minimal (mdns-sd crate ~100KB)
- **Service Auto-Start**: Install via `cortex_fleet_install_service` tool
- **Reverse Tunnel Support**: Nodes auto-establish connection to Fleet Commander
- **Mirror Mesh Ready**: Bi-directional sync between nodes established

## 🔄 Upgrading to RC.1

If upgrading from earlier versions:

1. **Keyring Migration**: Initial master key creation will enroll in OS keyring automatically
2. **Environment Variables**: Ensure `CORTEX_FLEET_SECRET` is set (or `~/.cortex/fleet_secret` exists)
3. **mDNS Support**: Linux users may need `avahi-daemon` or `systemd-resolved` for mDNS
4. **Test Suite**: Re-run tests with updated keyring isolation (all should pass)

## ✅ Versioning

- Workspace and app manifests at `1.0.0-rc.1` for release candidate packaging
- Support for backward compatibility with RC.0 fleet profiles
- Fleet Vault database schema forward-compatible

---

**Release Date**: 2026-03-24  
**Commit**: See repository history for detailed changes  
**Status**: Production Release Candidate — Ready for testing and feedback

