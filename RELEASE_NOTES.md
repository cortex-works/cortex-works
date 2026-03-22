# Cortex Works 1.0.0-rc.1 Release Notes

## Highlights

- Fleet setup now supports active connection verification with an SSH dry-run probe before saving a machine profile.
- Project Map is now a backend-driven graph visualization with node relationships and an inspector panel.
- Global LLM Settings and Global Rules now persist to real backend APIs instead of local mock storage.
- Timeline filtering now supports advanced keyword aliases and date range boundaries.

## Fleet Auto-Probing

- Added Fleet Commander endpoint `POST /fleet/verify` for dry-run SSH validation.
- Verification checks include:
  - connectivity/authentication reachability
  - workspace path existence
  - workspace path writability
- Added Sync API proxy endpoint `POST /api/fleet/verify` for Studio integration.
- Added `Verify Connection` action in Add Machine modal with clear status feedback.

## Project Graph

- Added Sync API endpoint `GET /api/ast/project-graph`.
- Graph nodes are sourced from the real `known_projects` store.
- Graph edges model shared filesystem root relationships between projects.
- Replaced list-only Project Map UI with graph canvas rendering, filtering, and node inspector.

## Stability and Security

- Fleet verify output redacts sensitive auth material before returning probe details.
- Existing secure persistence behavior (0600 file writes for global settings/rules) remains in place.

## Versioning

- Workspace and app manifests bumped to `1.0.0-rc.1` for release candidate packaging.
