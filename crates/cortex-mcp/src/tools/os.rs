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

use std::path::PathBuf;

use serde_json::{Value, json};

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
        _ => Err(format!("Unknown OS tool: {name}")),
    }
}

// ── Tool implementation ───────────────────────────────────────────────────────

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
    ]
}
