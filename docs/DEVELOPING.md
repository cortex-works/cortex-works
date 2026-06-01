# Developer Quick-Build Guide

Fast build and iteration notes for `cortex-works` on macOS Apple Silicon. This document focuses on local development workflows, not release packaging.

---

## One-Time Setup (do this once)

### 1. Install sccache (shared compilation cache)

```bash
brew install sccache
```

`~/.cargo/config.toml` is already configured to use it automatically. Verify:

```bash
sccache --show-stats
```

### 2. Verify toolchain

```bash
rustup show          # should show nightly-aarch64-apple-darwin
```

---

## Build Commands

### Daily development — iterate fast

```bash
# Validate code compiles (no binary output, fastest feedback loop ~5–20s)
cargo check -p cortex-mcp -p cortex_daemon

# Build only what you're working on (~60–90s after first build)
cargo build --profile release-fast -p cortex-mcp
cargo build --profile release-fast -p cortex_daemon

# Install after build
cp target/release-fast/cortex-mcp ~/.cortex/bin/cortex-mcp
codesign -s - --force ~/.cortex/bin/cortex-mcp
```

### Desktop app development

```bash
# Tray app bundle
./scripts/build_daemon.sh

# Studio bundle
./scripts/build_studio.sh

# Install built bundles to /Applications
./scripts/install_app.sh daemon
./scripts/install_app.sh studio

# Full local desktop setup
./scripts/setup_macos_apps.sh
```

Keep the public script surface on these four commands. The old per-app install wrapper scripts are removed.

### Web app development (`cortex-chat-app`)

`cortex-chat-app` is browser-first and responsive for mobile and desktop browser usage.

```bash
cd apps/cortex-chat-app
npm install
npm run dev
```

Production web bundle:

```bash
./scripts/build_chat_app.sh
```

Artifacts are emitted to `apps/cortex-chat-app/dist`.

When testing desktop UX, you can toggle launch-at-login from Studio at `Settings -> Sync & Capture -> Launch on system startup` (backed by `tauri-plugin-autostart`).

### Production release (full optimization, ~8–10 min, use for releases only)

```bash
bash scripts/build_release.sh

```

`scripts/build_release.sh` rebuilds the workspace, packages Studio and the VS Code extension, then refreshes `release_artifacts/`. That directory is generated output and should stay out of version control.

### Check for errors across entire workspace

```bash
cargo check --workspace 2>&1 | grep -E "^error"
```

---

## Why Builds Are Slow (and what we did)

| Cause | Fix Applied |
|-------|-------------|
| No compilation cache | `sccache` configured in `~/.cargo/config.toml` (survives `cargo clean`) |
| `opt-level = 0` for dev — adds overhead | `opt-level = 1` in `[profile.dev]` — sweet spot per benchmark |
| External deps recompile constantly | `[profile.dev.package."*"]` opt-level=2 → compiled once, cached by sccache forever |
| Full DWARF debug info in dev | `debug = 1` in `[profile.dev]` (line+file only, not full DWARF) |
| `dsymutil` merge step on macOS link | `split-debuginfo = "unpacked"` in `~/.cargo/config.toml` |
| Serial compilation | `jobs = 14` (all CPU cores) in `~/.cargo/config.toml` |
| `release` uses `codegen-units = 1` | Use `--profile release-fast` for dev, `--release` only for releases |

> **Note on fast linkers (lld/zld):** The commonly cited `zld` linker only supports x86_64 macOS. This machine is Apple Silicon (aarch64). Apple's default `ld` on arm64 is already well-optimized; the `split-debuginfo = "unpacked"` flag achieves similar savings by skipping the slow `dsymutil` step.

**Expected build times after setup:**

| Scenario | Cold (empty cache) | Warm (sccache hit) |
|----------|--------------------|--------------------|
| `cargo check -p cortex-mcp` | ~40–60s | ~5–10s |
| `cargo build --profile release-fast -p cortex-mcp` | ~3–4 min | ~30–60s |
| `cargo build --release` (full) | ~8–10 min | ~2–3 min |

---

## Profile Reference

| Profile | Command flag | Use case |
|---------|-------------|----------|
| `dev` (default) | *(none)* | `cargo check` only — no binary needed |
| `dev-fast` | `--profile dev-fast` | Fastest possible binary — debug only |
| `release-fast` | `--profile release-fast` | Dev binaries, near-release performance |
| `release` | `--release` | Production — CI/releases only |

---

## sccache Stats

```bash
sccache --show-stats   # see cache hit rate and size
sccache --zero-stats   # reset counters
```

The cache lives in `~/.cache/sccache/` by default. No eviction needed; it auto-manages size.

---

## Inference Settings

Prompt normalization and Robot-Language translation now resolve through
`cortex-sync` inference settings instead of an embedded proxy process.

```bash
# Inspect the active provider/model settings
curl -s http://127.0.0.1:47474/api/inference/settings

# Update the provider used by extensions and MCP tools
curl -s http://127.0.0.1:47474/api/inference/settings \
  -H "Content-Type: application/json" \
  -d '{"provider":"ollama","url":"http://127.0.0.1:11434","api_key":"","model":"qwen3.5:4b"}'

# Test minimal-English normalization through cortex-sync
curl -s http://127.0.0.1:47474/api/chat/normalize \
  -H "Content-Type: application/json" \
  -d '{"text":"ช่วยแก้ build error daemon macos","timeout_seconds":30}'
```

The chat extension, MCP prompt-compressor, and responder tools all consume this
shared settings source.

### Chat history sync

When `apps/cortex-chat-ext` is installed, CortexDaemon should already be running
`cortex-sync` in the background. The chat extension uses that local API for both
its pending queue and final memory sync:

```bash
# Save a prompt/history row (normally done by the extension)
curl -s http://127.0.0.1:47474/api/chat/history \
  -H "Content-Type: application/json" \
  -d '{"id":"demo-1","intent":"Overview of chatbot specialties","normalized":"overview chatbot specialties","project_path":"/tmp/demo","timestamp_ms":1710000000000,"active_file":"/tmp/demo/README.md","language_id":"markdown","decision":"","source_ide":"vscode","tags":["vscode_copilot","auto_captured"]}'

# Persist that history row into the main memory DB once the answer is known
curl -s http://127.0.0.1:47474/api/chat/history/demo-1/sync \
  -H "Content-Type: application/json" \
  -d '{"decision":"I specialize in helping you explore, edit, and understand codebases.","source_ide":"vscode","active_file":"/tmp/demo/README.md","language_id":"markdown","tags":["vscode_copilot","auto_captured"],"files_touched":["/tmp/demo/README.md"]}'
```

`apps/cortex-chat-ext/install-local.sh` also removes the legacy
`Hero.cortex-antigravity-bridge` extension from each target IDE so chat history
is not captured twice.

The chat extension also polls the IDE clipboard and auto-syncs the newest
pending history row when the clipboard changes to a likely assistant answer.
Inside the History tab, rows are rendered in separate Pending and Synced
sections so you can verify capture status without opening Studio.
