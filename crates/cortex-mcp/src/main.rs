//! # cortex-mcp — Unified MCP Gateway
//!
//! Single `stdio` JSON-RPC 2.0 server that exposes every Cortex-Works tool
//! through one process.
//!
//! ## Runtime design (avoiding the async trap)
//!
//! | Thread       | Role                                          |
//! |--------------|-----------------------------------------------|
//! | **main**     | Synchronous `std::io` readline MCP loop.      |
//! | **sync**     | Dedicated tokio runtime for `cortex_sync`     |
//!                  daemon (file watchers + axum HTTP API).        |
//!
//! The MCP loop itself is **fully synchronous** (`std::io::BufRead`) — no
//! tokio context on the main thread.  This means `cortex_act` and
//! `cortex_mesh` dispatch functions (which are also synchronous) can never
//! accidentally block a tokio executor.
//!
//! `cortex_sync::run_daemon` runs in a *separate* thread that owns its own
//! `tokio::Runtime`, guaranteeing the two systems never interfere.
//!
//! ## Logging
//! All crates emit structured logs via the `tracing` façade.  cortex-mcp owns
//! the single global subscriber (tracing-subscriber fmt → stderr).
//! Control verbosity with `RUST_LOG=cortex_mcp=info,cortex_ast=warn` etc.
//! Default level: `info`.

mod tools;

use std::io::{BufRead, Write};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use tracing_subscriber::{fmt, EnvFilter};

