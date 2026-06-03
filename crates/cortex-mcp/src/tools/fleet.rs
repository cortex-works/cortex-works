//! Fleet Commander tools exposed to the AI agent via MCP.
//!
//! | Tool                          | What it does                                             |
//! |-------------------------------|----------------------------------------------------------|
//! | `cortex_fleet_network_map`    | Real-time topology + mirror link radar for the fleet.  |
//! | `cortex_fleet_list_nodes`     | Lists all currently connected remote nodes.            |
//! | `cortex_fleet_execute`        | Executes a tool on a specific remote node.             |
//! | `cortex_fleet_batch_execute`  | Runs operations across multiple nodes in one round-trip.|
//! | `cortex_fleet_wakeup`         | Zero-knowledge remote bootstrap using Fleet Vault profile. |
//!
//! # Synchronous/async bridge
//!
//! The MCP main loop runs on a non-async thread (no tokio runtime context).
//! `cortex_fleet_execute` bridges into the fleet's async tokio runtime by:
//!
//! 1. Inserting a `std::sync::mpsc::Sender` into `fleet::PENDING_REQUESTS`
//!    (keyed by the JSON-RPC request id).
//! 2. Forwarding the serialised request via `fleet::send_to_node` (uses
//!    `tokio::sync::mpsc::Sender::blocking_send` — safe from non-async context).
//! 3. Blocking on `Receiver::recv_timeout` until the fleet's async
//!    `drive_socket` task completes the channel with the response frame.

use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use serde_json::{Value, json};

use super::registry::{CortexTool, ToolHandler};
use crate::fleet;

// ── Constants ─────────────────────────────────────────────────────────────────

/// How long each fleet operation waits for a node response before giving up.
const EXECUTE_TIMEOUT: Duration = Duration::from_secs(60);

// ── Fleet-leader HTTP fallback ────────────────────────────────────────────────
//
// When this cortex-mcp instance is not the fleet leader (port 47476 is held by
// another process that started first), forward fleet queries and dispatches to
// the leader's REST API so thin-client MCP instances can still see/use nodes.

fn fleet_leader_url() -> String {
    format!("http://localhost:{}", fleet::FLEET_PORT)
}

/// GET /fleet/network-map from the fleet leader. Returns None on any error.
fn query_fleet_leader_network_map() -> Option<Value> {
    let url = format!("{}/fleet/network-map", fleet_leader_url());
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .ok()?;
    let resp = client.get(&url).send().ok()?;
    if resp.status().is_success() {
        resp.json::<Value>().ok()
    } else {
        None
    }
}

/// POST /fleet/execute to the fleet leader. Used when the target node is not
/// in this process's local NODE_REGISTRY (thin-client mode).
fn execute_via_fleet_leader(
    target_node: &str,
    tool_name: &str,
    parameters: &Value,
) -> Result<String, String> {
    let url = format!("{}/fleet/execute", fleet_leader_url());
    let body = json!({
        "target_node": target_node,
        "tool_name":   tool_name,
        "parameters":  parameters,
    });
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(65)) // slightly > EXECUTE_TIMEOUT
        .build()
        .map_err(|e| format!("HTTP client build failed: {e}"))?;
    let resp = client
        .post(&url)
        .json(&body)
        .send()
        .map_err(|e| format!("fleet leader HTTP request failed: {e}"))?;
    let json: Value = resp
        .json()
        .map_err(|e| format!("fleet leader response parse error: {e}"))?;
    if let Some(err) = json.get("error").and_then(|v| v.as_str()) {
        return Err(err.to_string());
    }
    if let Some(result) = json.get("result") {
        return Ok(result.as_str().unwrap_or(&result.to_string()).to_string());
    }
    Err("fleet leader returned unexpected response".to_string())
}

// ── Handler ───────────────────────────────────────────────────────────────────

pub fn fleet_handler(
    name: &str,
    args: &Value,
    _workspace_roots: &[PathBuf],
    _workspace_names: &[String],
) -> Result<String, String> {
    match name {
        "cortex_fleet_list_nodes" => list_nodes(),
        "cortex_fleet_wakeup" => fleet_wakeup(args),
        "cortex_fleet_bootstrap" => fleet_bootstrap(args),
        "cortex_fleet_executor" => fleet_executor(args),
        "cortex_fleet_link_manager" => fleet_link_manager(args),
        "cortex_fleet_execute" => fleet_execute(args),
        "cortex_fleet_batch_execute" => fleet_batch_execute(args),
        "cortex_fleet_broadcast" => fleet_broadcast(args),
        "cortex_fleet_ota_update" => ota_update(args),
        "cortex_fleet_link_mirror" => link_mirror_tool(args),
        "cortex_fleet_unlink_mirror" => unlink_mirror_tool(args),
        "cortex_fleet_wormhole" => fleet_wormhole(args),
        "cortex_fleet_network_map" => fleet_network_map(),
        "cortex_fleet_batch_bootstrap" => fleet_batch_bootstrap(args),
        // Phase 34: Distributed Cron Engine
        "cortex_fleet_install_service" => fleet_install_service(args),
        // Phase 34: Distributed Cron Engine
        "cortex_fleet_schedule_task" => schedule_task(args),
        "cortex_fleet_list_schedules" => list_schedules(),
        // Phase 35: Scheduler Fix & Fleet Orchestrator
        "cortex_fleet_cancel_schedule" => cancel_schedule(args),
        "cortex_fleet_run_pipeline" => run_pipeline(args),
        // Phase 101: Observability
        "cortex_fleet_get_logs" => fleet_get_logs(args),
        _ => Err(format!("unknown fleet tool: {name}")),
    }
}

