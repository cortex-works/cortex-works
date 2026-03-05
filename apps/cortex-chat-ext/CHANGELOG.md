# Changelog

## 1.0.20 - 2026-03-05
- Added `scripts/release-local.sh` for one-command local release flow.
- New npm scripts:
  - `release:auto`
  - `release:auto:live`
  - `release:auto:build-only`
- Auto patch-version bump via `npm version --no-git-tag-version`.
- Integrated offline regression and optional live regression into release flow.
- Built and installed `cortex-chat-1.0.20.vsix`.

## 1.0.19 - 2026-03-05
- Strengthened compression rules: single-line output, no list formatting, explicit actions only.
- Added output normalization to reduce list noise and extrapolated actions.
- Added regression harness (`scripts/regression.js`) and CI workflow gate.
