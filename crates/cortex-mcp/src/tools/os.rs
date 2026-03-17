//! Host OS interaction tools exposed to the AI agent via MCP (Phase 38).
//!
//! | Tool               | What it does                                                 |
//! |--------------------|--------------------------------------------------------------|
//! | `cortex_os_notify` | Trigger a native desktop notification on the host machine.  |
//!
//! # Platform support
//!
//! Backed by `notify-rust` which uses:
//! * **macOS** — `NSUserNotification` / `UNUserNotificationCenter`
//! * **Linux** — D-Bus `org.freedesktop.Notifications`
//! * **Windows** — Windows Toast notifications
//!
//! The tool is non-fatal: if the notification daemon is unavailable (e.g. a
//! headless CI runner) the error is returned to the caller rather than
//! crashing the MCP gateway.

use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};
use uuid::Uuid;

use super::registry::{CortexTool, ToolHandler};

// ── Handler ───────────────────────────────────────────────────────────────────

pub fn os_handler(
    name: &str,
    args: &Value,
    _workspace_roots: &[PathBuf],
    _workspace_names: &[String],
) -> Result<String, String> {
    match name {
        "cortex_os_notify"          => notify(args),
        "cortex_os_create_workspace" => create_workspace(args),
        "cortex_os_list_workspaces"  => list_workspaces(),
        _ => Err(format!("Unknown OS tool: {name}")),
    }
}

// ── Tool implementation ───────────────────────────────────────────────────────

fn workspaces_root() -> Result<PathBuf, String> {
    let home = dirs::home_dir().ok_or("Could not resolve home directory")?;
    Ok(home.join(".cortex-works").join("workspaces"))
}

fn sanitize_project_name(project_name: &str) -> String {
    let mut sanitized = String::with_capacity(project_name.len());
    let mut last_was_separator = false;

    for ch in project_name.chars() {
        let normalized = if ch.is_ascii_alphanumeric() {
            last_was_separator = false;
            ch.to_ascii_lowercase()
        } else if !last_was_separator {
            last_was_separator = true;
            '_'
        } else {
            continue;
        };

        sanitized.push(normalized);
    }

    sanitized.trim_matches('_').to_string()
}

fn create_workspace(args: &Value) -> Result<String, String> {
    let project_name = args["project_name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("'project_name' is required and must be a non-empty string")?;

    let project_slug = sanitize_project_name(project_name);
    if project_slug.is_empty() {
        return Err("'project_name' must contain at least one alphanumeric character".to_string());
    }

    let root = workspaces_root()?;
    fs::create_dir_all(&root)
        .map_err(|e| format!("Failed to create workspaces root '{}': {e}", root.display()))?;

    let folder_name = format!("{}_{}", project_slug, Uuid::new_v4().simple());
    let workspace_path = root.join(&folder_name);

    fs::create_dir_all(&workspace_path).map_err(|e| {
        format!(
            "Failed to create workspace directory '{}': {e}",
            workspace_path.display()
        )
    })?;

    let absolute_path = workspace_path
        .canonicalize()
        .unwrap_or(workspace_path.clone());

    Ok(json!({
        "status": "created",
        "project_name": project_name,
        "folder_name": folder_name,
        "absolute_path": absolute_path,
        "message": format!(
            "Created isolated workspace at {}",
            absolute_path.display()
        ),
    })
    .to_string())
}

fn list_workspaces() -> Result<String, String> {
    let root = workspaces_root()?;
    fs::create_dir_all(&root)
        .map_err(|e| format!("Failed to create workspaces root '{}': {e}", root.display()))?;

    let mut workspaces = Vec::new();
    let entries = fs::read_dir(&root)
        .map_err(|e| format!("Failed to read workspaces root '{}': {e}", root.display()))?;

    for entry in entries {
        let entry = entry.map_err(|e| format!("Failed to read workspace entry: {e}"))?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }

        let folder_name = entry.file_name().to_string_lossy().into_owned();
        let absolute_path = path.canonicalize().unwrap_or(path);
        workspaces.push(json!({
            "folder_name": folder_name,
            "absolute_path": absolute_path,
        }));
    }

    workspaces.sort_by(|a, b| {
        let left = a["folder_name"].as_str().unwrap_or_default();
        let right = b["folder_name"].as_str().unwrap_or_default();
        left.cmp(right)
    });

    Ok(json!({
        "root": root,
        "workspaces": workspaces,
    })
    .to_string())
}