fn normalize_os_type(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

fn fleet_register_url() -> String {
    if let Ok(url) = std::env::var("CORTEX_FLEET_REGISTER_URL") {
        let trimmed = url.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }

    let ip = std::net::UdpSocket::bind("0.0.0.0:0")
        .ok()
        .and_then(|socket| {
            let _ = socket.connect("8.8.8.8:80");
            socket.local_addr().ok().map(|addr| addr.ip().to_string())
        })
        .unwrap_or_else(|| "127.0.0.1".to_string());

    format!("ws://{}:{}/node/register", ip, fleet::FLEET_PORT)
}

pub(crate) fn wakeup_shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

pub(crate) fn wakeup_powershell_single_quote(value: &str) -> String {
    value.replace('\'', "''")
}

/// Build a remote command that creates the workspace directory (and parents) if it does not exist.
pub(crate) fn build_mkdir_command(os_type: &str, workspace_path: &str) -> String {
    if os_type.eq_ignore_ascii_case("windows") {
        let path = wakeup_powershell_single_quote(workspace_path);
        return format!(
            "powershell -NoProfile -ExecutionPolicy Bypass -Command \"New-Item -ItemType Directory -Force -Path '{path}' | Out-Null\""
        );
    }
    let path = wakeup_shell_single_quote(workspace_path);
    format!("mkdir -p {path}")
}

pub(crate) fn build_workspace_probe_command(os_type: &str, workspace_path: &str) -> String {
    if os_type.eq_ignore_ascii_case("windows") {
        let path = wakeup_powershell_single_quote(workspace_path);
        return format!(
            "powershell -NoProfile -ExecutionPolicy Bypass -Command \"$ErrorActionPreference='Stop'; $workspace='{path}'; if (!(Test-Path -LiteralPath $workspace)) {{ Write-Output 'PATH_NOT_FOUND'; exit 0 }}; $probe = Join-Path $workspace ('.cortex-probe-' + [Guid]::NewGuid().ToString()); try {{ New-Item -ItemType Directory -Path $probe -ErrorAction Stop | Out-Null; Remove-Item -LiteralPath $probe -Recurse -Force -ErrorAction SilentlyContinue; Write-Output 'PATH_OK' }} catch {{ Write-Output 'PATH_NOT_WRITABLE'; exit 0 }};\""
        );
    }

    let path = wakeup_shell_single_quote(workspace_path);
    format!(
        "sh -lc \"if [ ! -d {path} ]; then echo PATH_NOT_FOUND; exit 0; fi; probe={path}/.cortex-probe-$$-$(date +%s); if mkdir \\\"$probe\\\" >/dev/null 2>&1; then rmdir \\\"$probe\\\" >/dev/null 2>&1 || true; echo PATH_OK; else echo PATH_NOT_WRITABLE; fi\""
    )
}

fn is_valid_env_key(key: &str) -> bool {
    let mut chars = key.chars();
    match chars.next() {
        Some(first) if first == '_' || first.is_ascii_alphabetic() => {}
        _ => return false,
    }
    chars.all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
}

fn parse_env_var_pairs(env_vars: Option<&serde_json::Value>) -> Vec<(String, String)> {
    let Some(map) = env_vars.and_then(|value| value.as_object()) else {
        return Vec::new();
    };

    map.iter()
        .filter_map(|(key, value)| {
            if !is_valid_env_key(key) {
                return None;
            }

            let string_value = if let Some(s) = value.as_str() {
                s.to_string()
            } else if value.is_null() {
                String::new()
            } else {
                value.to_string()
            };

            Some((key.clone(), string_value))
        })
        .collect()
}

fn build_remote_start_command(
    os_type: &str,
    remote_binary: &str,
    remote_binary_is_custom_path: bool,
    workspace_path: &str,
    node_name: &str,
    register_url: &str,
    fleet_secret: &str,
    env_vars: &[(String, String)],
) -> String {
    if os_type == "windows" {
        let secret_ps = wakeup_powershell_single_quote(fleet_secret);
        let node_name_ps = wakeup_powershell_single_quote(node_name);
        let exe_ps = wakeup_powershell_single_quote(remote_binary);
        let workspace_ps = wakeup_powershell_single_quote(workspace_path);
        let ws_ps = wakeup_powershell_single_quote(register_url);
        let env_preamble = env_vars
            .iter()
            .map(|(key, value)| format!("$env:{key}='{}'; ", wakeup_powershell_single_quote(value)))
            .collect::<String>();
        let precheck = if remote_binary_is_custom_path {
            "if (!(Test-Path $exe)) { throw 'cortex-remote binary not found at configured remote_binary_path' }; "
        } else {
            "if (-not (Get-Command $exe -ErrorAction SilentlyContinue)) { throw 'cortex-remote binary not found in PATH' }; "
        };
        return format!(
            "powershell -NoProfile -ExecutionPolicy Bypass -Command \"$ErrorActionPreference='Stop'; [System.Environment]::SetEnvironmentVariable('CORTEX_FLEET_SECRET','{secret_ps}','User'); [System.Environment]::SetEnvironmentVariable('CORTEX_NODE_NAME','{node_name_ps}','User'); {env_preamble}$exe='{exe_ps}'; $workspace='{workspace_ps}'; {precheck}if (!(Test-Path -LiteralPath $workspace)) {{ New-Item -ItemType Directory -Path $workspace -Force -ErrorAction Stop | Out-Null }}; Start-Process -FilePath $exe -ArgumentList '--connect {ws_ps}' -WindowStyle Hidden | Out-Null;\""
        );
    }

    let env_prefix = env_vars
        .iter()
        .map(|(key, value)| format!("{key}={} ", wakeup_shell_single_quote(value)))
        .collect::<String>();

    let binary_check = if remote_binary_is_custom_path {
        format!(
            "if [ ! -x {bin} ]; then echo 'BINARY_NOT_FOUND: configured remote_binary_path is missing or not executable' >&2; exit 127; fi;",
            bin = wakeup_shell_single_quote(remote_binary)
        )
    } else {
        format!(
            "if ! command -v {bin} >/dev/null 2>&1; then echo 'BINARY_NOT_FOUND: cortex-remote not found in PATH' >&2; exit 127; fi;",
            bin = wakeup_shell_single_quote(remote_binary)
        )
    };

    format!(
        "mkdir -p ~/.cortex && mkdir -p {workspace} && {binary_check} {}CORTEX_FLEET_SECRET={} CORTEX_NODE_NAME={} nohup {} --connect {} >> ~/.cortex/remote.log 2>&1 < /dev/null &",
        env_prefix,
        wakeup_shell_single_quote(fleet_secret),
        wakeup_shell_single_quote(node_name),
        wakeup_shell_single_quote(remote_binary),
        wakeup_shell_single_quote(register_url),
        workspace = wakeup_shell_single_quote(workspace_path),
    )
}

/// Returns a per-host SSH ControlMaster socket path under `~/.cortex/ssh-mux/`.
/// The socket path is deterministic and safe (no spaces, max ~80 chars).
fn ssh_control_path(username: &str, ip_address: &str) -> String {
    let base = crate::config::paths::ssh_mux_dir();
    // Best-effort: ignore errors — if mkdir fails the socket path is simply
    // unused and SSH falls back to a fresh connection transparently.
    let _ = std::fs::create_dir_all(&base);
    // Replace characters that are illegal in socket paths on some platforms.
    let safe_host = ip_address.replace([':', '.'], "-");
    base.join(format!("ctl-{username}@{safe_host}"))
        .display()
        .to_string()
}

// ── Native service command generators (Phase 99) ──────────────────────────────

/// Returns shell commands that install `remote_binary` as a native background
/// service on the remote node:
/// - Linux  → systemd user unit (persistent across reboots + auto-restart)
/// - macOS  → launchd plist in ~/Library/LaunchAgents (auto-restart, boot-persistent)
/// - Windows → NSSM-based Windows Service with auto-restart semantics
///
/// The service is registered but **not started** here — that is the caller's
/// responsibility to avoid a double-start race with the bootstrap start command.
pub(crate) fn build_service_install_command(
    os_type: &str,
    remote_binary: &str,
    connect_url: &str,
    node_name: &str,
    fleet_secret: &str,
) -> String {
    match os_type.trim().to_ascii_lowercase().as_str() {
        "macos" => {
            build_launchd_install_command(remote_binary, connect_url, node_name, fleet_secret)
        }
        "windows" => build_windows_service_install_command(
            remote_binary,
            connect_url,
            node_name,
            fleet_secret,
        ),
        _ => build_systemd_install_command(remote_binary, connect_url, node_name, fleet_secret),
    }
}

fn build_systemd_install_command(
    remote_binary: &str,
    connect_url: &str,
    node_name: &str,
    fleet_secret: &str,
) -> String {
    let bin = wakeup_shell_single_quote(remote_binary);
    let url = wakeup_shell_single_quote(connect_url);
    let name = wakeup_shell_single_quote(node_name);
    let secret = wakeup_shell_single_quote(fleet_secret);
    // Phase 100: Zero-privilege persistence via user-scope systemd + loginctl.
    // Creates ~/.config/systemd/user/cortex-remote.service (no sudo) and enables
    // loginctl linger so the service runs on boot even when user is logged out.
    format!(
        "sh -lc '\
UNIT_DIR=\"$HOME/.config/systemd/user\"; \
mkdir -p \"$UNIT_DIR\"; \
mkdir -p \"$HOME/.cortex/logs\"; \
cat > \"$UNIT_DIR/cortex-remote.service\" <<EOF\n\
[Unit]\n\
Description=Cortex Remote Agent\n\
After=network-online.target\n\
\n\
[Service]\n\
Type=simple\n\
Environment=CORTEX_FLEET_SECRET={secret}\n\
Environment=CORTEX_NODE_NAME={name}\n\
ExecStart={bin} --connect {url}\n\
Restart=on-failure\n\
RestartSec=10\n\
StandardOutput=journal\n\
StandardError=journal\n\
\n\
[Install]\n\
WantedBy=default.target\n\
EOF\n\
systemctl --user daemon-reload 2>/dev/null && \
systemctl --user enable --now cortex-remote.service 2>/dev/null && \
loginctl enable-linger 2>/dev/null && \
echo service_installed_systemd_user || \
echo service_install_partial_check_journal'",
        bin = bin,
        url = url,
        name = name,
        secret = secret,
    )
}

fn build_launchd_install_command(
    remote_binary: &str,
    connect_url: &str,
    node_name: &str,
    fleet_secret: &str,
) -> String {
    let bin = wakeup_shell_single_quote(remote_binary);
    let url = wakeup_shell_single_quote(connect_url);
    let name = wakeup_shell_single_quote(node_name);
    let secret = wakeup_shell_single_quote(fleet_secret);
    // Phase 100: Zero-privilege persistence via user launchd plist.
    format!(
        "sh -lc '\
PLIST=\"$HOME/Library/LaunchAgents/com.cortex.remote.plist\"; \
mkdir -p \"$HOME/Library/LaunchAgents\" \"$HOME/.cortex/logs\"; \
cat > \"$PLIST\" <<EOF\n\
<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
  <key>Label</key><string>com.cortex.remote</string>\n\
  <key>ProgramArguments</key>\n\
  <array><string>{bin}</string><string>--connect</string><string>{url}</string></array>\n\
  <key>EnvironmentVariables</key>\n\
  <dict>\n\
    <key>CORTEX_FLEET_SECRET</key><string>{secret}</string>\n\
    <key>CORTEX_NODE_NAME</key><string>{name}</string>\n\
  </dict>\n\
  <key>RunAtLoad</key><true/>\n\
  <key>KeepAlive</key><true/>\n\
  <key>StandardOutPath</key><string>$HOME/.cortex/logs/cortex-remote.out</string>\n\
  <key>StandardErrorPath</key><string>$HOME/.cortex/logs/cortex-remote.err</string>\n\
</dict>\n\
</plist>\n\
EOF\n\
launchctl unload \"$PLIST\" 2>/dev/null; \
launchctl load -w \"$PLIST\" 2>/dev/null && \
echo service_installed_launchd || \
echo service_install_partial_check_launchctl'",
        bin = bin,
        url = url,
        name = name,
        secret = secret,
    )
}

fn build_windows_service_install_command(
    remote_binary: &str,
    connect_url: &str,
    node_name: &str,
    fleet_secret: &str,
) -> String {
    // Phase 100: Zero-privilege Windows persistence via user registry key.
    // Writes to HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run
    // No admin rights required; registry key runs agent on user login.
    let bin_ps = wakeup_powershell_single_quote(remote_binary);
    let url_ps = wakeup_powershell_single_quote(connect_url);
    let name_ps = wakeup_powershell_single_quote(node_name);
    let secret_ps = wakeup_powershell_single_quote(fleet_secret);
    format!(
        "powershell -NoProfile -ExecutionPolicy Bypass -Command \"\
$ErrorActionPreference='Continue'; \
$bin='{bin_ps}'; $url='{url_ps}'; $name='{name_ps}'; $secret='{secret_ps}'; \
$regPath='HKCU:\\\\Software\\\\Microsoft\\\\Windows\\\\CurrentVersion\\\\Run'; \
$cmdLine='&&& ' + $bin + ' --connect ' + $url + ' 2>&1 >> $env:USERPROFILE\\\\.cortex\\\\logs\\\\cortex-remote.log'; \
try {{ \
  $regObj = Get-Item $regPath -ErrorAction SilentlyContinue; \
  if ($$null -eq $$regObj) {{ New-Item $regPath -Force | Out-Null; }}; \
  New-ItemProperty -Path $regPath -Name 'CortexRemoteAgent' -Value $cmdLine -Force | Out-Null; \
  Write-Output 'service_installed_user_registry'; \
}} catch {{ \
  Write-Output ('service_install_registry_failed: ' + $$_.Exception.Message); \
}}\"",
        bin_ps = bin_ps,
        url_ps = url_ps,
        name_ps = name_ps,
        secret_ps = secret_ps,
    )
}

pub(crate) fn execute_ssh_wakeup(
    username: &str,
    ip_address: &str,
    auth_method: &str,
    auth_secret: &str,
    remote_command: &str,
) -> Result<(bool, String, String), String> {
    let destination = format!("{}@{}", username, ip_address);
    let mut cmd = if auth_method.eq_ignore_ascii_case("password") {
        let mut c = Command::new("sshpass");
        c.arg("-p").arg(auth_secret);
        c.arg("ssh");
        c
    } else {
        Command::new("ssh")
    };

    if auth_method.eq_ignore_ascii_case("password") {
        if Command::new("sshpass").arg("-V").output().is_err() {
            return Err(
                "auth_method=password requires 'sshpass' on the hub host; install sshpass first"
                    .to_string(),
            );
        }
    } else if auth_method.eq_ignore_ascii_case("ssh_key") {
        cmd.arg("-i").arg(auth_secret);
    }

    // Phase 100: SSH ControlMaster multiplexing (skip on Windows hub hosts).
    // Unix/Linux/macOS hubs benefit from ~27x faster reconnects via socket pooling.
    // Windows OpenSSH doesn't reliably support unix socket ControlMaster.
    #[cfg(not(target_os = "windows"))]
    {
        let control_path = ssh_control_path(username, ip_address);
        cmd.arg("-o")
            .arg("ControlMaster=auto")
            .arg("-o")
            .arg(format!("ControlPath={}", control_path))
            .arg("-o")
            .arg("ControlPersist=120");
    }

    cmd.arg("-o")
        .arg("StrictHostKeyChecking=no")
        .arg("-o")
        .arg("UserKnownHostsFile=/dev/null")
        .arg("-o")
        .arg("ConnectTimeout=15")
        .arg("-o")
        .arg("ServerAliveInterval=10")
        .arg(destination)
        .arg(remote_command);

    let output = cmd
        .output()
        .map_err(|e| format!("failed to launch ssh command: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Ok((output.status.success(), stdout, stderr))
}

pub(crate) fn execute_scp_transfer(
    username: &str,
    ip_address: &str,
    auth_method: &str,
    auth_secret: &str,
    local_path: &str,
    remote_path: &str,
) -> Result<(bool, String, String), String> {
    let destination = format!("{}@{}:{}", username, ip_address, remote_path);
    let mut cmd = if auth_method.eq_ignore_ascii_case("password") {
        let mut c = Command::new("sshpass");
        c.arg("-p").arg(auth_secret);
        c.arg("scp");
        c
    } else {
        Command::new("scp")
    };

    if auth_method.eq_ignore_ascii_case("password") {
        if Command::new("sshpass").arg("-V").output().is_err() {
            return Err(
                "auth_method=password requires 'sshpass' on the hub host; install sshpass first"
                    .to_string(),
            );
        }
    } else if auth_method.eq_ignore_ascii_case("ssh_key") {
        cmd.arg("-i").arg(auth_secret);
    }

    // Phase 100: Reuse multiplexed master socket when available (skip on Windows hubs).
    #[cfg(not(target_os = "windows"))]
    {
        let control_path = ssh_control_path(username, ip_address);
        cmd.arg("-o")
            .arg("ControlMaster=auto")
            .arg("-o")
            .arg(format!("ControlPath={}", control_path))
            .arg("-o")
            .arg("ControlPersist=120");
    }

    cmd.arg("-o")
        .arg("StrictHostKeyChecking=no")
        .arg("-o")
        .arg("UserKnownHostsFile=/dev/null")
        .arg("-o")
        .arg("ConnectTimeout=15")
        .arg("-o")
        .arg("ServerAliveInterval=10")
        .arg(local_path)
        .arg(destination);

    let output = cmd
        .output()
        .map_err(|e| format!("failed to launch scp command: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Ok((output.status.success(), stdout, stderr))
}

fn build_bootstrap_prepare_command(
    os_type: &str,
    workspace_path: &str,
    remote_binary: &str,
) -> String {
    if os_type.eq_ignore_ascii_case("windows") {
        let workspace_ps = wakeup_powershell_single_quote(workspace_path);
        let remote_binary_ps = wakeup_powershell_single_quote(remote_binary);
        return format!(
            "powershell -NoProfile -ExecutionPolicy Bypass -Command \"$ErrorActionPreference='Stop'; $workspace='{workspace_ps}'; $bin='{remote_binary_ps}'; if (!(Test-Path -LiteralPath $workspace)) {{ New-Item -ItemType Directory -Path $workspace -Force -ErrorAction Stop | Out-Null }}; $dir = Split-Path -Path $bin -Parent; if ($dir -and !(Test-Path -LiteralPath $dir)) {{ New-Item -ItemType Directory -Path $dir -Force -ErrorAction Stop | Out-Null }};\""
        );
    }

    format!(
        "mkdir -p {workspace} && mkdir -p $(dirname {remote_binary}) && mkdir -p ~/.cortex",
        workspace = wakeup_shell_single_quote(workspace_path),
        remote_binary = wakeup_shell_single_quote(remote_binary),
    )
}

fn build_bootstrap_start_command(
    os_type: &str,
    remote_binary: &str,
    workspace_path: &str,
    node_name: &str,
    register_url: &str,
    fleet_secret: &str,
    env_vars: &[(String, String)],
) -> String {
    if os_type == "windows" {
        let secret_ps = wakeup_powershell_single_quote(fleet_secret);
        let node_name_ps = wakeup_powershell_single_quote(node_name);
        let exe_ps = wakeup_powershell_single_quote(remote_binary);
        let workspace_ps = wakeup_powershell_single_quote(workspace_path);
        let ws_ps = wakeup_powershell_single_quote(register_url);
        let env_preamble = env_vars
            .iter()
            .map(|(key, value)| format!("$env:{key}='{}'; ", wakeup_powershell_single_quote(value)))
            .collect::<String>();
        return format!(
            "powershell -NoProfile -ExecutionPolicy Bypass -Command \"$ErrorActionPreference='Stop'; [System.Environment]::SetEnvironmentVariable('CORTEX_FLEET_SECRET','{secret_ps}','User'); [System.Environment]::SetEnvironmentVariable('CORTEX_NODE_NAME','{node_name_ps}','User'); {env_preamble}$exe='{exe_ps}'; $workspace='{workspace_ps}'; if (!(Test-Path -LiteralPath $workspace)) {{ New-Item -ItemType Directory -Path $workspace -Force -ErrorAction Stop | Out-Null }}; Start-Process -FilePath $exe -ArgumentList '--connect {ws_ps}' -WindowStyle Hidden | Out-Null;\""
        );
    }

    let env_prefix = env_vars
        .iter()
        .map(|(key, value)| format!("{key}={} ", wakeup_shell_single_quote(value)))
        .collect::<String>();

    format!(
        "mkdir -p ~/.cortex && mkdir -p {workspace} && mkdir -p $(dirname {remote_binary}) && chmod +x {remote_binary} && {}CORTEX_FLEET_SECRET={} CORTEX_NODE_NAME={} nohup {} --connect {} >> ~/.cortex/remote.log 2>&1 < /dev/null &",
        env_prefix,
        wakeup_shell_single_quote(fleet_secret),
        wakeup_shell_single_quote(node_name),
        wakeup_shell_single_quote(remote_binary),
        wakeup_shell_single_quote(register_url),
        workspace = wakeup_shell_single_quote(workspace_path),
        remote_binary = wakeup_shell_single_quote(remote_binary),
    )
}

fn default_remote_install_path(os_type: &str, workspace_path: &str) -> String {
    if os_type.eq_ignore_ascii_case("windows") {
        return format!(
            "{}\\.cortex\\bin\\cortex-remote.exe",
            workspace_path.trim_end_matches('\\')
        );
    }

    format!(
        "{}/.cortex/bin/cortex-remote",
        workspace_path.trim_end_matches('/')
    )
}

fn default_fleet_ssh_key_path() -> PathBuf {
    crate::config::paths::default_fleet_ssh_private_key()
}

fn ensure_local_ssh_keypair(explicit_private_key_path: Option<&str>) -> Result<PathBuf, String> {
    let key_path = explicit_private_key_path
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(default_fleet_ssh_key_path);

    let pub_path = PathBuf::from(format!("{}.pub", key_path.display()));
    if key_path.is_file() && pub_path.is_file() {
        return Ok(key_path);
    }

    if let Some(parent) = key_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed creating key directory '{}': {e}", parent.display()))?;
    }

    let output = Command::new("ssh-keygen")
        .args([
            "-t",
            "ed25519",
            "-N",
            "",
            "-f",
            &key_path.display().to_string(),
            "-q",
        ])
        .output()
        .map_err(|e| format!("failed to launch ssh-keygen: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "ssh-keygen failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    Ok(key_path)
}

fn copy_public_key_to_remote(
    username: &str,
    ip_address: &str,
    auth_method: &str,
    auth_secret: &str,
    private_key_path: &PathBuf,
) -> Result<(), String> {
    let pub_path = PathBuf::from(format!("{}.pub", private_key_path.display()));
    let pub_key = std::fs::read_to_string(&pub_path)
        .map_err(|e| format!("failed reading public key '{}': {e}", pub_path.display()))?;

    // Preferred path: ssh-copy-id for robust idempotent setup.
    if Command::new("ssh-copy-id").arg("-h").output().is_ok() {
        if auth_method.eq_ignore_ascii_case("password") {
            if Command::new("sshpass").arg("-V").output().is_err() {
                return Err("ssh-copy-id with password requires sshpass on the host".to_string());
            }

            let output = Command::new("sshpass")
                .arg("-p")
                .arg(auth_secret)
                .arg("ssh-copy-id")
                .arg("-i")
                .arg(pub_path.display().to_string())
                .arg("-o")
                .arg("StrictHostKeyChecking=no")
                .arg("-o")
                .arg("UserKnownHostsFile=/dev/null")
                .arg(format!("{}@{}", username, ip_address))
                .output()
                .map_err(|e| format!("failed to launch ssh-copy-id: {e}"))?;
            if output.status.success() {
                return Ok(());
            }
        } else {
            let output = Command::new("ssh-copy-id")
                .arg("-i")
                .arg(pub_path.display().to_string())
                .arg("-o")
                .arg("StrictHostKeyChecking=no")
                .arg("-o")
                .arg("UserKnownHostsFile=/dev/null")
                .arg("-o")
                .arg(format!("IdentityFile={}", private_key_path.display()))
                .arg(format!("{}@{}", username, ip_address))
                .output()
                .map_err(|e| format!("failed to launch ssh-copy-id: {e}"))?;
            if output.status.success() {
                return Ok(());
            }
        }
    }

    // Fallback path: manual authorized_keys append over SSH.
    let remote_cmd = format!(
        "mkdir -p ~/.ssh && chmod 700 ~/.ssh && touch ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys && grep -qxF {key} ~/.ssh/authorized_keys || echo {key} >> ~/.ssh/authorized_keys",
        key = wakeup_shell_single_quote(pub_key.trim())
    );

    let (ok, _stdout, stderr) = execute_ssh_wakeup(
        username,
        ip_address,
        auth_method,
        auth_secret,
        &format!("sh -lc {}", wakeup_shell_single_quote(&remote_cmd)),
    )?;

    if ok {
        Ok(())
    } else {
        Err(format!(
            "remote authorized_keys provisioning failed: {stderr}"
        ))
    }
}

fn build_remote_firewall_preflight_command(os_type: &str) -> String {
    if os_type.eq_ignore_ascii_case("windows") {
        return "powershell -NoProfile -ExecutionPolicy Bypass -Command \"$ErrorActionPreference='Continue'; netsh advfirewall firewall add rule name='CortexFleet47476' dir=in action=allow protocol=TCP localport=47476 | Out-Null; Write-Output 'firewall_preflight_done';\"".to_string();
    }

    "sh -lc 'if command -v ufw >/dev/null 2>&1; then sudo -n ufw allow 47476/tcp >/dev/null 2>&1 || ufw allow 47476/tcp >/dev/null 2>&1 || true; fi; if command -v firewall-cmd >/dev/null 2>&1; then sudo -n firewall-cmd --add-port=47476/tcp --permanent >/dev/null 2>&1 || firewall-cmd --add-port=47476/tcp --permanent >/dev/null 2>&1 || true; sudo -n firewall-cmd --reload >/dev/null 2>&1 || firewall-cmd --reload >/dev/null 2>&1 || true; fi; echo firewall_preflight_done'".to_string()
}

fn build_windows_execution_hardening_command(remote_binary: &str) -> String {
    let exe_ps = wakeup_powershell_single_quote(remote_binary);
    format!(
        "powershell -NoProfile -ExecutionPolicy Bypass -Command \"$ErrorActionPreference='Continue'; $bin='{exe_ps}'; if (Test-Path -LiteralPath $bin) {{ Unblock-File -LiteralPath $bin -ErrorAction SilentlyContinue; }}\""
    )
}

/// Build an SSH command that prints the SHA-256 hex digest of `remote_path`,
/// or `MISSING` when the file doesn't exist, or `UNSUPPORTED` when no known
/// checksum utility is available on the remote host.
fn build_remote_binary_sha256_check_command(os_type: &str, remote_path: &str) -> String {
    if os_type.eq_ignore_ascii_case("windows") {
        let path_ps = wakeup_powershell_single_quote(remote_path);
        return format!(
            "powershell -NoProfile -ExecutionPolicy Bypass -Command \"if (Test-Path -LiteralPath '{path_ps}') {{ (Get-FileHash -LiteralPath '{path_ps}' -Algorithm SHA256).Hash.ToLower() }} else {{ Write-Output 'MISSING' }}\""
        );
    }
    let path_sh = wakeup_shell_single_quote(remote_path);
    format!(
        "sh -lc 'if [ ! -f {path} ]; then echo MISSING; elif command -v sha256sum >/dev/null 2>&1; then sha256sum {path} | cut -d\" \" -f1; elif command -v shasum >/dev/null 2>&1; then shasum -a 256 {path} | cut -d\" \" -f1; else echo UNSUPPORTED; fi'",
        path = path_sh,
    )
}

/// Build a command that atomically promotes `tmp_path` to `final_path`.
/// On POSIX this is `chmod +x {tmp} && mv {tmp} {final}` — a single syscall
/// rename(2) that is atomic within the same filesystem.  On Windows we use
/// `Move-Item -Force` which is the closest available equivalent.
fn build_atomic_mv_command(os_type: &str, tmp_path: &str, final_path: &str) -> String {
    if os_type.eq_ignore_ascii_case("windows") {
        let tmp_ps = wakeup_powershell_single_quote(tmp_path);
        let final_ps = wakeup_powershell_single_quote(final_path);
        return format!(
            "powershell -NoProfile -ExecutionPolicy Bypass -Command \"$ErrorActionPreference='Stop'; Move-Item -LiteralPath '{tmp_ps}' -Destination '{final_ps}' -Force\""
        );
    }
    format!(
        "sh -lc 'chmod +x {} && mv {} {}'",
        wakeup_shell_single_quote(tmp_path),
        wakeup_shell_single_quote(tmp_path),
        wakeup_shell_single_quote(final_path),
    )
}

pub(crate) fn redact_sensitive(input: &str, secrets: &[String]) -> String {
    let mut tokens: Vec<String> = Vec::new();
    for secret in secrets {
        if secret.is_empty() {
            continue;
        }

        tokens.push(secret.clone());
        tokens.push(format!("'{}'", secret));
        tokens.push(format!("\"{}\"", secret));
        tokens.push(wakeup_shell_single_quote(secret));
        tokens.push(wakeup_powershell_single_quote(secret));
    }

    tokens.sort_by_key(|s| std::cmp::Reverse(s.len()));
    tokens.dedup();

    let mut redacted = input.to_string();
    for token in tokens {
        if !token.is_empty() {
            redacted = redacted.replace(&token, "[REDACTED]");
        }
    }

    redacted
}

fn fleet_wakeup(args: &Value) -> Result<String, String> {
    let node_name = args["node_name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("'node_name' is required")?
        .trim();

    let profile = cortex_sync::db_util::get_fleet_profile_by_name(node_name)
        .map_err(|e| format!("failed to query Fleet Vault: {e}"))?
        .ok_or_else(|| format!("fleet profile '{}' not found", node_name))?;

    let os_type = normalize_os_type(&profile.os_type);
    let register_url = fleet_register_url();
    let remote_binary = profile
        .remote_binary_path
        .clone()
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| default_remote_install_path(&os_type, &profile.default_workspace_path));
    let remote_binary_is_custom_path = profile
        .remote_binary_path
        .as_ref()
        .map(|p| !p.trim().is_empty())
        .unwrap_or(false);
    let env_var_pairs = parse_env_var_pairs(profile.env_vars.as_ref());

    let fleet_secret = std::env::var("CORTEX_FLEET_SECRET")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            std::fs::read_to_string(crate::config::paths::fleet_secret_path())
                .ok()
                .map(|s| s.trim().to_string())
        })
        .filter(|s| !s.is_empty())
        .ok_or("Fleet secret missing. Set CORTEX_FLEET_SECRET or ~/.cortex/fleet_secret")?;

    let remote_command = build_remote_start_command(
        &os_type,
        &remote_binary,
        remote_binary_is_custom_path,
        &profile.default_workspace_path,
        &profile.node_name,
        &register_url,
        &fleet_secret,
        &env_var_pairs,
    );

    let auth_secret_plain =
        cortex_sync::db_util::decrypt_fleet_auth_secret(&profile.auth_secret)
            .map_err(|e| format!("failed to decrypt Fleet Vault auth_secret: {e}"))?;

    let (ok, stdout, stderr) = execute_ssh_wakeup(
        &profile.username,
        &profile.ip_address,
        &profile.auth_method,
        &auth_secret_plain,
        &remote_command,
    )?;

    let master_key_path = crate::config::paths::master_key_path()
        .display()
        .to_string();
    let mut secrets_to_redact = vec![
        auth_secret_plain.clone(),
        fleet_secret.clone(),
        master_key_path,
    ];
    secrets_to_redact.extend(env_var_pairs.iter().map(|(_, value)| value.clone()));
    let redacted_stdout = redact_sensitive(&stdout, &secrets_to_redact);
    let redacted_stderr = redact_sensitive(&stderr, &secrets_to_redact);

    if !ok {
        return Err(format!(
            "wakeup SSH command failed for node='{}' ({}@{}). stderr='{}' stdout='{}'",
            profile.node_name,
            profile.username,
            profile.ip_address,
            redacted_stderr,
            redacted_stdout
        ));
    }

    serde_json::to_string_pretty(&json!({
        "status": "started",
        "node_name": profile.node_name,
        "ip_address": profile.ip_address,
        "os_type": profile.os_type,
        "remote_binary": remote_binary,
        "remote_binary_source": if remote_binary_is_custom_path { "profile.remote_binary_path" } else { "workspace_default_path" },
        "register_url": register_url,
        "env_var_count": env_var_pairs.len(),
        "auth_method": profile.auth_method,
        "note": "Zero-knowledge wakeup completed. Credential material remained inside Fleet Vault.",
        "stdout": redacted_stdout,
        "stderr": redacted_stderr,
    }))
    .map_err(|e| e.to_string())
}

// ── cortex_fleet_get_logs (Phase 101) ────────────────────────────────────────

/// Tail the last N lines of the cortex-remote log on a Fleet Vault node over SSH.
pub(crate) fn fleet_get_logs_direct(args: &Value) -> Result<String, String> {
    fleet_get_logs(args)
}

fn fleet_get_logs(args: &Value) -> Result<String, String> {
    let node_name = args["node_name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("'node_name' is required")?
        .trim();

    let lines: usize = args["lines"]
        .as_u64()
        .map(|n| (n.min(1000) as usize).max(1))
        .unwrap_or(100);

    let profile = cortex_sync::db_util::get_fleet_profile_by_name(node_name)
        .map_err(|e| format!("failed to query Fleet Vault: {e}"))?
        .ok_or_else(|| format!("fleet profile '{}' not found", node_name))?;

    let os_type = normalize_os_type(&profile.os_type);
    let auth_secret_plain =
        cortex_sync::db_util::decrypt_fleet_auth_secret(&profile.auth_secret)
            .map_err(|e| format!("failed to decrypt Fleet Vault auth_secret: {e}"))?;

    // Build OS-appropriate tail command
    let log_path: String;
    let remote_cmd: String;
    if os_type == "windows" {
        log_path = r"$env:USERPROFILE\.cortex\logs\cortex-remote.log".to_string();
        remote_cmd = format!(
            "powershell -NoProfile -NonInteractive -Command \
            \"Get-Content '{log_path}' -Tail {lines} -ErrorAction SilentlyContinue 2>&1\"",
            log_path = log_path,
            lines = lines
        );
    } else {
        // Linux / macOS
        log_path = "~/.cortex/logs/cortex-remote.log".to_string();
        remote_cmd = format!(
            "tail -n {lines} {log_path} 2>/dev/null || echo '[LOG_NOT_FOUND]'",
            lines = lines,
            log_path = log_path
        );
    }

    let (ok, stdout, stderr) = execute_ssh_wakeup(
        &profile.username,
        &profile.ip_address,
        &profile.auth_method,
        &auth_secret_plain,
        &remote_cmd,
    )?;

    let redacted_stdout = redact_sensitive(&stdout, &[auth_secret_plain.clone()]);
    let redacted_stderr = redact_sensitive(&stderr, &[auth_secret_plain.clone()]);

    let log_lines: Vec<&str> = redacted_stdout.lines().collect();
    let line_count = log_lines.len();

    if !ok && line_count == 0 {
        return Err(format!(
            "SSH log fetch failed for node='{}': {}",
            node_name,
            if redacted_stderr.is_empty() {
                "no output"
            } else {
                &redacted_stderr
            }
        ));
    }

    serde_json::to_string_pretty(&json!({
        "node_name": node_name,
        "log_path": log_path,
        "lines_requested": lines,
        "line_count": line_count,
        "log_content": redacted_stdout,
    }))
    .map_err(|e| e.to_string())
}

pub(crate) fn fleet_bootstrap_direct(
    node_name: &str,
    auth_secret_override: Option<&str>,
) -> Result<String, String> {
    let mut payload = json!({ "node_name": node_name });
    if let Some(secret) = auth_secret_override
        .map(str::trim)
        .filter(|secret| !secret.is_empty())
    {
        payload["auth_secret"] = json!(secret);
    }
    fleet_bootstrap(&payload)
}

fn fleet_bootstrap(args: &Value) -> Result<String, String> {
    let node_name = args["node_name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("'node_name' is required")?
        .trim();

    let profile = cortex_sync::db_util::get_fleet_profile_by_name(node_name)
        .map_err(|e| format!("failed to query Fleet Vault: {e}"))?
        .ok_or_else(|| format!("fleet profile '{}' not found", node_name))?;

    let os_type = normalize_os_type(&profile.os_type);
    let register_url = fleet_register_url();
    let env_var_pairs = parse_env_var_pairs(profile.env_vars.as_ref());

    let cache_warm = cortex_sync::fleet_binary_provider::warm_local_binary_cache();

    // Phase 95 — Smart Skip: if node is already online in the in-process registry,
    // return success immediately without uploading a binary or restarting anything.
    if crate::fleet::NODE_REGISTRY.contains_key(&profile.node_name) {
        return serde_json::to_string_pretty(&serde_json::json!({
            "status": "already_online",
            "node_name": profile.node_name,
            "os_type": profile.os_type,
            "note": "Node is already registered and heartbeating. Bootstrap skipped.",
        }))
        .map_err(|e| e.to_string());
    }

    let fleet_secret = std::env::var("CORTEX_FLEET_SECRET")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            std::fs::read_to_string(crate::config::paths::fleet_secret_path())
                .ok()
                .map(|s| s.trim().to_string())
        })
        .filter(|s| !s.is_empty())
        .ok_or("Fleet secret missing. Set CORTEX_FLEET_SECRET or ~/.cortex/fleet_secret")?;

    let mut binary_provider_error: Option<String> = None;
    let local_asset = match cortex_sync::fleet_binary_provider::resolve_binary_for_os(&os_type) {
        Ok(asset) => Some(asset),
        Err(error) => {
            let message = format!("binary provider: {error}");
            tracing::warn!(
                node = %profile.node_name,
                os = %os_type,
                error = %message,
                "bootstrap: no local OS-compatible artifact found; falling back to existing remote binary"
            );
            binary_provider_error = Some(message);
            None
        }
    };

    let remote_binary = profile
        .remote_binary_path
        .clone()
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| default_remote_install_path(&os_type, &profile.default_workspace_path));

    let auth_secret_plain = if let Some(secret) = args["auth_secret"]
        .as_str()
        .map(str::trim)
        .filter(|secret| !secret.is_empty())
    {
        secret.to_string()
    } else {
        cortex_sync::db_util::decrypt_fleet_auth_secret(&profile.auth_secret).map_err(|_| {
            "Fleet Vault auth_secret is unavailable. Re-enter the machine password/key path and deploy again."
                .to_string()
        })?
    };

    let mut effective_auth_method = profile.auth_method.clone();
    let mut effective_auth_secret = auth_secret_plain.clone();
    let mut key_provisioning_note: Option<String> = None;

    if profile.auth_method.eq_ignore_ascii_case("ssh_key") {
        let configured_path = if auth_secret_plain.trim().is_empty() {
            None
        } else {
            Some(auth_secret_plain.as_str())
        };
        let key_path = ensure_local_ssh_keypair(configured_path)?;

        // If the profile uses ssh_key, try to provision authorized_keys automatically.
        // Use optional bootstrap password if provided, otherwise attempt key-based idempotent copy.
        let bootstrap_password = std::env::var("CORTEX_FLEET_BOOTSTRAP_PASSWORD")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let provision_method = if bootstrap_password.is_some() {
            "password"
        } else {
            "ssh_key"
        };
        let provision_secret = if let Some(password) = bootstrap_password.as_deref() {
            password.to_string()
        } else {
            key_path.display().to_string()
        };

        let _ = copy_public_key_to_remote(
            &profile.username,
            &profile.ip_address,
            provision_method,
            &provision_secret,
            &key_path,
        );

        effective_auth_method = "ssh_key".to_string();
        effective_auth_secret = key_path.display().to_string();
        key_provisioning_note = Some(format!(
            "ssh_key auth active; using key '{}'",
            key_path.display()
        ));
    }

    let mut preflight = json!({
        "firewall_attempted": false,
        "firewall_ok": false,
        "firewall_stdout": "",
        "firewall_stderr": "",
    });

    let firewall_cmd = build_remote_firewall_preflight_command(&os_type);
    let (fw_ok, fw_stdout, fw_stderr) = execute_ssh_wakeup(
        &profile.username,
        &profile.ip_address,
        &effective_auth_method,
        &effective_auth_secret,
        &firewall_cmd,
    )?;
    preflight["firewall_attempted"] = json!(true);
    preflight["firewall_ok"] = json!(fw_ok);
    preflight["firewall_stdout"] = json!(fw_stdout.clone());
    preflight["firewall_stderr"] = json!(fw_stderr.clone());

    let prepare_command =
        build_bootstrap_prepare_command(&os_type, &profile.default_workspace_path, &remote_binary);

    let (prepare_ok, prepare_stdout, prepare_stderr) = execute_ssh_wakeup(
        &profile.username,
        &profile.ip_address,
        &effective_auth_method,
        &effective_auth_secret,
        &prepare_command,
    )?;

    let mut secrets_to_redact = vec![auth_secret_plain.clone(), fleet_secret.clone()];
    secrets_to_redact.extend(env_var_pairs.iter().map(|(_, value)| value.clone()));

    if !prepare_ok {
        return Err(format!(
            "bootstrap remote prepare failed for node='{}': stderr='{}' stdout='{}'",
            profile.node_name,
            redact_sensitive(&prepare_stderr, &secrets_to_redact),
            redact_sensitive(&prepare_stdout, &secrets_to_redact)
        ));
    }

    let remote_transfer_path = if os_type.eq_ignore_ascii_case("windows") {
        remote_binary.replace('\\', "/")
    } else {
        remote_binary.clone()
    };

    let mut scp_skipped_idempotent = false;
    let (copy_ok, copy_stdout, copy_stderr) = if let Some(asset) = local_asset.as_ref() {
        // Phase 98 — Idempotency: skip SCP if the remote binary already has the
        // identical SHA-256, preventing redundant multi-MB transfers on re-deploy.
        let should_skip = cortex_sync::fleet_binary_provider::compute_sha256_hex(
            &std::path::PathBuf::from(&asset.path),
        )
        .ok()
        .and_then(|local_sha| {
            let sha_check_cmd =
                build_remote_binary_sha256_check_command(&os_type, &remote_transfer_path);
            execute_ssh_wakeup(
                &profile.username,
                &profile.ip_address,
                &effective_auth_method,
                &effective_auth_secret,
                &sha_check_cmd,
            )
            .ok()
            .filter(|(ok, _, _)| *ok)
            .map(|(_, out, _)| {
                let remote_sha = out
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                !remote_sha.is_empty()
                    && remote_sha != "missing"
                    && remote_sha != "unsupported"
                    && remote_sha == local_sha.to_ascii_lowercase()
            })
        })
        .unwrap_or(false);

        if should_skip {
            scp_skipped_idempotent = true;
            (true, String::new(), String::new())
        } else {
            // Phase 98 — Atomic update: transfer to a `.tmp` side-car first, then
            // promote atomically via `mv` / `Move-Item`.  A mid-transfer crash or
            // network drop therefore leaves the existing binary intact.
            let tmp_transfer_path = format!("{}.tmp", remote_transfer_path);
            let (scp_ok, scp_out, scp_err) = execute_scp_transfer(
                &profile.username,
                &profile.ip_address,
                &effective_auth_method,
                &effective_auth_secret,
                &asset.path,
                &tmp_transfer_path,
            )?;
            if scp_ok {
                let mv_cmd =
                    build_atomic_mv_command(&os_type, &tmp_transfer_path, &remote_transfer_path);
                execute_ssh_wakeup(
                    &profile.username,
                    &profile.ip_address,
                    &effective_auth_method,
                    &effective_auth_secret,
                    &mv_cmd,
                )?
            } else {
                (false, scp_out, scp_err)
            }
        }
    } else {
        (true, String::new(), String::new())
    };

    if !copy_ok {
        return Err(format!(
            "bootstrap binary transfer failed for node='{}': stderr='{}' stdout='{}'",
            profile.node_name,
            redact_sensitive(&copy_stderr, &secrets_to_redact),
            redact_sensitive(&copy_stdout, &secrets_to_redact)
        ));
    }

    let mut windows_hardening = json!({
        "attempted": false,
        "ok": false,
        "stdout": "",
        "stderr": "",
    });
    if os_type.eq_ignore_ascii_case("windows") {
        let hardening_cmd = build_windows_execution_hardening_command(&remote_binary);
        let (ok, stdout, stderr) = execute_ssh_wakeup(
            &profile.username,
            &profile.ip_address,
            &effective_auth_method,
            &effective_auth_secret,
            &hardening_cmd,
        )?;
        windows_hardening["attempted"] = json!(true);
        windows_hardening["ok"] = json!(ok);
        windows_hardening["stdout"] = json!(stdout);
        windows_hardening["stderr"] = json!(stderr);
    }

    let binary_info = if let Some(asset) = local_asset.as_ref() {
        json!({
            "local_path": asset.path,
            "local_filename": asset.filename,
            "remote_path": remote_binary,
            "source_dir": asset.source_dir,
            "size_bytes": asset.size_bytes,
            "upload_skipped": scp_skipped_idempotent,
            "upload_skip_reason": if scp_skipped_idempotent { Some("remote_sha256_matches_local") } else { None::<&str> },
        })
    } else {
        json!({
            "local_path": null,
            "local_filename": null,
            "remote_path": remote_binary,
            "source_dir": null,
            "size_bytes": null,
            "upload_skipped": true,
            "reason": "no_local_os_compatible_binary_on_hub",
        })
    };

    let mut steps = vec!["prepared_remote_workspace".to_string()];
    if local_asset.is_some() {
        if scp_skipped_idempotent {
            steps.push("skipped_binary_upload_sha256_match".to_string());
        } else {
            steps.push("uploaded_binary_atomic".to_string());
        }
    } else {
        steps.push("skipped_binary_upload_using_existing_remote_binary".to_string());
    }
    steps.push("started_agent".to_string());

    let start_command = build_bootstrap_start_command(
        &os_type,
        &remote_binary,
        &profile.default_workspace_path,
        &profile.node_name,
        &register_url,
        &fleet_secret,
        &env_var_pairs,
    );

    let (start_ok, start_stdout, start_stderr) = execute_ssh_wakeup(
        &profile.username,
        &profile.ip_address,
        &effective_auth_method,
        &effective_auth_secret,
        &start_command,
    )?;

    if !start_ok {
        return Err(format!(
            "bootstrap start failed for node='{}': stderr='{}' stdout='{}'",
            profile.node_name,
            redact_sensitive(&start_stderr, &secrets_to_redact),
            redact_sensitive(&start_stdout, &secrets_to_redact)
        ));
    }

    serde_json::to_string_pretty(&json!({
        "status": "started",
        "node_name": profile.node_name,
        "ip_address": profile.ip_address,
        "os_type": profile.os_type,
        "register_url": register_url,
        "binary": binary_info,
        "binary_provider_error": binary_provider_error,
        "host_binary_cache": cache_warm,
        "preflight_remote": preflight,
        "windows_execution_hardening": windows_hardening,
        "ssh_key_provisioning": key_provisioning_note,
        "steps": steps,
        "stdout": {
            "prepare": redact_sensitive(&prepare_stdout, &secrets_to_redact),
            "copy": redact_sensitive(&copy_stdout, &secrets_to_redact),
            "start": redact_sensitive(&start_stdout, &secrets_to_redact),
        },
        "stderr": {
            "prepare": redact_sensitive(&prepare_stderr, &secrets_to_redact),
            "copy": redact_sensitive(&copy_stderr, &secrets_to_redact),
            "start": redact_sensitive(&start_stderr, &secrets_to_redact),
        }
    }))
    .map_err(|e| e.to_string())
}

/// Idempotent parallel bootstrap for multiple nodes.
///
/// Spawns one OS thread per node so a slow SSH handshake on node A never
/// delays node B.  All threads run concurrently; results are collected once
/// every thread finishes.  Partial failures are surfaced per-node — the caller
/// can inspect `results[*].ok` to determine which nodes need a manual retry.
fn fleet_batch_bootstrap(args: &Value) -> Result<String, String> {
    let node_names: Vec<String> = args["node_names"]
        .as_array()
        .ok_or("'node_names' must be a JSON array")?
        .iter()
        .filter_map(|v| v.as_str().map(|s| s.to_string()))
        .collect();

    if node_names.is_empty() {
        return Err("'node_names' must contain at least one entry".to_string());
    }

    let mut results = crate::GLOBAL_RUNTIME.block_on(async move {
        let mut join_set = tokio::task::JoinSet::new();

        for name in node_names {
            join_set.spawn(async move {
                let node_name = name.clone();
                let node_name_for_panic = node_name.clone();
                let task = tokio::task::spawn_blocking(move || {
                    match fleet_bootstrap_direct(&name, None) {
                        Ok(output) => {
                            let parsed = serde_json::from_str::<Value>(&output)
                                .unwrap_or_else(|_| json!({ "raw": output }));
                            json!({ "node_name": node_name, "ok": true, "result": parsed })
                        }
                        Err(error) => {
                            json!({ "node_name": node_name, "ok": false, "error": error })
                        }
                    }
                })
                .await;

                match task {
                    Ok(value) => value,
                    Err(error) => json!({
                        "node_name": node_name_for_panic,
                        "ok": false,
                        "error": format!("bootstrap task panicked: {error}"),
                    }),
                }
            });
        }

        let mut completed = Vec::new();
        while let Some(joined) = join_set.join_next().await {
            match joined {
                Ok(value) => completed.push(value),
                Err(error) => completed.push(json!({
                    "node_name": "(unknown)",
                    "ok": false,
                    "error": format!("join error: {error}"),
                })),
            }
        }
        completed
    });

    results.sort_by(|a, b| {
        let an = a
            .get("node_name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let bn = b
            .get("node_name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        an.cmp(bn)
    });

    let total = results.len();
    let succeeded = results
        .iter()
        .filter(|r| r["ok"].as_bool().unwrap_or(false))
        .count();

    serde_json::to_string_pretty(&json!({
        "total":     total,
        "succeeded": succeeded,
        "failed":    total - succeeded,
        "results":   results,
    }))
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_sensitive_covers_raw_and_quoted_variants() {
        let secret = "tok3n'abc".to_string();
        let input = format!(
            "raw={s} shell={shell} ps={ps} dq=\"{s}\" sq='{s}'",
            s = secret,
            shell = wakeup_shell_single_quote("tok3n'abc"),
            ps = wakeup_powershell_single_quote("tok3n'abc")
        );

        let out = redact_sensitive(&input, &["tok3n'abc".to_string()]);
        assert!(!out.contains("tok3n'abc"));
        assert!(out.contains("[REDACTED]"));
    }
}

/// Install `cortex-remote` as a native background service on a Fleet Vault node.
///
/// Generates an OS-appropriate service unit/plist/task, writes it to the remote
/// host over SSH, and immediately enables/starts it.  After this call, the agent
/// will restart on failure and start automatically on the next boot.
fn fleet_install_service(args: &Value) -> Result<String, String> {
    let node_name = args["node_name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("'node_name' is required")?
        .trim();

    let profile = cortex_sync::db_util::get_fleet_profile_by_name(node_name)
        .map_err(|e| format!("failed to query Fleet Vault: {e}"))?
        .ok_or_else(|| format!("fleet profile '{}' not found", node_name))?;

    let requested_service_type = args
        .get("service_type")
        .and_then(|v| v.as_str())
        .unwrap_or("auto");

    let os_type = match requested_service_type {
        "auto" => normalize_os_type(&profile.os_type),
        "systemd" => "linux".to_string(),
        "launchd" => "macos".to_string(),
        "windows" => "windows".to_string(),
        other => {
            return Err(format!(
                "unsupported service_type '{}'. Expected one of: auto, systemd, launchd, windows",
                other
            ));
        }
    };
    let register_url = fleet_register_url();

    let remote_binary = profile
        .remote_binary_path
        .clone()
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| default_remote_install_path(&os_type, &profile.default_workspace_path));

    let fleet_secret = std::env::var("CORTEX_FLEET_SECRET")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            std::fs::read_to_string(crate::config::paths::fleet_secret_path())
                .ok()
                .map(|s| s.trim().to_string())
        })
        .filter(|s| !s.is_empty())
        .ok_or("Fleet secret missing. Set CORTEX_FLEET_SECRET or ~/.cortex/fleet_secret")?;

    let auth_secret_plain =
        cortex_sync::db_util::decrypt_fleet_auth_secret(&profile.auth_secret)
            .map_err(|e| format!("failed to decrypt Fleet Vault auth_secret: {e}"))?;

    let service_cmd = build_service_install_command(
        &os_type,
        &remote_binary,
        &register_url,
        &profile.node_name,
        &fleet_secret,
    );

    let (ok, stdout, stderr) = execute_ssh_wakeup(
        &profile.username,
        &profile.ip_address,
        &profile.auth_method,
        &auth_secret_plain,
        &service_cmd,
    )?;

    let secrets_to_redact = vec![auth_secret_plain.clone(), fleet_secret.clone()];
    let redacted_stdout = redact_sensitive(&stdout, &secrets_to_redact);
    let redacted_stderr = redact_sensitive(&stderr, &secrets_to_redact);

    let merged = format!("{}\n{}", stdout, stderr).to_ascii_lowercase();
    let service_type = if merged.contains("systemd_user") {
        "systemd_user"
    } else if merged.contains("launchd") {
        "launchd"
    } else if merged.contains("nssm") {
        "nssm"
    } else if merged.contains("scheduled_task") {
        "scheduled_task"
    } else {
        "unknown"
    };

    serde_json::to_string_pretty(&json!({
        "status": if ok { "service_installed" } else { "service_install_failed" },
        "node_name": profile.node_name,
        "requested_service_type": requested_service_type,
        "os_type": os_type,
        "remote_binary": remote_binary,
        "service_type": service_type,
        "stdout": redacted_stdout,
        "stderr": redacted_stderr,
    }))
    .map_err(|e| e.to_string())
}

fn fleet_link_manager(args: &Value) -> Result<String, String> {
    let action = args["action"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'action' is required and must be one of: link, unlink, wormhole")?;

    match action {
        "link" => link_mirror_tool(args),
        "unlink" => unlink_mirror_tool(args),
        "wormhole" => fleet_wormhole(args),
        _ => Err(format!(
            "Unsupported fleet link action '{action}'. Expected one of: link, unlink, wormhole."
        )),
    }
}

fn fleet_executor(args: &Value) -> Result<String, String> {
    let mode = args["mode"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'mode' is required and must be one of: single, batch, broadcast, pipeline")?;

    match mode {
        "single" => {
            let node_id = args
                .get("node_id")
                .or_else(|| args.get("target_node"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or("'node_id' is required for mode='single'")?;
            let tool_name = args
                .get("tool_name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or("'tool_name' is required for mode='single'")?;
            let tool_args = args
                .get("tool_args")
                .cloned()
                .or_else(|| args.get("parameters").cloned())
                .unwrap_or_else(|| json!({}));

            fleet_execute(&json!({
                "target_node": node_id,
                "tool_name": tool_name,
                "parameters": tool_args,
            }))
        }
        "batch" => {
            let operations = if let Some(tasks) = args.get("tasks").and_then(|v| v.as_array()) {
                let mut out = Vec::with_capacity(tasks.len());
                for (i, task) in tasks.iter().enumerate() {
                    let node_id = task
                        .get("node_id")
                        .or_else(|| task.get("target_node"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            format!("tasks[{i}].node_id is required for mode='batch'")
                        })?;
                    let tool_name = task
                        .get("tool_name")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            format!("tasks[{i}].tool_name is required for mode='batch'")
                        })?;
                    let tool_args = task
                        .get("tool_args")
                        .cloned()
                        .or_else(|| task.get("parameters").cloned())
                        .unwrap_or_else(|| json!({}));
                    out.push(json!({
                        "target_node": node_id,
                        "tool_name": tool_name,
                        "parameters": tool_args,
                    }));
                }
                Value::Array(out)
            } else {
                args.get("operations").cloned().unwrap_or_else(|| json!([]))
            };

            fleet_batch_execute(&json!({ "operations": operations }))
        }
        "broadcast" => {
            let tool_name = args
                .get("tool_name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or("'tool_name' is required for mode='broadcast'")?;
            let tool_args = args
                .get("tool_args")
                .cloned()
                .or_else(|| args.get("base_parameters").cloned())
                .unwrap_or_else(|| json!({}));
            let node_overrides = args
                .get("node_overrides")
                .cloned()
                .unwrap_or_else(|| json!({}));

            fleet_broadcast(&json!({
                "tool_name": tool_name,
                "base_parameters": tool_args,
                "node_overrides": node_overrides,
            }))
        }
        "pipeline" => {
            let tasks = args
                .get("tasks")
                .and_then(|v| v.as_array())
                .ok_or("'tasks' is required for mode='pipeline'")?;
            let mut steps = Vec::with_capacity(tasks.len());

            for (i, task) in tasks.iter().enumerate() {
                let node_id = task
                    .get("node_id")
                    .or_else(|| task.get("target_node"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| format!("tasks[{i}].node_id is required for mode='pipeline'"))?;
                let tool_name = task
                    .get("tool_name")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        format!("tasks[{i}].tool_name is required for mode='pipeline'")
                    })?;
                let tool_args = task
                    .get("tool_args")
                    .cloned()
                    .or_else(|| task.get("args").cloned())
                    .or_else(|| task.get("parameters").cloned())
                    .unwrap_or_else(|| json!({}));
                let step_name = task
                    .get("step_name")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("step_{}", i + 1));

                steps.push(json!({
                    "step_name": step_name,
                    "target_node": node_id,
                    "tool_name": tool_name,
                    "args": tool_args,
                }));
            }

            let pipeline_name = args
                .get("pipeline_name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("fleet_executor_pipeline");

            run_pipeline(&json!({
                "pipeline_name": pipeline_name,
                "steps": steps,
            }))
        }
        _ => Err(format!(
            "Unsupported fleet mode '{mode}'. Expected one of: single, batch, broadcast, pipeline."
        )),
    }
}

// ── cortex_fleet_network_map ─────────────────────────────────────────────────

fn fleet_network_map() -> Result<String, String> {
    let nodes: Vec<Value> = fleet::NODE_REGISTRY
        .iter()
        .map(|entry| {
            let heartbeat_age = std::time::Instant::now().duration_since(entry.last_seen);
            let vram_pressure = entry.telemetry.vram_pressure().map(f64::from);

            json!({
                "hostname": entry.hostname,
                "os": entry.os,
                "arch": entry.arch,
                "heartbeat_ms_ago": fleet::duration_ms_u64(heartbeat_age),
                "watchdog_interval_secs": fleet::WATCHDOG_INTERVAL.as_secs(),
                "watchdog_timeout_secs": fleet::NODE_TIMEOUT.as_secs(),
                "watchdog_window_ratio": fleet::heartbeat_ratio(heartbeat_age),
                "telemetry": {
                    "updated_at_ms": entry.telemetry.updated_at_ms,
                    "cpu_usage_percent": entry.telemetry.cpu_usage_percent,
                    "cpu_temp_celsius": entry.telemetry.cpu_temp_celsius,
                    "thermal_throttling": entry.telemetry.thermal_throttling,
                    "low_priority": entry.telemetry.low_priority,
                    "vram_total_bytes": entry.telemetry.vram_total_bytes,
                    "vram_used_bytes": entry.telemetry.vram_used_bytes,
                    "vram_pressure": vram_pressure,
                    "memory_total_bytes": entry.telemetry.memory_total_bytes,
                    "memory_available_bytes": entry.telemetry.memory_available_bytes,
                    "service_status": entry.telemetry.service_status,
                    "agent_version": entry.telemetry.agent_version,
                }
            })
        })
        .collect();

    // ── HTTP fallback: delegate to fleet leader if we're a thin client ────
    if nodes.is_empty() {
        if let Some(map) = query_fleet_leader_network_map() {
            if map
                .get("nodes")
                .and_then(|n| n.as_array())
                .map_or(false, |a| !a.is_empty())
            {
                return serde_json::to_string_pretty(&map).map_err(|e| e.to_string());
            }
        }
    }

    let active_mirrors: Vec<Value> = fleet::MIRROR_LINKS
        .iter()
        .map(|e| {
            let mut obj = json!({
                "local_workspace": e.key().as_str(),
                "target_node":     e.remote_node.as_str(),
            });
            if let Some(rp) = &e.remote_path {
                obj["target_path"] = Value::String(rp.clone());
            }
            obj
        })
        .collect();

    let fleet_status = if nodes.is_empty() {
        "OFFLINE"
    } else {
        "ONLINE"
    };

    serde_json::to_string_pretty(&json!({
        "fleet_status":        fleet_status,
        "active_nodes_count":  nodes.len(),
        "watchdog_interval_secs": fleet::WATCHDOG_INTERVAL.as_secs(),
        "watchdog_timeout_secs": fleet::NODE_TIMEOUT.as_secs(),
        "nodes":               nodes,
        "active_mirrors":      active_mirrors,
    }))
    .map_err(|e| e.to_string())
}

// ── cortex_fleet_list_nodes ───────────────────────────────────────────────────

fn list_nodes() -> Result<String, String> {
    let nodes: Vec<Value> = fleet::NODE_REGISTRY
        .iter()
        .map(|entry| {
            json!({
                "hostname": entry.hostname,
                "os":       entry.os,
                "arch":     entry.arch,
            })
        })
        .collect();

    if !nodes.is_empty() {
        let count = nodes.len();
        return serde_json::to_string_pretty(&json!({ "count": count, "nodes": nodes }))
            .map_err(|e| e.to_string());
    }

    // ── HTTP fallback: query fleet leader if we're a thin client ──────────
    if let Some(map) = query_fleet_leader_network_map() {
        if let Some(remote_nodes) = map.get("nodes").and_then(|n| n.as_array()) {
            if !remote_nodes.is_empty() {
                let simplified: Vec<Value> = remote_nodes
                    .iter()
                    .map(|n| json!({
                        "hostname": n.get("hostname").and_then(|v| v.as_str()).unwrap_or("unknown"),
                        "os":       n.get("os").and_then(|v| v.as_str()).unwrap_or("unknown"),
                        "arch":     n.get("arch").and_then(|v| v.as_str()).unwrap_or("unknown"),
                    }))
                    .collect();
                let count = simplified.len();
                return serde_json::to_string_pretty(
                    &json!({ "count": count, "nodes": simplified }),
                )
                .map_err(|e| e.to_string());
            }
        }
    }

    serde_json::to_string_pretty(&json!({ "count": 0usize, "nodes": [] }))
        .map_err(|e| e.to_string())
}

// ── cortex_fleet_execute ──────────────────────────────────────────────────────

/// Public bridge for the REST handler in `fleet.rs`.
pub(crate) fn fleet_execute_direct(
    target_node: &str,
    tool_name: &str,
    parameters: &Value,
) -> Result<String, String> {
    let args = json!({
        "target_node": target_node,
        "tool_name":   tool_name,
        "parameters":  parameters,
    });
    fleet_execute(&args)
}

fn fleet_execute(args: &Value) -> Result<String, String> {
    let target = args["target_node"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'target_node' is required")?;
    let tool_name = args["tool_name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'tool_name' is required")?;
    let parameters = args.get("parameters").cloned().unwrap_or_else(|| json!({}));

    let request_id = uuid::Uuid::new_v4().to_string();

    let payload = json!({
        "jsonrpc": "2.0",
        "id":      request_id,
        "method":  "tools/call",
        "params": {
            "name":      tool_name,
            "arguments": parameters,
        }
    });

    let payload_str =
        serde_json::to_string(&payload).map_err(|e| format!("serialisation error: {e}"))?;

    let rx = match fleet::send_to_node(target, &request_id, &payload_str) {
        Ok(rx) => rx,
        Err(_) => {
            // Node not in local registry — forward to the fleet leader via HTTP.
            tracing::debug!(
                target_node = target,
                tool = tool_name,
                "cortex_fleet_execute: node not local, delegating to fleet leader"
            );
            return execute_via_fleet_leader(target, tool_name, &parameters);
        }
    };

    tracing::debug!(
        target_node = target,
        tool        = tool_name,
        request_id  = %request_id,
        "cortex_fleet_execute: awaiting remote response"
    );

    match rx.recv_timeout(EXECUTE_TIMEOUT) {
        Ok(response) => Ok(response),

        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            // Remove the stale pending entry so drive_socket doesn't try to
            // deliver the response after the tool call has already timed out.
            fleet::PENDING_REQUESTS.remove(&request_id);
            Err(format!(
                "timeout: node '{target}' did not respond within {}s",
                EXECUTE_TIMEOUT.as_secs()
            ))
        }

        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            fleet::PENDING_REQUESTS.remove(&request_id);
            Err(format!("node '{target}' disconnected before responding"))
        }
    }
}

// ── Shared concurrent fan-out helper ─────────────────────────────────────────

/// A fully-resolved, ready-to-dispatch operation.
struct DispatchSpec {
    idx: usize,
    target: String,
    tool_name: String,
    request_id: String,
    payload_str: String,
}

/// Dispatch a list of pre-validated specs concurrently (one thread per entry),
/// merge with any pre-validation errors, sort by `idx`, and return the ordered
/// result `Value` array.
///
/// This is the shared core of both `fleet_batch_execute` and `fleet_broadcast`.
fn fan_out(pre_errors: Vec<(usize, Value)>, specs: Vec<DispatchSpec>) -> Vec<Value> {
    let mut results: Vec<(usize, Value)> = pre_errors;
    let completed = crate::GLOBAL_RUNTIME.block_on(async move {
        let mut join_set = tokio::task::JoinSet::new();

        for spec in specs {
            join_set.spawn(async move {
                let idx = spec.idx;
                let target = spec.target;
                let tool_name = spec.tool_name;
                let request_id = spec.request_id;
                let payload_str = spec.payload_str;

                let task = tokio::task::spawn_blocking(move || {
                    match fleet::send_to_node(&target, &request_id, &payload_str) {
                        Err(e) => (idx, json!({
                            "index":       idx,
                            "target_node": target,
                            "tool_name":   tool_name,
                            "ok":          false,
                            "error":       e,
                        })),
                        Ok(rx) => {
                            tracing::debug!(
                                target_node = %target,
                                tool = %tool_name,
                                request_id = %request_id,
                                "fleet fan_out: awaiting op[{idx}]"
                            );
                            match rx.recv_timeout(EXECUTE_TIMEOUT) {
                                Ok(response) => (idx, json!({
                                    "index":       idx,
                                    "target_node": target,
                                    "tool_name":   tool_name,
                                    "ok":          true,
                                    "response":    response,
                                })),
                                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                                    fleet::PENDING_REQUESTS.remove(&request_id);
                                    (idx, json!({
                                        "index":       idx,
                                        "target_node": target,
                                        "tool_name":   tool_name,
                                        "ok":          false,
                                        "error":       format!("timeout after {}s", EXECUTE_TIMEOUT.as_secs()),
                                    }))
                                }
                                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                                    fleet::PENDING_REQUESTS.remove(&request_id);
                                    (idx, json!({
                                        "index":       idx,
                                        "target_node": target,
                                        "tool_name":   tool_name,
                                        "ok":          false,
                                        "error":       "node disconnected before responding",
                                    }))
                                }
                            }
                        }
                    }
                })
                .await;

                match task {
                    Ok(pair) => pair,
                    Err(error) => (
                        idx,
                        json!({
                            "index": idx,
                            "ok": false,
                            "error": format!("operation task panicked: {error}"),
                        }),
                    ),
                }
            });
        }

        let mut out = Vec::new();
        while let Some(joined) = join_set.join_next().await {
            match joined {
                Ok(pair) => out.push(pair),
                Err(error) => out.push((
                    usize::MAX,
                    json!({
                        "index": usize::MAX,
                        "ok": false,
                        "error": format!("join error: {error}"),
                    }),
                )),
            }
        }
        out
    });

    results.extend(completed);

    results.sort_by_key(|(i, _)| *i);
    results.into_iter().map(|(_, v)| v).collect()
}

// ── cortex_fleet_batch_execute ────────────────────────────────────────────────

fn fleet_batch_execute(args: &Value) -> Result<String, String> {
    let operations = args
        .get("operations")
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
        .ok_or("'operations' must be a non-empty array")?
        .clone();

    let total = operations.len();
    let mut pre_errors: Vec<(usize, Value)> = Vec::new();
    let mut specs: Vec<DispatchSpec> = Vec::with_capacity(total);

    for (idx, op) in operations.iter().enumerate() {
        let target = match op["target_node"].as_str().filter(|s| !s.is_empty()) {
            Some(t) => t.to_string(),
            None => {
                pre_errors.push((
                    idx,
                    json!({
                        "index": idx, "ok": false,
                        "error": format!("operations[{idx}]: 'target_node' is required"),
                    }),
                ));
                continue;
            }
        };
        let tool_name = match op["tool_name"].as_str().filter(|s| !s.is_empty()) {
            Some(n) => n.to_string(),
            None => {
                pre_errors.push((
                    idx,
                    json!({
                        "index": idx, "ok": false,
                        "error": format!("operations[{idx}]: 'tool_name' is required"),
                    }),
                ));
                continue;
            }
        };
        let parameters = op.get("parameters").cloned().unwrap_or_else(|| json!({}));
        let request_id = uuid::Uuid::new_v4().to_string();
        let payload = json!({
            "jsonrpc": "2.0",
            "id":      request_id,
            "method":  "tools/call",
            "params":  { "name": tool_name, "arguments": parameters }
        });
        match serde_json::to_string(&payload) {
            Ok(payload_str) => specs.push(DispatchSpec {
                idx,
                target,
                tool_name,
                request_id,
                payload_str,
            }),
            Err(e) => pre_errors.push((
                idx,
                json!({
                    "index": idx, "ok": false,
                    "error": format!("operations[{idx}]: serialisation error: {e}"),
                }),
            )),
        }
    }

    let ordered = fan_out(pre_errors, specs);
    serde_json::to_string_pretty(&json!({ "total": total, "results": ordered }))
        .map_err(|e| e.to_string())
}

// ── cortex_fleet_broadcast ────────────────────────────────────────────────────

fn fleet_broadcast(args: &Value) -> Result<String, String> {
    let tool_name = args["tool_name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'tool_name' is required")?;

    let base_params = args
        .get("base_parameters")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let node_overrides = args
        .get("node_overrides")
        .cloned()
        .unwrap_or_else(|| json!({}));

    // Snapshot node registry — DashMap iteration is safe but we want a stable
    // list to assign deterministic indices regardless of registry changes mid-call.
    let hostnames: Vec<String> = fleet::NODE_REGISTRY
        .iter()
        .map(|e| e.key().clone())
        .collect();

    if hostnames.is_empty() {
        return serde_json::to_string_pretty(&json!({
            "total": 0,
            "results": [],
            "message": "No nodes currently connected. Use cortex_fleet_list_nodes to check fleet status."
        }))
        .map_err(|e| e.to_string());
    }

    let total = hostnames.len();
    let mut pre_errors: Vec<(usize, Value)> = Vec::new();
    let mut specs: Vec<DispatchSpec> = Vec::with_capacity(total);

    for (idx, hostname) in hostnames.into_iter().enumerate() {
        // Merge: start with base_params, layer per-node overrides on top.
        let mut merged = base_params.clone();
        if let Some(ov_obj) = node_overrides.get(&hostname).and_then(|v| v.as_object()) {
            if let Some(base_obj) = merged.as_object_mut() {
                for (k, v) in ov_obj {
                    base_obj.insert(k.clone(), v.clone());
                }
            }
        }

        let request_id = uuid::Uuid::new_v4().to_string();
        let payload = json!({
            "jsonrpc": "2.0",
            "id":      request_id,
            "method":  "tools/call",
            "params":  { "name": tool_name, "arguments": merged }
        });
        match serde_json::to_string(&payload) {
            Ok(payload_str) => specs.push(DispatchSpec {
                idx,
                target: hostname,
                tool_name: tool_name.to_string(),
                request_id,
                payload_str,
            }),
            Err(e) => pre_errors.push((
                idx,
                json!({
                    "index":       idx,
                    "target_node": hostname,
                    "tool_name":   tool_name,
                    "ok":          false,
                    "error":       format!("serialisation error: {e}"),
                }),
            )),
        }
    }

    let ordered = fan_out(pre_errors, specs);
    serde_json::to_string_pretty(&json!({ "total": total, "results": ordered }))
        .map_err(|e| e.to_string())
}

/// Core OTA dispatch — public so the REST endpoint in `fleet.rs` can reuse
/// the same logic without going through the MCP argument-parsing layer.
pub fn ota_dispatch(download_url_template: &str) -> Result<serde_json::Value, String> {
    let nodes: Vec<(String, String, String)> = fleet::NODE_REGISTRY
        .iter()
        .map(|entry| (entry.hostname.clone(), entry.os.clone(), entry.arch.clone()))
        .collect();

    if nodes.is_empty() {
        return Ok(json!({
            "total_nodes": 0,
            "signaled_nodes": 0,
            "results": [],
            "message": "No nodes currently connected. Use cortex_fleet_list_nodes to check fleet status."
        }));
    }

    let mut specs: Vec<DispatchSpec> = Vec::with_capacity(nodes.len());
    let mut meta: Vec<(String, String, String, String)> = Vec::with_capacity(nodes.len());

    for (idx, (hostname, os, arch)) in nodes.into_iter().enumerate() {
        let resolved_url = resolve_download_url(download_url_template, &os, &arch);
        let command = build_ota_command(&os, &resolved_url);
        let request_id = uuid::Uuid::new_v4().to_string();
        let payload = json!({
            "jsonrpc": "2.0",
            "id":      request_id,
            "method":  "tools/call",
            "params": {
                "name": "cortex_remote_spawn_background",
                "arguments": {
                    "command": command,
                }
            }
        });
        let payload_str = serde_json::to_string(&payload)
            .map_err(|e| format!("OTA serialisation error for node '{hostname}': {e}"))?;

        specs.push(DispatchSpec {
            idx,
            target: hostname.clone(),
            tool_name: "cortex_remote_spawn_background".to_string(),
            request_id,
            payload_str,
        });
        meta.push((hostname, os, arch, resolved_url));
    }

    let ordered = fan_out(Vec::new(), specs);
    let mut results = Vec::with_capacity(ordered.len());
    let mut signaled_nodes = 0usize;

    for result in ordered {
        let idx = result["index"].as_u64().unwrap_or(0) as usize;
        let (hostname, os, arch, resolved_url) = meta.get(idx).cloned().ok_or_else(|| {
            format!("OTA internal error: missing metadata for result index {idx}")
        })?;

        let mut entry = json!({
            "target_node": hostname,
            "os": os,
            "arch": arch,
            "download_url": resolved_url,
        });

        let send_ok = result["ok"].as_bool().unwrap_or(false);
        if !send_ok {
            entry["signaled"] = Value::Bool(false);
            entry["error"] = result["error"].clone();
            results.push(entry);
            continue;
        }

        let response = result["response"].as_str().unwrap_or_default();
        if let Some(error) = remote_rpc_error(response) {
            entry["signaled"] = Value::Bool(false);
            entry["error"] = Value::String(error);
        } else {
            signaled_nodes += 1;
            entry["signaled"] = Value::Bool(true);
            entry["response"] = Value::String(response.to_string());
        }
        results.push(entry);
    }

    Ok(json!({
        "total_nodes": nodes_count(&results),
        "signaled_nodes": signaled_nodes,
        "results": results,
    }))
}

fn ota_update(args: &Value) -> Result<String, String> {
    let download_url_template = args["download_url_template"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'download_url_template' is required")?;
    let value = ota_dispatch(download_url_template)?;
    serde_json::to_string_pretty(&value).map_err(|e| e.to_string())
}

fn nodes_count(results: &[Value]) -> usize {
    results.len()
}

fn resolve_download_url(template: &str, os: &str, arch: &str) -> String {
    template.replace("{os}", os).replace("{arch}", arch)
}

fn shell_single_quote(value: &str) -> String {
    value.replace('\'', r#"'\''"#)
}

fn powershell_single_quote(value: &str) -> String {
    value.replace('\'', "''")
}

fn build_ota_command(os: &str, download_url: &str) -> String {
    if os.eq_ignore_ascii_case("windows") {
        build_windows_ota_command(download_url)
    } else {
        build_unix_ota_command(download_url)
    }
}

fn build_unix_ota_command(download_url: &str) -> String {
    let url = shell_single_quote(download_url);
    format!(
        "TMP_DIR=\"$(mktemp -d)\" && ARCHIVE=\"$TMP_DIR/cortex-remote.tar.gz\" && EXTRACT_DIR=\"$TMP_DIR/extract\" && mkdir -p \"$EXTRACT_DIR\" && if command -v curl >/dev/null 2>&1; then curl -fsSL '{url}' -o \"$ARCHIVE\"; elif command -v wget >/dev/null 2>&1; then wget -q -O \"$ARCHIVE\" '{url}'; else echo 'Neither curl nor wget found' >&2; exit 1; fi && tar -xzf \"$ARCHIVE\" -C \"$EXTRACT_DIR\" && BIN=\"$(find \"$EXTRACT_DIR\" -type f -name cortex-remote | head -n 1)\" && [ -n \"$BIN\" ] && DEST=\"$(command -v cortex-remote || printf '%s' /usr/local/bin/cortex-remote)\" && mkdir -p \"$(dirname \"$DEST\")\" && install -m 755 \"$BIN\" \"$DEST\" && (systemctl --user restart cortex-remote.service >/dev/null 2>&1 || systemctl restart cortex-remote.service >/dev/null 2>&1 || launchctl kickstart -k \"gui/$(id -u)/com.cortex.remote\" >/dev/null 2>&1 || launchctl kickstart -k system/com.cortex.remote >/dev/null 2>&1 || true)"
    )
}

fn build_windows_ota_command(download_url: &str) -> String {
    let url = powershell_single_quote(download_url);
    let ps = format!(
        "$url = '{url}'; $tmp = Join-Path $env:TEMP ('cortex-ota-' + [guid]::NewGuid().ToString()); New-Item -ItemType Directory -Path $tmp -Force | Out-Null; $archive = Join-Path $tmp 'cortex-remote.zip'; Invoke-WebRequest -Uri $url -OutFile $archive -UseBasicParsing -TimeoutSec 180; Expand-Archive -Path $archive -DestinationPath $tmp -Force; $bin = Get-ChildItem -Path $tmp -Filter 'cortex-remote.exe' -Recurse | Select-Object -First 1; if (-not $bin) {{ throw 'cortex-remote.exe not found in archive' }}; $existing = (Get-Command cortex-remote.exe -ErrorAction SilentlyContinue).Source; if (-not $existing) {{ $existing = 'C:\\Program Files\\Cortex\\cortex-remote.exe' }}; New-Item -ItemType Directory -Path ([System.IO.Path]::GetDirectoryName($existing)) -Force | Out-Null; Copy-Item -Path $bin.FullName -Destination $existing -Force; if (Get-Service -Name CortexRemote -ErrorAction SilentlyContinue) {{ Restart-Service -Name CortexRemote -Force }}"
    );
    format!(
        "powershell -NoProfile -ExecutionPolicy Bypass -Command \"{}\"",
        ps.replace('"', "\\\"")
    )
}

fn remote_rpc_error(raw: &str) -> Option<String> {
    let value: Value = serde_json::from_str(raw).ok()?;

    if let Some(message) = value.pointer("/error/message").and_then(Value::as_str) {
        return Some(message.to_string());
    }

    if value
        .pointer("/result/isError")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        if let Some(text) = value
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
        {
            return Some(text.to_string());
        }
        return Some("remote node reported an error".to_string());
    }

    None
}

fn link_mirror_tool(args: &Value) -> Result<String, String> {
    let local_path = args["local_path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'local_path' is required")?;
    let remote_node = args["remote_node"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'remote_node' is required")?;
    let remote_path = args
        .get("remote_path")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());

    // Validate that the remote node is currently connected.
    if !fleet::NODE_REGISTRY.contains_key(remote_node) {
        return Err(format!(
            "node '{remote_node}' is not currently connected — run cortex_fleet_list_nodes to see available nodes"
        ));
    }

    Ok(fleet::link_mirror(local_path, remote_node, remote_path))
}

fn unlink_mirror_tool(args: &Value) -> Result<String, String> {
    let local_path = args["local_path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'local_path' is required")?;
    Ok(fleet::unlink_mirror(local_path))
}

// ── cortex_fleet_wormhole ─────────────────────────────────────────────────────

/// Chunk size used by the relay loop: 512 KiB balances latency vs. overhead.
const WORMHOLE_CHUNK_BYTES: u64 = 512 * 1024;
/// Per-chunk timeout when waiting for a remote read/write acknowledgement.
const WORMHOLE_CHUNK_TIMEOUT: Duration = Duration::from_secs(120);

fn fleet_wormhole(args: &Value) -> Result<String, String> {
    let source_node = args["source_node"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'source_node' is required")?;
    let source_path = args["source_path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'source_path' is required")?;
    let target_node = args["target_node"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'target_node' is required")?;
    let target_path = args["target_path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'target_path' is required")?;

    // Validate both nodes are currently connected before touching anything.
    if !fleet::NODE_REGISTRY.contains_key(source_node) {
        return Err(format!(
            "source node '{source_node}' is not currently connected \
             — run cortex_fleet_list_nodes to see available nodes"
        ));
    }
    if !fleet::NODE_REGISTRY.contains_key(target_node) {
        return Err(format!(
            "target node '{target_node}' is not currently connected \
             — run cortex_fleet_list_nodes to see available nodes"
        ));
    }

    // Clone all strings before moving into the background thread.
    let src_node = source_node.to_string();
    let src_path = source_path.to_string();
    let tgt_node = target_node.to_string();
    let tgt_path = target_path.to_string();

    std::thread::spawn(move || {
        wormhole_relay_loop(&src_node, &src_path, &tgt_node, &tgt_path);
    });

    Ok(format!(
        "Wormhole transfer initiated in the background \
         from '{source_node}:{source_path}' to '{target_node}:{target_path}'."
    ))
}

/// Background relay loop — reads chunks from `source_node` and streams each
/// one directly to `target_node` without ever touching the LLM context window.
///
/// Called inside a plain `std::thread` so `blocking_send` on tokio channels is
/// permitted (tokio docs: blocking_send panics only inside async tasks).
fn wormhole_relay_loop(source_node: &str, source_path: &str, target_node: &str, target_path: &str) {
    let mut offset: u64 = 0;
    let mut chunk_index: u64 = 0;

    loop {
        // ── 1. Read next chunk from source ───────────────────────────────────
        let read_id = uuid::Uuid::new_v4().to_string();
        let read_payload = json!({
            "jsonrpc": "2.0",
            "id":      read_id,
            "method":  "tools/call",
            "params": {
                "name": "cortex_remote_fs_read_chunk",
                "arguments": {
                    "path":       source_path,
                    "offset":     offset,
                    "chunk_size": WORMHOLE_CHUNK_BYTES,
                }
            }
        });
        let read_str = match serde_json::to_string(&read_payload) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!(
                    source_node,
                    source_path,
                    offset,
                    "wormhole: failed to serialise read request: {e}"
                );
                return;
            }
        };

        let read_rx = match fleet::send_to_node(source_node, &read_id, &read_str) {
            Ok(rx) => rx,
            Err(e) => {
                tracing::error!(
                    source_node,
                    source_path,
                    offset,
                    "wormhole: send_to_node (read) failed: {e}"
                );
                return;
            }
        };

        let read_raw = match read_rx.recv_timeout(WORMHOLE_CHUNK_TIMEOUT) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!(
                    source_node,
                    source_path,
                    offset,
                    "wormhole: timeout/disconnect waiting for read chunk #{chunk_index}: {e}"
                );
                fleet::PENDING_REQUESTS.remove(&read_id);
                return;
            }
        };

        let (content_b64, next_offset, eof) = match parse_read_chunk_response(&read_raw) {
            Ok(v) => v,
            Err(e) => {
                tracing::error!(
                    source_node,
                    source_path,
                    offset,
                    "wormhole: could not parse read response for chunk #{chunk_index}: {e}"
                );
                return;
            }
        };

        // ── 2. Write chunk to target ─────────────────────────────────────────
        let write_id = uuid::Uuid::new_v4().to_string();
        let write_payload = json!({
            "jsonrpc": "2.0",
            "id":      write_id,
            "method":  "tools/call",
            "params": {
                "name": "cortex_remote_fs_write_chunk",
                "arguments": {
                    "path":           target_path,
                    "content_base64": content_b64,
                    // First chunk truncates/creates the file; subsequent chunks append.
                    "append":         chunk_index > 0,
                }
            }
        });
        let write_str = match serde_json::to_string(&write_payload) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!(
                    target_node,
                    target_path,
                    offset,
                    "wormhole: failed to serialise write request for chunk #{chunk_index}: {e}"
                );
                return;
            }
        };

        let write_rx = match fleet::send_to_node(target_node, &write_id, &write_str) {
            Ok(rx) => rx,
            Err(e) => {
                tracing::error!(
                    target_node,
                    target_path,
                    offset,
                    "wormhole: send_to_node (write) failed for chunk #{chunk_index}: {e}"
                );
                return;
            }
        };

        if let Err(e) = write_rx.recv_timeout(WORMHOLE_CHUNK_TIMEOUT) {
            tracing::error!(
                target_node,
                target_path,
                offset,
                "wormhole: timeout/disconnect waiting for write ack for chunk #{chunk_index}: {e}"
            );
            fleet::PENDING_REQUESTS.remove(&write_id);
            return;
        }

        tracing::debug!(
            source_node,
            source_path,
            target_node,
            target_path,
            chunk = chunk_index,
            offset,
            "wormhole: chunk relayed"
        );

        if eof {
            tracing::info!(
                source_node,
                source_path,
                target_node,
                target_path,
                chunks = chunk_index + 1,
                "wormhole: transfer complete"
            );
            return;
        }

        offset = next_offset;
        chunk_index += 1;
    }
}