fn main() -> anyhow::Result<()> {
    // ── 0. Tracing subscriber ─────────────────────────────────────────────
    // Writes structured logs to stderr (never stdout — that's the MCP channel).
    // Format: `2026-02-27T14:00:00Z  INFO cortex_mcp: MCP server starting`.
    // Override with RUST_LOG env var (e.g. RUST_LOG=debug).
    fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .with_target(true)   // shows e.g. [cortex_ast] or [cortex_sync::writer]
        .with_thread_names(true)
        .init();

    // ── 1. cortex-sync daemon ─────────────────────────────────────────────
    // Runs in a dedicated thread with its own multi-thread tokio runtime.
    // Provides:  IDE chat history ingestion, file watchers, axum REST API
    //            (localhost:23517) consumed by cortex-studio & cortex-sync-ext.
    let keep_running = Arc::new(AtomicBool::new(true));
    let sync_handle = {
        let kr = keep_running.clone();
        std::thread::Builder::new()
            .name("cortex-sync".into())
            .spawn(move || {
                tracing::info!(target: "cortex_sync", "cortex-sync daemon thread starting");
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .thread_name("sync-worker")
                    .enable_all()
                    .build()
                    .expect("failed to create tokio runtime for cortex-sync")
                    .block_on(async move {
                        if let Err(e) = cortex_sync::run_daemon(kr).await {
                            tracing::error!(target: "cortex_sync", "daemon exited: {e}");
                        }
                    });
            })
            .expect("failed to spawn cortex-sync thread")
    };

    // ── 2. DB migration: ensure known_projects table exists ───────────────
    // Run once at startup so background scanner and resources/read can safely
    // upsert/query without racing against the first migration.
    if let Ok(pool) = cortex_db::SqlitePool::open_default() {
        let _ = cortex_db::migrate::run_migrations(&pool);
    }

    // ── 3. Background auto-indexing: scan sibling repos and persist to DB ─
    // Pure synchronous I/O — runs in a plain OS thread, never blocks the MCP loop.
    // Results land in `known_projects` (SQLite) so they survive across sessions
    // and are shared with cortex_mesh_track_project / cortex_mesh_refresh_map.
    std::thread::Builder::new()
        .name("cortex-mesh-autodiscovery".into())
        .spawn(move || {
            // Walk the *parent* of cwd to find all sibling projects.
            // e.g. cwd = /repos/cortex-works  →  base = /repos
            let base = std::env::current_dir()
                .ok()
                .and_then(|p| p.parent().map(|pp| pp.to_path_buf()))
                .unwrap_or_else(|| std::path::PathBuf::from("."));

            tracing::info!(
                target: "cortex_mesh",
                base_dir = %base.display(),
                "auto-discovery scan started"
            );

            let args = serde_json::json!({
                "base_dir":  base.to_string_lossy(),
                "max_depth": 3,
            });
            match cortex_mesh::tools::discover::run(&args) {
                Err(e) => tracing::warn!(target: "cortex_mesh", "auto-discovery failed: {e}"),
                Ok(json_str) => {
                    let Ok(pool) = cortex_db::SqlitePool::open_default() else { return };
                    let _ = cortex_db::migrate::run_migrations(&pool);

                    if let Ok(data) = serde_json::from_str::<serde_json::Value>(&json_str) {
                        let count = data["count"].as_u64().unwrap_or(0);
                        if let Some(projects) = data["projects"].as_array() {
                            for proj in projects {
                                let path = proj["path"].as_str().unwrap_or("");
                                let name = proj["project_name"].as_str().unwrap_or("");
                                if !path.is_empty() {
                                    let _ = cortex_db::project_store::upsert(&pool, path, name, false);
                                }
                            }
                        }
                        tracing::info!(
                            target: "cortex_mesh",
                            count,
                            "auto-discovery complete — project map persisted to DB"
                        );
                    }
                }
            }
        })
        .expect("failed to spawn cortex-mesh-autodiscovery thread");

    // ── 4. cortex-ast state (stateful: tracks workspace root) ─────────────
    let mut ast_state = cortexast::server::ServerState::default();

    tracing::info!("cortex-mcp v{} ready — stdin MCP loop started", env!("CARGO_PKG_VERSION"));
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());

    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }

        let msg: serde_json::Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue,
        };

        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let id = msg.get("id").cloned().unwrap_or(serde_json::Value::Null);
        let params = msg
            .get("params")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));

        let response = match method {
            // ── initialize ─────────────────────────────────────────────────
            "initialize" => {
                // Let cortex-ast capture the workspace root from LSP params.
                ast_state.capture_init_root(&params);
                serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": "2024-11-05",
                        "capabilities": {
                            "tools": {},
                            "resources": { "subscribe": false, "listChanged": false }
                        },
                        "serverInfo": {
                            "name":    "cortex-mcp",
                            "version": env!("CARGO_PKG_VERSION")
                        }
                    }
                })
            }

            // ── tools/list ─────────────────────────────────────────────────
            // Merge: cortex-ast (11 tools) + cortex-act (11) + cortex-mesh (2)
            "tools/list" => {
                let all = tools::all_schemas(&ast_state);
                serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "tools": all }
                })
            }

            // ── tools/call ─────────────────────────────────────────────────
            "tools/call" => {
                let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("?");
                tracing::debug!(tool = name, "tools/call");
                tools::dispatch(&mut ast_state, id, &params)
            }

            // ── housekeeping ───────────────────────────────────────────────
            "notifications/initialized" | "notifications/cancelled" => continue,

            "ping" => serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": {} }),

            "resources/list" => serde_json::json!({
                "jsonrpc": "2.0", "id": id,
                "result": {
                    "resources": [{
                        "uri":         "cortex://mesh/project_map",
                        "name":        "Cortex Mesh Project Map",
                        "mimeType":    "application/json",
                        "description": "A real-time map of all sibling repositories/projects available in the current workspace. Use this to know which projects you can target with cortex_mesh_remote_shell or cortex_mesh_remote_tool_call."
                    }]
                }
            }),

            "resources/read" => {
                let uri = params
                    .get("uri")
                    .and_then(|u| u.as_str())
                    .unwrap_or("");

                if uri == "cortex://mesh/project_map" {
                    // Query the persistent DB for both auto-discovered and
                    // manually-tracked projects (hybrid map).
                    let content = cortex_db::SqlitePool::open_default()
                        .ok()
                        .and_then(|pool| {
                            let _ = cortex_db::migrate::run_migrations(&pool);
                            cortex_db::project_store::list_all(&pool).ok()
                        })
                        .and_then(|v| serde_json::to_string_pretty(&v).ok())
                        .unwrap_or_else(|| {
                            // DB not ready yet (first launch, scan still running) —
                            // fall back to an inline synchronous discover so we never
                            // return an empty response.
                            tracing::debug!(target: "cortex_mesh", "DB not ready — inline fallback discover");
                            let base = std::env::current_dir()
                                .ok()
                                .and_then(|p| p.parent().map(|pp| pp.to_path_buf()))
                                .unwrap_or_else(|| std::path::PathBuf::from("."));
                            let args = serde_json::json!({
                                "base_dir":  base.to_string_lossy(),
                                "max_depth": 3,
                            });
                            cortex_mesh::tools::discover::run(&args)
                                .unwrap_or_else(|e| format!(r#"{{"error": "{e}"}}"#))
                        });

                    serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "contents": [{
                                "uri":      "cortex://mesh/project_map",
                                "mimeType": "application/json",
                                "text":     content
                            }]
                        }
                    })
                } else {
                    serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32602, "message": format!("Unknown resource URI: {uri}") }
                    })
                }
            },
            "prompts/list" => serde_json::json!({
                "jsonrpc": "2.0", "id": id,
                "result": { "prompts": [] }
            }),

            _ => {
                tracing::warn!(method = method, "unknown MCP method");
                serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32601,
                    "message": format!("Method not found: {method}")
                }
            })}
        };

        let mut s = serde_json::to_string(&response)?;
        s.push('\n');
        out.write_all(s.as_bytes())?;
        out.flush()?;
    }

    // Signal sync daemon to stop when stdin closes (IDE disconnected).
    keep_running.store(false, Ordering::Relaxed);
    tracing::info!("stdin closed — waiting for cortex-sync to flush WAL and exit…");
    // Joining ensures in-progress SQLite writes complete before the process exits.
    // Without this, a DuckDB / SQLite WAL flush in progress could be interrupted.
    sync_handle.join().ok();
    Ok(())
}
