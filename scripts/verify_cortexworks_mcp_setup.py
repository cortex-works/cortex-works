#!/usr/bin/env python3

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path


EXPECTED_TOOLS = {
    "cortex_code_explorer",
    "cortex_symbol_analyzer",
    "cortex_chronos",
    "cortex_manage_ast_languages",
    "cortex_act_edit_ast",
    "cortex_act_edit_data_graph",
    "cortex_act_edit_markup",
    "cortex_act_sql_surgery",
    "cortex_act_shell_exec",
    "cortex_act_batch_execute",
    "cortex_semantic_code_search",
    "cortex_search_exact",
    "cortex_fs_manage",
    "cortex_mcp_hot_reload",
}


def default_config_path() -> Path:
    return Path.home() / "Library/Application Support/Code/User/mcp.json"


def send_line(proc: subprocess.Popen, payload: dict) -> None:
    assert proc.stdin is not None
    proc.stdin.write(json.dumps(payload) + "\n")
    proc.stdin.flush()


def read_response(proc: subprocess.Popen, expected_id: int) -> dict:
    assert proc.stdout is not None
    while True:
      line = proc.stdout.readline()
      if line == "":
          raise RuntimeError(f"unexpected EOF waiting for response id {expected_id}")
      line = line.strip()
      if not line:
          continue
      data = json.loads(line)
      if data.get("id") == expected_id:
          return data


def main() -> int:
    parser = argparse.ArgumentParser(description="Validate the VS Code cortex-works MCP server setup.")
    parser.add_argument("--config", default=str(default_config_path()), help="Path to VS Code mcp.json")
    parser.add_argument("--server-name", default="cortex-works", help="Server key inside mcp.json")
    args = parser.parse_args()

    config_path = Path(args.config).expanduser()
    if not config_path.exists():
        print(f"Config not found: {config_path}", file=sys.stderr)
        return 1

    config = json.loads(config_path.read_text())
    servers = config.get("servers", {})
    server = servers.get(args.server_name)
    if server is None:
        print(f"Server '{args.server_name}' not found in {config_path}", file=sys.stderr)
        return 1

    if server.get("type") != "stdio":
        print(f"Server '{args.server_name}' must use stdio transport", file=sys.stderr)
        return 1

    command = server.get("command")
    if not command:
        print(f"Server '{args.server_name}' has no command", file=sys.stderr)
        return 1

    command_path = Path(command).expanduser()
    if not command_path.exists():
        print(f"Configured command does not exist: {command_path}", file=sys.stderr)
        return 1

    if not os.access(command_path, os.X_OK):
        print(f"Configured command is not executable: {command_path}", file=sys.stderr)
        return 1

    proc = subprocess.Popen(
        [str(command_path), *server.get("args", [])],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        cwd=str(command_path.parent),
        env={**os.environ, **server.get("env", {}), "NO_COLOR": "1", "RUST_LOG": "warn"},
    )

    try:
        send_line(
            proc,
            {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2024-11-05",
                    "workspaceFolders": [],
                },
            },
        )
        init = read_response(proc, 1)
        server_name = init.get("result", {}).get("serverInfo", {}).get("name")
        if server_name != "cortex-mcp":
            raise RuntimeError(f"initialize returned unexpected server name: {server_name!r}")

        send_line(
            proc,
            {
                "jsonrpc": "2.0",
                "method": "notifications/initialized",
                "params": {},
            },
        )
        send_line(
            proc,
            {
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/list",
                "params": {},
            },
        )
        tools_response = read_response(proc, 2)
        tools = {
            tool.get("name")
            for tool in tools_response.get("result", {}).get("tools", [])
            if tool.get("name")
        }

        missing = EXPECTED_TOOLS - tools
        extra = tools - EXPECTED_TOOLS
        if missing or extra:
            raise RuntimeError(
                "tools/list mismatch: "
                f"missing={sorted(missing)} extra={sorted(extra)}"
            )

        description = server.get("description", "")
        if any(token in description for token in ["Sync", "Mesh", "Memory", "Router"]):
            print("warning: VS Code MCP description still references removed stack components", file=sys.stderr)

        print(f"Config OK: {config_path}")
        print(f"Server command: {command_path}")
        print(f"Active tools: {len(tools)}")
        return 0
    except Exception as exc:
        stderr_text = ""
        if proc.stderr is not None:
            try:
                stderr_text = proc.stderr.read().strip()
            except Exception:
                stderr_text = ""
        print(f"MCP setup validation failed: {exc}", file=sys.stderr)
        if stderr_text:
            print(stderr_text, file=sys.stderr)
        return 1
    finally:
        if proc.stdin is not None:
            proc.stdin.close()
        proc.terminate()
        try:
            proc.wait(timeout=2)
        except subprocess.TimeoutExpired:
            proc.kill()


if __name__ == "__main__":
    raise SystemExit(main())