/// Extract `(content_base64, next_offset, eof)` from a raw `cortex_remote_fs_read_chunk`
/// JSON-RPC response frame.
///
/// The remote tool wraps its result as:
/// `{ "result": { "content": [{ "type": "text", "text": "<json>" }] } }`
/// where the inner JSON contains `content_base64`, `next_offset`, and `eof`.
fn parse_read_chunk_response(raw: &str) -> Result<(String, u64, bool), String> {
    let val: Value =
        serde_json::from_str(raw).map_err(|e| format!("invalid JSON-RPC frame: {e}"))?;

    if let Some(err) = val.get("error") {
        return Err(format!("remote RPC error: {err}"));
    }

    // content[0].text is a pretty-printed JSON string of the chunk metadata.
    let text = val
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .ok_or("response missing /result/content/0/text")?;

    let inner: Value =
        serde_json::from_str(text).map_err(|e| format!("inner JSON parse failed: {e}"))?;

    // Check whether the remote reported an error via isError.
    if val
        .pointer("/result/isError")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Err(format!("remote tool error: {text}"));
    }

    let b64 = inner
        .get("content_base64")
        .and_then(Value::as_str)
        .ok_or("chunk response missing 'content_base64'")?;

    let next_offset = inner
        .get("next_offset")
        .and_then(Value::as_u64)
        .ok_or("chunk response missing 'next_offset'")?;

    let eof = inner.get("eof").and_then(Value::as_bool).unwrap_or(false);

    Ok((b64.to_string(), next_offset, eof))
}

