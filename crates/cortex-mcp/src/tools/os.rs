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
use std::fs::File;
use std::path::PathBuf;

use flate2::Compression;
use flate2::write::GzEncoder;
use serde_json::{Value, json};
use tar::Builder;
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
        "cortex_os_notify" => notify(args),
        "cortex_workspace_manager" => workspace_manager(args),
        "cortex_os_create_workspace" => create_workspace(args),
        "cortex_os_list_workspaces" => list_workspaces(),
        "cortex_os_remove_workspace" => remove_workspace(args),
        "cortex_os_archive_workspace" => archive_workspace(args),
        _ => Err(format!("Unknown OS tool: {name}")),
    }
}

fn workspace_manager(args: &Value) -> Result<String, String> {
    let action = args["action"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'action' is required and must be one of: create, list, remove, archive")?;

    match action {
        "create" => create_workspace(args),
        "list" => list_workspaces(),
        "remove" => remove_workspace(args),
        "archive" => archive_workspace(args),
        _ => Err(format!(
            "Unsupported workspace action '{action}'. Expected one of: create, list, remove, archive."
        )),
    }
}

// ── Tool implementation ───────────────────────────────────────────────────────

fn workspaces_root() -> Result<PathBuf, String> {
    Ok(crate::config::paths::workspaces_root())
}

fn validated_workspace_path(absolute_path: &str) -> Result<PathBuf, String> {
    let root = workspaces_root()?;
    fs::create_dir_all(&root)
        .map_err(|e| format!("Failed to create workspaces root '{}': {e}", root.display()))?;

    let canonical_root = root.canonicalize().map_err(|e| {
        format!(
            "Failed to resolve workspaces root '{}': {e}",
            root.display()
        )
    })?;

    let input_path = PathBuf::from(absolute_path);
    if !input_path.is_absolute() {
        return Err("'absolute_path' must be an absolute path".to_string());
    }

    let canonical_path = input_path.canonicalize().map_err(|e| {
        format!(
            "Failed to resolve workspace path '{}': {e}",
            input_path.display()
        )
    })?;

    if !canonical_path.starts_with(&canonical_root) {
        return Err(format!(
            "Refusing to operate on '{}': path is outside managed workspaces root '{}'
            ",
            canonical_path.display(),
            canonical_root.display()
        )
        .replace("\n            ", ""));
    }

    if !canonical_path.is_dir() {
        return Err(format!(
            "Refusing to operate on '{}': expected a workspace directory",
            canonical_path.display()
        ));
    }

    Ok(canonical_path)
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

fn remove_workspace(args: &Value) -> Result<String, String> {
    let absolute_path = args["absolute_path"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("'absolute_path' is required and must be a non-empty string")?;

    let workspace_path = validated_workspace_path(absolute_path)?;

    fs::remove_dir_all(&workspace_path).map_err(|e| {
        format!(
            "Failed to remove workspace directory '{}': {e}",
            workspace_path.display()
        )
    })?;

    Ok(json!({
        "status": "removed",
        "absolute_path": workspace_path,
        "message": format!(
            "Removed isolated workspace at {}",
            workspace_path.display()
        ),
    })
    .to_string())
}

fn archive_workspace(args: &Value) -> Result<String, String> {
    let absolute_path = args["absolute_path"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("'absolute_path' is required and must be a non-empty string")?;

    let workspace_path = validated_workspace_path(absolute_path)?;
    let folder_name = workspace_path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("Workspace path does not have a valid UTF-8 folder name")?;

    let archive_name = format!("{folder_name}.tar.gz");
    let archive_path = workspace_path.with_file_name(archive_name);

    let archive_file = File::create(&archive_path)
        .map_err(|e| format!("Failed to create archive '{}': {e}", archive_path.display()))?;

    let encoder = GzEncoder::new(archive_file, Compression::default());
    let mut builder = Builder::new(encoder);
    builder
        .append_dir_all(folder_name, &workspace_path)
        .map_err(|e| {
            format!(
                "Failed to archive workspace '{}': {e}",
                workspace_path.display()
            )
        })?;

    let encoder = builder.into_inner().map_err(|e| {
        format!(
            "Failed to finalize tar archive '{}': {e}",
            archive_path.display()
        )
    })?;

    encoder.finish().map_err(|e| {
        format!(
            "Failed to finalize gzip archive '{}': {e}",
            archive_path.display()
        )
    })?;

    let absolute_archive_path = archive_path.canonicalize().unwrap_or(archive_path.clone());

    Ok(json!({
        "status": "archived",
        "workspace_path": workspace_path,
        "archive_path": absolute_archive_path,
        "message": format!(
            "Archived workspace to {}",
            absolute_archive_path.display()
        ),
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
    notif.summary(summary).body(body).appname("Cortex Works");

    // urgency() is only available on Linux/BSD (D-Bus). macOS uses its own
    // notification system that does not have an urgency concept.
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use notify_rust::Urgency;
        let urgency = match urgency_str {
            "low" => Urgency::Low,
            "critical" => Urgency::Critical,
            _ => Urgency::Normal,
        };
        notif.urgency(urgency);
    }

    notif
        .show()
        .map_err(|e| format!("Failed to send OS notification: {e}"))?;

    Ok(json!({
        "status":  "sent",
        "summary": summary,
        "urgency": urgency_str,
    })
    .to_string())
}

// ── Convenience helper (used by pipeline orchestrator) ────────────────────────

/// Fire-and-forget helper for internal use by other modules (e.g. fleet pipeline
/// orchestrator).  Errors are logged at WARN level rather than propagated.
pub fn send_notification(summary: &str, body: &str, critical: bool) {
    use notify_rust::Notification;

    let mut notif = Notification::new();
    notif.summary(summary).body(body).appname("Cortex Works");

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use notify_rust::Urgency;
        notif.urgency(if critical {
            Urgency::Critical
        } else {
            Urgency::Normal
        });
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
            handler: ToolHandler::Sync(os_handler),
            is_mutation: false,
            is_rules_reader: false,
        },
        CortexTool {
            name: "cortex_workspace_manager".to_string(),
            schema: json!({
                "name": "cortex_workspace_manager",
                "description": "Router tool for isolated workspace lifecycle management. Use action enum to create, list, remove, or archive managed workspaces.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "action": {
                            "type": "string",
                            "enum": ["create", "list", "remove", "archive"],
                            "description": "create: make workspace directory. list: return all workspaces. remove: delete a workspace. archive: create tar.gz artifact."
                        },
                        "project_name": {
                            "type": "string",
                            "description": "Project name used for action='create'."
                        },
                        "absolute_path": {
                            "type": "string",
                            "description": "Workspace path used for action='remove' or action='archive'."
                        }
                    },
                    "required": ["action"]
                }
            }),
            handler: ToolHandler::Sync(os_handler),
            is_mutation: true,
            is_rules_reader: false,
        },
    ]
}
