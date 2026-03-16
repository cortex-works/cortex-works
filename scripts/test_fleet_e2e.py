#!/usr/bin/env python3
"""
test_fleet_e2e.py — End-to-End validation for the Cortex-Works Fleet architecture.

What this script tests:
  1. cortex-mcp starts as a stdio MCP server AND spins up the Fleet Commander
     WebSocket server on port 47476.
  2. A local cortex-remote agent connects to the Fleet Commander via
     --connect ws://127.0.0.1:47476/node/register.
  3. cortex_fleet_list_nodes confirms the node appears in the registry.
  4. cortex_fleet_batch_execute dispatches two operations in parallel:
       a. cortex_remote_discover_projects — discovers git repos on the host.
       b. execute_command echo "Hello from Fleet!"
  5. All assertions pass, then every spawned process is cleaned up.

Usage:
  cd /Users/hero/Documents/GitHub/cortex-works
  python3 scripts/test_fleet_e2e.py [--skip-build]
"""

import argparse
import json
import os
import secrets
import subprocess
import sys
import tempfile
import time
import threading
from pathlib import Path

# ── Paths ─────────────────────────────────────────────────────────────────────

REPO_ROOT    = Path(__file__).resolve().parent.parent
MCP_BIN      = REPO_ROOT / "target" / "release" / "cortex-mcp"
REMOTE_BIN   = REPO_ROOT / "target" / "release" / "cortex-remote"
FLEET_WS_URL = "ws://127.0.0.1:47476/node/register"

# ── Colours ───────────────────────────────────────────────────────────────────

GREEN  = "\033[32m"
RED    = "\033[31m"
YELLOW = "\033[33m"
CYAN   = "\033[36m"
RESET  = "\033[0m"

def ok(msg):   print(f"{GREEN}  ✓ {msg}{RESET}")
def fail(msg): print(f"{RED}  ✗ {msg}{RESET}"); sys.exit(1)
def info(msg): print(f"{CYAN}  · {msg}{RESET}")
def warn(msg): print(f"{YELLOW}  ! {msg}{RESET}")


# ── Build step ────────────────────────────────────────────────────────────────

def build_all():
    info("Building cortex-mcp and cortex-remote (release)…")
    result = subprocess.run(
        ["cargo", "build", "--release", "-p", "cortex-mcp", "-p", "cortex-remote"],
        cwd=REPO_ROOT,
        capture_output=False,   # stream output so the user can see progress
    )
    if result.returncode != 0:
        fail("cargo build failed — check compiler output above")
    ok("Build complete")


# ── JSON-RPC helpers ──────────────────────────────────────────────────────────

_rpc_id = 0

def next_id() -> int:
    global _rpc_id
    _rpc_id += 1
    return _rpc_id


def rpc_request(method: str, params: dict | None = None) -> bytes:
    msg = {"jsonrpc": "2.0", "id": next_id(), "method": method}
    if params is not None:
        msg["params"] = params
    return (json.dumps(msg) + "\n").encode()


def read_response(proc: subprocess.Popen, timeout: float = 20.0) -> dict:
    """Read one newline-terminated JSON object from proc.stdout."""
    deadline = time.monotonic() + timeout
    buf = b""
    while time.monotonic() < deadline:
        byte = proc.stdout.read(1)
        if not byte:
            time.sleep(0.01)
            continue
        buf += byte
        if byte == b"\n":
            try:
                msg = json.loads(buf.decode())
                if "id" not in msg and "method" in msg:
                    buf = b""
                    continue
                return msg
            except json.JSONDecodeError:
                buf = b""
    fail(f"Timed out waiting for a JSON-RPC response from cortex-mcp (waited {timeout:.0f}s)")


def extract_text_content(payload) -> str:
    """Unwrap nested JSON-RPC and MCP content arrays down to the first text item."""
    current = payload
    if isinstance(current, str):
        try:
            current = json.loads(current)
        except json.JSONDecodeError:
            return current

    if isinstance(current, dict) and "result" in current:
        current = current["result"]
    if isinstance(current, dict) and "content" in current:
        current = current["content"]
    if isinstance(current, list):
        for item in current:
            if isinstance(item, dict) and item.get("type") == "text":
                return item.get("text", "")
        return str(current)
    return str(current)


def extract_json_content(payload):
    text = extract_text_content(payload)
    return json.loads(text)


# ── Drain stderr in background so the pipe never blocks ──────────────────────

def _drain(pipe, prefix: str):
    try:
        for line in pipe:
            pass  # discard; uncomment to debug: print(f"[{prefix}] {line.rstrip()}")
    except Exception:
        pass


# ── Main test ─────────────────────────────────────────────────────────────────

