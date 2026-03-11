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
cargo check -p cortex-mcp -p cortex-proxy

# Build only what you're working on (~60–90s after first build)
cargo build --profile release-fast -p cortex-mcp
cargo build --profile release-fast -p cortex-proxy

# Install after build
cp target/release-fast/cortex-mcp ~/.cortex/bin/cortex-mcp
cp target/release-fast/cortex-proxy ~/.cortex/bin/cortex-proxy
codesign -s - --force ~/.cortex/bin/cortex-mcp ~/.cortex/bin/cortex-proxy
```

### Desktop app development

```bash
# Tray app bundle
./scripts/build_cortexdaemon_macos.sh

# Studio bundle
./scripts/build_cortexstudio_macos.sh

# Install built bundles to /Applications
./scripts/install_macos_app.sh daemon
./scripts/install_macos_app.sh studio

# Full local desktop setup
./scripts/setup_macos_apps.sh
```

Keep the public script surface on these four commands. The old per-app install wrapper scripts are removed.

### Production release (full optimization, ~8–10 min, use for releases only)

```bash
cargo build --release -p cortex-mcp -p cortex-proxy
```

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

## Robot Language System

The proxy compresses prompts before sending to cloud LLM:

```bash
# Start the proxy (required for compression to work)
# Use CortexDaemon tray → "Start Proxy"  OR:
~/.cortex/bin/cortex-proxy

# Test local inference
curl -s http://127.0.0.1:8080/v1/local/chat/completions \
  -H "Content-Type: application/json" \
  -d '{"messages":[{"role":"user","content":"hello"}],"max_tokens":20}'

# Test compression middleware
curl -s http://127.0.0.1:8080/v1/chat/completions \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer YOUR_KEY" \
  -d '{"model":"gpt-4o-mini","messages":[{"role":"user","content":"test"}],"max_tokens":50}'
```

Check proxy logs: `~/.cortexast/jobs/` (if started via cortex_job_manager).