// ── Phase 34: Distributed Cron Engine ─────────────────────────────────────────

/// Schedule a recurring cron task on a specific fleet node.
fn schedule_task(args: &Value) -> Result<String, String> {
    let cron_expr = args["cron_expr"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'cron_expr' is required")?;
    let target_node = args["target_node"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'target_node' is required")?;
    let tool_name = args["tool_name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'tool_name' is required")?;
    let job_args = args.get("args").cloned().unwrap_or_else(|| json!({}));

    // Validate the cron expression before registering anything.
    fleet::validate_cron_expr(cron_expr)?;

    let job_id = uuid::Uuid::new_v4().to_string();

    fleet::register_scheduled_job(fleet::JobInfo {
        id: job_id.clone(),
        cron_expr: cron_expr.to_string(),
        target_node: target_node.to_string(),
        tool_name: tool_name.to_string(),
        args: job_args,
    })?;

    tracing::info!(
        target:      "cortex_fleet",
        job_id       = %job_id,
        cron_expr    = %cron_expr,
        target_node  = %target_node,
        tool_name    = %tool_name,
        "Scheduled new cron task"
    );

    serde_json::to_string_pretty(&json!({
        "job_id":      job_id,
        "cron_expr":   cron_expr,
        "target_node": target_node,
        "tool_name":   tool_name,
        "status":      "scheduled",
    }))
    .map_err(|e| e.to_string())
}

/// List all currently active scheduled jobs.
fn list_schedules() -> Result<String, String> {
    let jobs: Vec<serde_json::Value> = fleet::SCHEDULED_JOBS
        .iter()
        .map(|e| {
            json!({
                "job_id":      e.id,
                "cron_expr":   e.cron_expr,
                "target_node": e.target_node,
                "tool_name":   e.tool_name,
                "args":        e.args,
            })
        })
        .collect();

    serde_json::to_string_pretty(&json!({ "count": jobs.len(), "jobs": jobs }))
        .map_err(|e| e.to_string())
}

// ── Phase 35: Scheduler Fix & Fleet Orchestrator ───────────────────────────

/// Cancel a previously scheduled cron job by its job ID.
///
/// Removing the entry from `SCHEDULED_JOBS` is sufficient: the async
/// `run_job_loop` checks for the key before each tick and exits cleanly.
fn cancel_schedule(args: &Value) -> Result<String, String> {
    let job_id = args["job_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'job_id' is required")?;

    match fleet::SCHEDULED_JOBS.remove(job_id) {
        Some(_) => {
            tracing::info!(
                target: "cortex_fleet",
                job_id = %job_id,
                "Scheduled job cancelled"
            );
            serde_json::to_string_pretty(&json!({
                "job_id": job_id,
                "status": "cancelled",
            }))
            .map_err(|e| e.to_string())
        }
        None => Err(format!(
            "no scheduled job found with id '{}'. \
             Use cortex_fleet_list_schedules to see active jobs.",
            job_id
        )),
    }
}

/// Execute a sequential pipeline of tools across multiple remote nodes.
///
/// Returns immediately with a confirmation; the pipeline runs in a background
/// OS thread so the synchronous MCP main loop is never blocked.  Steps execute
/// in order: Step N+1 does not start until Step N's response is received.  Any
/// step failure halts the entire pipeline.
fn run_pipeline(args: &Value) -> Result<String, String> {
    let pipeline_name = args["pipeline_name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'pipeline_name' is required")?;
    let steps = args
        .get("steps")
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
        .ok_or("'steps' must be a non-empty array")?;

    // Validate each step and build a clean owned list before spawning.
    let mut pipeline_steps: Vec<PipelineStep> = Vec::with_capacity(steps.len());
    for (i, step) in steps.iter().enumerate() {
        let step_name = step["step_name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("steps[{i}]: 'step_name' is required"))?;
        let target_node = step["target_node"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("steps[{i}]: 'target_node' is required"))?;
        let tool_name = step["tool_name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("steps[{i}]: 'tool_name' is required"))?;

        // Validate that the target node is online before committing.
        if !fleet::NODE_REGISTRY.contains_key(target_node) {
            return Err(format!(
                "steps[{i}] '{step_name}': node '{target_node}' is not currently connected — \
                 run cortex_fleet_list_nodes to see available nodes"
            ));
        }

        pipeline_steps.push(PipelineStep {
            step_name: step_name.to_string(),
            target_node: target_node.to_string(),
            tool_name: tool_name.to_string(),
            args: step.get("args").cloned().unwrap_or_else(|| json!({})),
        });
    }

    let n_steps = pipeline_steps.len();
    let name = pipeline_name.to_string();
    let pipeline_id = uuid::Uuid::new_v4().to_string();

    // Insert initial state so the UI can observe the pipeline immediately.
    fleet::ACTIVE_PIPELINES.insert(
        pipeline_id.clone(),
        fleet::PipelineState {
            id: pipeline_id.clone(),
            name: name.clone(),
            total_steps: n_steps,
            current_step: 0,
            status: "RUNNING".to_string(),
        },
    );

    let id_for_thread = pipeline_id.clone();
    std::thread::spawn(move || {
        execute_pipeline_steps(&id_for_thread, &name, pipeline_steps);
    });

    Ok(format!(
        "Pipeline '{}' initiated (id: {}) with {} step(s).",
        pipeline_name, pipeline_id, n_steps
    ))
}

/// Serializable step used inside the pipeline background thread.
struct PipelineStep {
    step_name: String,
    target_node: String,
    tool_name: String,
    args: Value,
}

/// Sequentially execute all steps; halt on the first error.
fn execute_pipeline_steps(pipeline_id: &str, pipeline_name: &str, steps: Vec<PipelineStep>) {
    tracing::info!(
        target: "cortex_fleet",
        pipeline = %pipeline_name,
        id       = %pipeline_id,
        steps    = steps.len(),
        "Pipeline started"
    );

    for (idx, step) in steps.iter().enumerate() {
        // Advance current_step before executing so the UI shows which step is active.
        if let Some(mut state) = fleet::ACTIVE_PIPELINES.get_mut(pipeline_id) {
            state.current_step = idx;
        }
        let request_id = uuid::Uuid::new_v4().to_string();
        let payload = json!({
            "jsonrpc": "2.0",
            "id":      &request_id,
            "method":  "tools/call",
            "params":  { "name": &step.tool_name, "arguments": &step.args }
        });

        let payload_str = match serde_json::to_string(&payload) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!(
                    target: "cortex_fleet",
                    pipeline  = %pipeline_name,
                    step      = idx,
                    step_name = %step.step_name,
                    "Pipeline halted: failed to serialise payload: {e}"
                );
                if let Some(mut state) = fleet::ACTIVE_PIPELINES.get_mut(pipeline_id) {
                    state.status = "FAILED".to_string();
                }
                super::os::send_notification(
                    &format!("Pipeline \"{}\" Failed", pipeline_name),
                    &format!(
                        "Step {} \"{}\" — payload serialisation error",
                        idx + 1,
                        step.step_name
                    ),
                    true,
                );
                return;
            }
        };

        tracing::info!(
            target: "cortex_fleet",
            pipeline    = %pipeline_name,
            step        = idx,
            step_name   = %step.step_name,
            target_node = %step.target_node,
            tool        = %step.tool_name,
            "Executing pipeline step"
        );

        let rx = match fleet::send_to_node(&step.target_node, &request_id, &payload_str) {
            Ok(rx) => rx,
            Err(e) => {
                tracing::error!(
                    target: "cortex_fleet",
                    pipeline  = %pipeline_name,
                    step      = idx,
                    step_name = %step.step_name,
                    "Pipeline halted: could not reach node: {e}"
                );
                if let Some(mut state) = fleet::ACTIVE_PIPELINES.get_mut(pipeline_id) {
                    state.status = "FAILED".to_string();
                }
                super::os::send_notification(
                    &format!("Pipeline \"{}\" Failed", pipeline_name),
                    &format!(
                        "Step {} \"{}\" — could not reach node '{}': {}",
                        idx + 1,
                        step.step_name,
                        step.target_node,
                        e
                    ),
                    true,
                );
                return;
            }
        };

        match rx.recv_timeout(EXECUTE_TIMEOUT) {
            Ok(response) => {
                // Check whether the remote reported isError=true.
                let is_error = serde_json::from_str::<Value>(&response)
                    .ok()
                    .and_then(|v| v.pointer("/result/isError").and_then(Value::as_bool))
                    .unwrap_or(false);

                if is_error {
                    tracing::error!(
                        target: "cortex_fleet",
                        pipeline  = %pipeline_name,
                        step      = idx,
                        step_name = %step.step_name,
                        response  = %response,
                        "Pipeline halted: step returned an error"
                    );
                    if let Some(mut state) = fleet::ACTIVE_PIPELINES.get_mut(pipeline_id) {
                        state.status = "FAILED".to_string();
                    }
                    super::os::send_notification(
                        &format!("Pipeline \"{}\" Failed", pipeline_name),
                        &format!(
                            "Halted at step {} \"{}\" (isError=true)",
                            idx + 1,
                            step.step_name
                        ),
                        true,
                    );
                    return;
                }

                tracing::info!(
                    target: "cortex_fleet",
                    pipeline  = %pipeline_name,
                    step      = idx,
                    step_name = %step.step_name,
                    "Pipeline step completed successfully"
                );
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                fleet::PENDING_REQUESTS.remove(&request_id);
                tracing::error!(
                    target: "cortex_fleet",
                    pipeline  = %pipeline_name,
                    step      = idx,
                    step_name = %step.step_name,
                    "Pipeline halted: step timed out after {}s",
                    EXECUTE_TIMEOUT.as_secs()
                );
                if let Some(mut state) = fleet::ACTIVE_PIPELINES.get_mut(pipeline_id) {
                    state.status = "FAILED".to_string();
                }
                super::os::send_notification(
                    &format!("Pipeline \"{}\" Failed", pipeline_name),
                    &format!(
                        "Step {} \"{}\" timed out after {}s",
                        idx + 1,
                        step.step_name,
                        EXECUTE_TIMEOUT.as_secs()
                    ),
                    true,
                );
                return;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                fleet::PENDING_REQUESTS.remove(&request_id);
                tracing::error!(
                    target: "cortex_fleet",
                    pipeline  = %pipeline_name,
                    step      = idx,
                    step_name = %step.step_name,
                    "Pipeline halted: node disconnected before responding"
                );
                if let Some(mut state) = fleet::ACTIVE_PIPELINES.get_mut(pipeline_id) {
                    state.status = "FAILED".to_string();
                }
                super::os::send_notification(
                    &format!("Pipeline \"{}\" Failed", pipeline_name),
                    &format!(
                        "Step {} \"{}\" — node disconnected before responding",
                        idx + 1,
                        step.step_name
                    ),
                    true,
                );
                return;
            }
        }
    }

    tracing::info!(
        target: "cortex_fleet",
        pipeline = %pipeline_name,
        steps    = steps.len(),
        "Pipeline completed successfully"
    );
    if let Some(mut state) = fleet::ACTIVE_PIPELINES.get_mut(pipeline_id) {
        state.current_step = steps.len();
        state.status = "COMPLETED".to_string();
    }
    super::os::send_notification(
        &format!("Pipeline \"{}\" Completed", pipeline_name),
        &format!("All {} step(s) finished successfully.", steps.len()),
        false,
    );
}

/// All fleet tool schemas, returned by `tools/list`.
pub fn register_tools() -> Vec<CortexTool> {
    vec![
        // ── cortex_fleet_network_map ─────────────────────────────────────
        CortexTool {
            name: "cortex_fleet_network_map".to_string(),
            schema: json!({
                "name": "cortex_fleet_network_map",
                "description": "Retrieve the real-time topology and telemetry of the entire Cortex Fleet. \
            Returns a list of all currently connected remote nodes, their availability, and any active real-time \
            Mirror Links. Always use this tool to survey the network before executing fleet broadcasts, \
            wormhole transfers, or linking new mirrors.",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "required": []
                }
            }),
            handler: ToolHandler::Sync(fleet_handler),
            is_rules_reader: false,
            is_mutation: false,
        },
        // ── cortex_fleet_list_nodes ──────────────────────────────────────
        CortexTool {
            name: "cortex_fleet_list_nodes".to_string(),
            schema: json!({
                "name": "cortex_fleet_list_nodes",
                "description": "List all currently connected remote nodes in the fleet, including their hostname, OS, and CPU architecture. Use this before cortex_fleet_execute to discover available targets.",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "required": []
                }
            }),
            handler: ToolHandler::Sync(fleet_handler),
            is_rules_reader: false,
            is_mutation: false,
        },
        // ── cortex_fleet_wakeup ─────────────────────────────────────────
        CortexTool {
            name: "cortex_fleet_wakeup".to_string(),
            schema: json!({
                "name": "cortex_fleet_wakeup",
                "description": "Zero-knowledge remote bootstrap using Fleet Vault profiles. Looks up node credentials and OS metadata from the secure fleet_profiles database and starts cortex-remote on the target host over SSH without exposing raw passwords/keys in the prompt.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "node_name": {
                            "type": "string",
                            "description": "Fleet profile name to wake (for example: windows-test, ubuntu-ci, mac-mini)."
                        }
                    },
                    "required": ["node_name"]
                }
            }),
            handler: ToolHandler::Sync(fleet_handler),
            is_rules_reader: false,
            is_mutation: true,
        },
        // ── cortex_fleet_bootstrap ─────────────────────────────────────
        CortexTool {
            name: "cortex_fleet_bootstrap".to_string(),
            schema: json!({
                "name": "cortex_fleet_bootstrap",
                "description": "Zero-touch provisioning for a Fleet Vault node. Resolves the correct local cortex-remote binary for the node OS, securely uploads it over SCP/SFTP-compatible SSH transport, prepares remote workspace/binary permissions, and starts the agent in the background.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "node_name": {
                            "type": "string",
                            "description": "Fleet profile name to deploy and start (for example: ubuntu-ci, mac-mini, windows-test)."
                        }
                    },
                    "required": ["node_name"]
                }
            }),
            handler: ToolHandler::Sync(fleet_handler),
            is_rules_reader: false,
            is_mutation: true,
        },
        // ── cortex_fleet_install_service (Phase 99) ───────────────────────
        CortexTool {
            name: "cortex_fleet_install_service".to_string(),
            schema: json!({
                "name": "cortex_fleet_install_service",
                "description": "Install cortex-remote as a persistent native service on a Fleet Vault node. On Linux the agent is registered as a systemd user unit (auto-restart, starts on login). On macOS it is loaded as a LaunchAgent (RunAtLoad+KeepAlive). On Windows it is registered via NSSM or a Scheduled Task fallback. After this call the agent will survive reboots and restart on failure without any further intervention.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "node_name": {
                            "type": "string",
                            "description": "Fleet profile name of the target node (must already be reachable via SSH)."
                        },
                        "service_type": {
                            "type": "string",
                            "enum": ["auto", "systemd", "launchd", "windows"],
                            "description": "Force a specific service mechanism. 'auto' (default) derives the mechanism from the node's os_type."
                        }
                    },
                    "required": ["node_name"]
                }
            }),
            handler: ToolHandler::Sync(fleet_handler),
            is_rules_reader: false,
            is_mutation: true,
        },
        // ── cortex_fleet_executor (Phase 73 consolidation) ───────────────
        CortexTool {
            name: "cortex_fleet_executor".to_string(),
            schema: json!({
                "name": "cortex_fleet_executor",
                "description": "Router tool for core fleet execution modes: single, batch, broadcast, and pipeline. Routes to existing Fleet Commander logic without removing underlying implementations.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "mode": {
                            "type": "string",
                            "enum": ["single", "batch", "broadcast", "pipeline"],
                            "description": "single: execute one remote call. batch: execute multiple remote calls. broadcast: fan-out one call to all nodes. pipeline: sequential cross-node workflow."
                        },
                        "node_id": {
                            "type": "string",
                            "description": "Target node hostname for mode='single'."
                        },
                        "tool_name": {
                            "type": "string",
                            "description": "Remote tool name for single/broadcast modes, or per-task field in batch/pipeline."
                        },
                        "tool_args": {
                            "type": "object",
                            "description": "Arguments for tool_name in single/broadcast modes or per-task field.",
                            "default": {}
                        },
                        "tasks": {
                            "type": "array",
                            "description": "Task list for batch/pipeline modes. Each task supports node_id, tool_name, and tool_args.",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "node_id": { "type": "string" },
                                    "tool_name": { "type": "string" },
                                    "tool_args": { "type": "object", "default": {} },
                                    "step_name": { "type": "string" }
                                },
                                "required": ["node_id", "tool_name"]
                            }
                        },
                        "pipeline_name": {
                            "type": "string",
                            "description": "Optional pipeline name for mode='pipeline'."
                        },
                        "node_overrides": {
                            "type": "object",
                            "description": "Optional per-node overrides for mode='broadcast'.",
                            "default": {}
                        }
                    },
                    "required": ["mode"]
                }
            }),
            handler: ToolHandler::Sync(fleet_handler),
            is_rules_reader: false,
            is_mutation: true,
        },
        CortexTool {
            name: "cortex_fleet_ota_update".to_string(),
            schema: json!({
                "name": "cortex_fleet_ota_update",
                "description": "Broadcast an Over-The-Air update command to all connected remote nodes. Each node downloads the latest cortex-remote artifact for its OS and architecture in the background, replaces the installed binary, and attempts to restart its daemon/service.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "download_url_template": {
                            "type": "string",
                            "description": "Download URL template for the OTA artifact. The placeholders {os} and {arch} are replaced per node before dispatch, for example 'https://github.com/cortex-works/releases/latest/download/cortex-remote-{os}-{arch}'."
                        }
                    },
                    "required": ["download_url_template"]
                }
            }),
            handler: ToolHandler::Sync(fleet_handler),
            is_rules_reader: false,
            is_mutation: true,
        },
        // ── cortex_fleet_link_manager (Phase 73.1 consolidation) ───────────
        CortexTool {
            name: "cortex_fleet_link_manager".to_string(),
            schema: json!({
                "name": "cortex_fleet_link_manager",
                "description": "Router tool for mirror-link and wormhole transfer operations. Use action enum to create/remove mirror links or run node-to-node wormhole file transfer.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "action": {
                            "type": "string",
                            "enum": ["link", "unlink", "wormhole"],
                            "description": "link: register mirror link. unlink: remove mirror link. wormhole: transfer file between two nodes."
                        },
                        "local_path": {
                            "type": "string",
                            "description": "Local workspace path for action='link' or action='unlink'."
                        },
                        "remote_node": {
                            "type": "string",
                            "description": "Destination node for action='link'."
                        },
                        "remote_path": {
                            "type": "string",
                            "description": "Optional remote workspace root for action='link'."
                        },
                        "source_node": {
                            "type": "string",
                            "description": "Source node for action='wormhole'."
                        },
                        "source_path": {
                            "type": "string",
                            "description": "Source file path for action='wormhole'."
                        },
                        "target_node": {
                            "type": "string",
                            "description": "Target node for action='wormhole'."
                        },
                        "target_path": {
                            "type": "string",
                            "description": "Destination file path for action='wormhole'."
                        }
                    },
                    "required": ["action"]
                }
            }),
            handler: ToolHandler::Sync(fleet_handler),
            is_rules_reader: false,
            is_mutation: true,
        },
        // ── Phase 34: cortex_fleet_schedule_task ────────────────────────────
        CortexTool {
            name: "cortex_fleet_schedule_task".to_string(),
            schema: json!({
                "name": "cortex_fleet_schedule_task",
                "description": "Schedule a recurring cron task to run a tool on a specific remote fleet node. \
            The task fires on the cron schedule until the process restarts or the job is removed. \
            Use standard 5-field Unix cron syntax (min hr dom mon dow) or 6-field with leading seconds. \
            Examples: '*/5 * * * *' (every 5 minutes), '0 2 * * *' (daily at 02:00 UTC). \
            Returns the generated job_id which can be used to identify the job in cortex_fleet_list_schedules.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "cron_expr": {
                            "type": "string",
                            "description": "Cron expression defining the schedule. 5-field Unix format: 'min hr dom mon dow', \
            or 6-field with leading seconds: 'sec min hr dom mon dow'. Special values (* /n) supported."
                        },
                        "target_node": {
                            "type": "string",
                            "description": "Hostname of the fleet node that will execute the tool on each tick (from cortex_fleet_list_nodes)."
                        },
                        "tool_name": {
                            "type": "string",
                            "description": "The remote tool to invoke on each cron tick, e.g. 'cortex_act_shell_exec'."
                        },
                        "args": {
                            "type": "object",
                            "description": "Arguments forwarded to the tool unchanged on every invocation.",
                            "default": {}
                        }
                    },
                    "required": ["cron_expr", "target_node", "tool_name"]
                }
            }),
            handler: ToolHandler::Sync(fleet_handler),
            is_rules_reader: false,
            is_mutation: true,
        },
        // ── Phase 34: cortex_fleet_list_schedules ───────────────────────────
        CortexTool {
            name: "cortex_fleet_list_schedules".to_string(),
            schema: json!({
                "name": "cortex_fleet_list_schedules",
                "description": "List all currently active scheduled cron jobs in the fleet. \
            Returns each job's id, cron expression, target node, tool name, and arguments.",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "required": []
                }
            }),
            handler: ToolHandler::Sync(fleet_handler),
            is_rules_reader: false,
            is_mutation: false,
        },
        // ── Phase 35: cortex_fleet_cancel_schedule ──────────────────────────
        CortexTool {
            name: "cortex_fleet_cancel_schedule".to_string(),
            schema: json!({
                "name": "cortex_fleet_cancel_schedule",
                "description": "Cancel a previously scheduled recurring cron job. \
            The job will stop firing after the current tick (if one is in progress) and be removed from \
            cortex_fleet_list_schedules. Use cortex_fleet_list_schedules to find the job_id.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "job_id": {
                            "type": "string",
                            "description": "The UUID job identifier returned by cortex_fleet_schedule_task."
                        }
                    },
                    "required": ["job_id"]
                }
            }),
            handler: ToolHandler::Sync(fleet_handler),
            is_rules_reader: false,
            is_mutation: true,
        },
        // ── Phase 101: cortex_fleet_get_logs ────────────────────────────────
        CortexTool {
            name: "cortex_fleet_get_logs".to_string(),
            schema: json!({
                "name": "cortex_fleet_get_logs",
                "description": "Retrieve the last N lines of the cortex-remote agent log from a Fleet Vault node over SSH. \
            Useful for diagnosing agent crashes, connection failures, or deployment issues. \
            Automatically selects the correct log path for Linux/macOS (~/.cortex/logs/cortex-remote.log) and Windows.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "node_name": {
                            "type": "string",
                            "description": "Fleet profile name of the target node."
                        },
                        "lines": {
                            "type": "integer",
                            "description": "Number of log lines to fetch (default: 100, max: 1000).",
                            "default": 100,
                            "minimum": 1,
                            "maximum": 1000
                        }
                    },
                    "required": ["node_name"]
                }
            }),
            handler: ToolHandler::Sync(fleet_handler),
            is_rules_reader: false,
            is_mutation: false,
        },
    ]
}