def run_tests(args):
    # 0. Optionally build ---------------------------------------------------
    if not args.skip_build:
        build_all()
    else:
        warn("--skip-build: using existing release binaries")

    if not MCP_BIN.exists():
        fail(f"cortex-mcp binary not found at {MCP_BIN}. Run without --skip-build.")
    if not REMOTE_BIN.exists():
        fail(f"cortex-remote binary not found at {REMOTE_BIN}. Run without --skip-build.")

    # 1. Generate shared secrets --------------------------------------------
    fleet_token = secrets.token_hex(24)
    remote_token = fleet_token
    info(f"Shared fleet/remote token : {fleet_token[:8]}…")

    shared_env = {
        **os.environ,
        "CORTEX_FLEET_AUTH_TOKEN":  fleet_token,
        "CORTEX_REMOTE_AUTH_TOKEN": remote_token,
        "RUST_LOG": "warn",
    }

    procs: list[subprocess.Popen] = []
    index_fixture = tempfile.TemporaryDirectory(prefix="cortex-fleet-index-")
    fixture_root = Path(index_fixture.name)

    (fixture_root / "src").mkdir(parents=True, exist_ok=True)
    (fixture_root / "Cargo.toml").write_text(
        "[package]\nname = \"fleet-index-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        encoding="utf-8",
    )
    (fixture_root / "src" / "lib.rs").write_text(
        "pub fn hello_from_fixture() -> &'static str { \"hello\" }\n",
        encoding="utf-8",
    )

    try:
        # 2. Start cortex-mcp (stdio MCP + Fleet Commander) -----------------
        print()
        info("Starting cortex-mcp…")
        mcp_proc = subprocess.Popen(
            [str(MCP_BIN)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env=shared_env,
            bufsize=0,          # unbuffered — critical for stdio MCP
        )
        procs.append(mcp_proc)
        threading.Thread(target=_drain, args=(mcp_proc.stderr, "mcp-err"), daemon=True).start()

        # Give the Fleet Commander websocket a moment to bind
        time.sleep(1.5)

        # 3. MCP handshake: initialize --------------------------------------
        info("Sending initialize…")
        mcp_proc.stdin.write(rpc_request("initialize", {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {"name": "e2e-test", "version": "1.0"},
        }))
        mcp_proc.stdin.flush()
        init_resp = read_response(mcp_proc, timeout=10)
        if "result" not in init_resp:
            fail(f"initialize failed: {init_resp}")
        ok("initialize OK")

        # Following MCP spec: client MUST send notifications/initialized
        mcp_proc.stdin.write(
            (json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n").encode()
        )
        mcp_proc.stdin.flush()
        time.sleep(0.3)

        # 4. Discover the node's hostname so we can address it --------------
        # We need to know what hostname cortex-remote will advertise.
        # It uses whoami::hostname(), so read the local hostname.
        import socket
        local_hostname = socket.gethostname()
        info(f"Expected node hostname: {local_hostname}")

        # 5. Start cortex-remote --connect ----------------------------------
        info("Starting cortex-remote --connect…")
        remote_proc = subprocess.Popen(
            [str(REMOTE_BIN), "--connect", FLEET_WS_URL],
            env=shared_env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        procs.append(remote_proc)
        threading.Thread(target=_drain, args=(remote_proc.stdout, "remote-out"), daemon=True).start()
        threading.Thread(target=_drain, args=(remote_proc.stderr, "remote-err"), daemon=True).start()

        # Wait for the node to register (WebSocket round-trip + handshake)
        info("Waiting for node to register (4 s)…")
        time.sleep(4)

        # 6. Verify node is registered via cortex_fleet_list_nodes ----------
        info("Calling cortex_fleet_list_nodes…")
        mcp_proc.stdin.write(rpc_request("tools/call", {
            "name": "cortex_fleet_list_nodes",
            "arguments": {},
        }))
        mcp_proc.stdin.flush()

        list_resp = read_response(mcp_proc, timeout=15)
        if "result" not in list_resp:
            fail(f"cortex_fleet_list_nodes returned error: {list_resp}")

        list_text = list_resp["result"]["content"][0]["text"]
        list_data = json.loads(list_text)
        node_count = list_data.get("count", 0)
        nodes      = list_data.get("nodes", [])

        if node_count == 0:
            fail(
                "No nodes registered! The remote agent did not connect to the Fleet Commander.\n"
                f"  Raw response: {list_text[:400]}"
            )

        ok(f"cortex_fleet_list_nodes: {node_count} node(s) registered")
        for n in nodes:
            info(f"  Node: {n.get('hostname', '?')} | os={n.get('os', '?')} | arch={n.get('arch', '?')}")

        # Pick the first registered node as our target
        target_node = nodes[0]["hostname"]
        info(f"Targeting node: {target_node}")

        # 7. batch_execute: discover_projects + build_index + echo ----------
        info("Calling cortex_fleet_batch_execute (discover + index + echo)…")
        mcp_proc.stdin.write(rpc_request("tools/call", {
            "name": "cortex_fleet_batch_execute",
            "arguments": {
                "operations": [
                    {
                        "target_node": target_node,
                        "tool_name":   "cortex_remote_discover_projects",
                        "parameters":  {"max_depth": 2},
                    },
                    {
                        "target_node": target_node,
                        "tool_name":   "cortex_remote_build_index",
                        "parameters":  {"project_path": str(fixture_root)},
                    },
                    {
                        "target_node": target_node,
                        "tool_name":   "cortex_act_shell_exec",
                        "parameters":  {"command": "printf 'Hello from Fleet!\n'"},
                    },
                ]
            },
        }))
        mcp_proc.stdin.flush()

        batch_resp = read_response(mcp_proc, timeout=30)
        if "result" not in batch_resp:
            fail(f"cortex_fleet_batch_execute returned error: {batch_resp}")

        batch_text = batch_resp["result"]["content"][0]["text"]
        try:
            batch_data = json.loads(batch_text)
        except json.JSONDecodeError:
            fail(f"batch_execute response is not valid JSON:\n{batch_text[:600]}")

        results = batch_data.get("results", [])
        if len(results) != 3:
            fail(f"Expected 3 results, got {len(results)}:\n{batch_text[:600]}")

        ok(f"cortex_fleet_batch_execute: received {len(results)} results")

        # ── Assert op[0]: discover_projects ─────────────────────────────────
        op0 = results[0]
        if not op0.get("ok"):
            fail(f"discover_projects failed: {op0.get('error', '?')}")

        raw0 = op0.get("response", "")
        try:
            discover_data = extract_json_content(raw0)
            proj_count = discover_data.get("count", -1)
            ok(f"discover_projects: found {proj_count} project(s) on {target_node}")
        except Exception as exc:
            warn(f"discover_projects: could not parse response payload ({exc}), raw:\n{str(raw0)[:300]}")
            ok("discover_projects succeeded (non-zero response received)")

        # ── Assert op[1]: build_index ───────────────────────────────────────
        op1 = results[1]
        if not op1.get("ok"):
            fail(f"build_index failed: {op1.get('error', '?')}")

        raw1 = op1.get("response", "")
        try:
            index_data = extract_json_content(raw1)
            if int(index_data.get("files_indexed", 0)) < 1:
                fail(f"build_index indexed zero files: {index_data}")
            ok(
                "build_index: "
                f"files_indexed={index_data.get('files_indexed')} "
                f"symbols_indexed={index_data.get('symbols_indexed')}"
            )
        except Exception as exc:
            fail(f"build_index response could not be parsed ({exc}):\n{str(raw1)[:400]}")

        # ── Assert op[2]: shell_exec echo ───────────────────────────────────
        op2 = results[2]
        if not op2.get("ok"):
            fail(f"shell_exec failed: {op2.get('error', '?')}")

        raw1 = op2.get("response", "")
        try:
            echo_output = extract_text_content(raw1)
        except Exception:
            echo_output = str(raw1)

        if "Hello from Fleet" not in echo_output:
            fail(
                f"shell_exec did not contain expected text.\n"
                f"  Got: {echo_output[:200]}"
            )
        ok(f"shell_exec echo: '{echo_output.strip()}'")

        # ── All assertions passed ────────────────────────────────────────────
        print()
        print(f"{GREEN}{'═' * 60}{RESET}")
        print(f"{GREEN}  ALL TESTS PASSED — God-Tier Fleet Architecture Verified!{RESET}")
        print(f"{GREEN}{'═' * 60}{RESET}")
        print()

    finally:
        # 8. Cleanup — always terminate spawned processes -------------------
        info("Cleaning up…")
        for p in reversed(procs):
            try:
                p.terminate()
                p.wait(timeout=3)
            except Exception:
                p.kill()
        index_fixture.cleanup()
        ok("All processes terminated")


# ── Entry point ───────────────────────────────────────────────────────────────

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Cortex-Works Fleet E2E Test")
    parser.add_argument(
        "--skip-build",
        action="store_true",
        default=False,
        help="Skip 'cargo build --release' and use existing binaries.",
    )
    parsed = parser.parse_args()

    print()
    print(f"{CYAN}{'═' * 60}{RESET}")
    print(f"{CYAN}  Cortex-Works Fleet E2E Test Harness{RESET}")
    print(f"{CYAN}{'═' * 60}{RESET}")
    print()

    run_tests(parsed)