fn notify(args: &Value) -> Result<String, String> {
    let summary = args["summary"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'summary' is required")?;

    let body = args["body"].as_str().unwrap_or("");

    let urgency_str = args["urgency"].as_str().unwrap_or("normal");

    use notify_rust::Notification;

    let mut notif = Notification::new();
    notif.summary(summary)
         .body(body)
         .appname("Cortex Works");

    // urgency() is only available on Linux/BSD (D-Bus). macOS uses its own
    // notification system that does not have an urgency concept.
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use notify_rust::Urgency;
        let urgency = match urgency_str {
            "low"      => Urgency::Low,
            "critical" => Urgency::Critical,
            _          => Urgency::Normal,
        };
        notif.urgency(urgency);
    }

    notif.show().map_err(|e| format!("Failed to send OS notification: {e}"))?;

    Ok(json!({
        "status":  "sent",
        "summary": summary,
        "urgency": urgency_str,
    }).to_string())
}

// ── Convenience helper (used by pipeline orchestrator) ────────────────────────

/// Fire-and-forget helper for internal use by other modules (e.g. fleet pipeline
/// orchestrator).  Errors are logged at WARN level rather than propagated.
pub fn send_notification(summary: &str, body: &str, critical: bool) {
    use notify_rust::Notification;

    let mut notif = Notification::new();
    notif.summary(summary)
         .body(body)
         .appname("Cortex Works");

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use notify_rust::Urgency;
        notif.urgency(if critical { Urgency::Critical } else { Urgency::Normal });
    }

    // Suppress "unused variable" warning on macOS where urgency is unavailable.
    let _ = critical;

    if let Err(e) = notif.show() {
        tracing::warn!(
            target: "cortex_os",
            summary = %summary,
            "OS notification failed (non-fatal): {e}"
        );
    }
}

// ── Schemas ───────────────────────────────────────────────────────────────────

pub fn register_tools() -> Vec<CortexTool> {
    vec![
        CortexTool {
            name: "cortex_os_notify".to_string(),
            schema: json!({
                "name": "cortex_os_notify",
                "description": "Trigger a native desktop notification on the host machine. \
                    Use this to proactively alert the developer when a long-running task \
                    completes or fails without requiring them to poll the Studio UI. \
                    Supports low / normal / critical urgency levels.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "summary": {
                            "type": "string",
                            "description": "Short notification title (e.g. 'Pipeline Completed')."
                        },
                        "body": {
                            "type": "string",
                            "description": "Optional longer description shown below the title."
                        },
                        "urgency": {
                            "type": "string",
                            "enum": ["low", "normal", "critical"],
                            "description": "Notification urgency level. 'critical' shows persistently \
                                on macOS/Linux and plays a distinct alert sound."
                        }
                    },
                    "required": ["summary"]
                }
            }),
            handler:       ToolHandler::Sync(os_handler),
            is_mutation:   false,
            is_rules_reader: false,
        },
        CortexTool {
            name: "cortex_os_create_workspace".to_string(),
            schema: json!({
                "name": "cortex_os_create_workspace",
                "description": "Create an isolated workspace directory for a new project or task. Always use this tool before starting a multi-file generation task to keep the host system clean. Returns the absolute path to the new workspace.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "project_name": {
                            "type": "string",
                            "description": "Short descriptive project name used as the workspace folder prefix, for example 'snake_game' or 'react_dashboard'."
                        }
                    },
                    "required": ["project_name"]
                }
            }),
            handler:       ToolHandler::Sync(os_handler),
            is_mutation:   true,
            is_rules_reader: false,
        },
        CortexTool {
            name: "cortex_os_list_workspaces".to_string(),
            schema: json!({
                "name": "cortex_os_list_workspaces",
                "description": "List all existing isolated agent workspaces on the host machine.",
                "inputSchema": {
                    "type": "object",
                    "properties": {}
                }
            }),
            handler:       ToolHandler::Sync(os_handler),
            is_mutation:   false,
            is_rules_reader: false,
        },
    ]
}
