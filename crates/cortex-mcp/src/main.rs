//! # cortex-mcp — Unified MCP Gateway
//!
//! Single `stdio` JSON-RPC 2.0 server that exposes every Cortex-Works tool
//! through one process.
//!
//! ## Runtime design (avoiding the async trap)
//!
//! | Thread / Static   | Role                                                         |
//! |-------------------|--------------------------------------------------------------|
//! | **main**          | Synchronous `std::io` readline MCP loop.                     |
//! | **GLOBAL_RUNTIME**| Shared multi-thread tokio runtime for per-tool async bridges.|
//! | **sync thread**   | Dedicated tokio runtime for `cortex_sync` daemon.            |
//! | **fleet thread**  | Dedicated tokio runtime for fleet WebSocket + REST server.   |
//!
//! The MCP loop itself is **fully synchronous** (`std::io::BufRead`) — no
//! tokio context on the main thread.  Per-tool async bridges (swarm HTTP,
//! vector-memory LanceDB + model2vec) use `GLOBAL_RUNTIME.block_on(...)`,
//! a single shared runtime that amortises thread-pool startup cost across
//! all tool calls instead of allocating a new runtime per invocation.
//!
//! The cortex-sync and fleet runtimes are **intentionally separate**: they
//! are long-running services that must not contend with tool-call traffic.
//!
//! ## Highlander Pattern (Leader Election)
//! Only **one** `cortex-mcp` instance hosts the live `cortex-sync` daemon
//! (the "Leader").  Every subsequent IDE window that starts a new instance
//! detects the leader via a lightweight TCP probe to `127.0.0.1:47474` and
//! immediately enters **thin-client mode** — it skips spawning the daemon
//! entirely and goes straight to the MCP stdin loop.  This means 5 open IDE
//! windows cost no more OS resources than 1.
//!
//! ## Logging
//! All crates emit structured logs via the `tracing` façade.  cortex-mcp owns
//! the single global subscriber (tracing-subscriber fmt → stderr).
//! Control verbosity with `RUST_LOG=cortex_mcp=info,cortex_ast=warn` etc.
//! Default level: `info`.

mod config;
mod events;
mod fleet;
mod memory;
mod swarm;
mod tools;

use std::io::{BufRead, Write};
use std::process::{Command, Stdio};
use std::sync::{
    Arc,
    LazyLock,
    atomic::{AtomicBool, Ordering},
};

use tracing_subscriber::{
    EnvFilter, fmt,
    fmt::format::FmtSpan,
};

/// Shared multi-thread Tokio runtime for all per-tool-call async bridging.
///
/// Intentionally separate from the dedicated runtimes owned by:
/// - the `cortex-sync` daemon thread (long-running file watchers + axum API)
/// - the fleet-commander thread (long-running WebSocket + REST server)
///
/// Those services need isolation guarantees. `GLOBAL_RUNTIME` is for
/// short-lived, latency-sensitive operations like swarm delegation and
/// vector-memory queries — amortising runtime initialisation across all calls.
pub static GLOBAL_RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .thread_name("cortex-mcp-rt")
        .enable_all()
        .build()
        .expect("Failed to initialize global cortex-mcp tokio runtime")
});

fn init_tracing() {
    let default_filter = if cfg!(debug_assertions) {
        "info,lance=warn,datafusion=warn"
    } else {
        "warn,lance=error,datafusion=error"
    };

    let _ = fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new(default_filter)),
        )
        .with_writer(std::io::stderr)
        .with_target(true)
        .with_thread_ids(true)
        .with_thread_names(true)
        .with_span_events(FmtSpan::NEW | FmtSpan::CLOSE)
        .try_init();
}

fn main() -> anyhow::Result<()> {
    init_tracing();

    if std::env::var("CORTEX_WORKER_MODE").ok().as_deref() != Some("1") {
        return run_supervisor_loop();
    }

    run_worker_stdio_server()
}

fn run_supervisor_loop() -> anyhow::Result<()> {
    loop {
        let exe = std::env::current_exe()?;
        let mut child = Command::new(exe)
            .env("CORTEX_WORKER_MODE", "1")
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .spawn()?;

        let status = child.wait()?;
        let code = status.code().unwrap_or(1);

        if code == 42 {
            tracing::info!(target: "cortex_mcp", "Hot-reload requested, restarting worker");
            continue;
        }

        std::process::exit(code);
    }
}

fn run_worker_stdio_server() -> anyhow::Result<()> {
    // ── 1. Highlander check — is a sync daemon already running? ──────────
    // Probe port 47474 with a non-blocking TCP connect (timeout 200 ms).
    // • Port OPEN  → another IDE window is already the "Leader". This instance
    //   is a thin client: skip spawning the daemon entirely.
    // • Port CLOSED → this instance becomes the Leader and spawns the daemon.
    let daemon_already_running = std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], cortex_sync::api::DASHBOARD_PORT)),
        std::time::Duration::from_millis(200),
    )
    .is_ok();

    let keep_running = Arc::new(AtomicBool::new(true));
    // ── 2. Fleet Commander — accept inbound WebSocket connections from
    //        remote cortex-remote nodes running in --connect mode.
    //
    // Runs in its own thread + dedicated tokio runtime so it never shares
    // the MCP thread's synchronous context.  Failure to bind is non-fatal:
    // we log and continue — the node registry simply stays empty.

    // ── 2a. cortex-db gRPC Storage Microservice ───────────────────────────
    // Starts the CortexStorage server on [::1]:47477.
    // This server is the single owner of:
    //   • the LanceDB `cortex_agent_memory` connection
    //   • the potion-base-8M (256-dim) and potion-retrieval-32M (512-dim) models
    //
    // Only the first process to bind wins the port. Subsequent thin-client
    // instances connect as gRPC clients to this Leader's server — same
    // cost model as the Highlander pattern used for cortex-sync.
    //
    // Phase 52: shutdown signal ensures port 47477 is freed when stdin closes.
    let (grpc_shutdown_tx, grpc_shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    GLOBAL_RUNTIME.spawn(async move {
        let addr = cortex_db::grpc_server::GRPC_ADDR
            .parse()
            .expect("invalid gRPC addr");
        if let Err(e) = cortex_db::grpc_server::start_server(addr, grpc_shutdown_rx).await {
            // Port already bound by another cortex-mcp leader — thin client mode.
            tracing::info!(
                target: "cortex_db",
                error = %e,
                "gRPC storage server not started (another leader may hold the port)"
            );
        }
    });

    wait_for_grpc_storage_ready();

    // ── 2b. cortex-sync daemon (Leader mode only) ─────────────────────────
    // Runs in a dedicated thread with its own multi-thread tokio runtime.
    // Provides:  IDE chat history ingestion, file watchers, axum REST API
    //            (localhost:47474) consumed by cortex-studio & cortex-sync-ext.
    let sync_handle: Option<std::thread::JoinHandle<()>> = if daemon_already_running {
        tracing::info!(
            target: "cortex_sync",
            port = cortex_sync::api::DASHBOARD_PORT,
            "Global cortex-sync daemon already running — acting as thin client (Highlander)"
        );
        None
    } else {
        let kr = keep_running.clone();
        Some(
            std::thread::Builder::new()
                .name("cortex-sync".into())
                .spawn(move || {
                    tracing::info!(target: "cortex_sync", "cortex-sync daemon thread starting (Leader)");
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
                .expect("failed to spawn cortex-sync thread"),
        )
    };

    // ── Phase 47: Initialise GLOBAL_MEMORY (gRPC client) before the MCP loop ─
    // The channel uses lazy connect — no TCP until the first actual RPC call.
    // By then the gRPC server above will be bound (startup takes ~100-500 ms
    // for model loading; first MCP tool call arrives well after that).
    let _ = memory::memory();
    std::thread::Builder::new()
        .name("cortex-fleet".into())
        .spawn(move || {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("fleet-worker")
                .enable_all()
                .build()
                .expect("failed to create tokio runtime for fleet server")
                .block_on(async {
                    // Phase 32: start the watchdog before accepting connections
                    // so the timer baseline is established on day 0.
                    fleet::spawn_health_watchdog();
                    // Phase 34: initialize the distributed cron scheduler so
                    // that schedule_task registrations can be dispatched.
                    fleet::init_scheduler();
                    tokio::spawn(async {
                        if let Err(e) = fleet::run_fleet_server().await {
                            tracing::error!(target: "cortex_fleet", "fleet server exited: {e}");
                        }
                    });
                    std::future::pending::<()>().await;
                });
        })
        .expect("failed to spawn cortex-fleet thread");

    // ── 2c. Wire cortex_fs_manage → cortex-sync tombstone/re-index bridge ──────
    // The callbacks are registered here (once) and invoked from the synchronous
    // MCP main thread later.  They call `blocking_send` on the global indexer
    // TX that cortex-sync sets inside `spawn_indexer` — safe from non-async
    // context.  If the daemon is a thin client (not the Leader) the TX will
    // simply be None and the callbacks are silent no-ops.
    cortex_act::set_tombstone_callback(std::sync::Arc::new(|project_path, file_path| {
        if let Some(tx) = cortex_sync::indexer::GLOBAL_INDEXER_TX.get() {
            let event = cortex_sync::indexer::IndexEvent::FileDeleted {
                project_path,
                file_path,
            };
            if let Err(e) = tx.blocking_send(event) {
                tracing::warn!(target: "cortex_fs_manage", "tombstone send failed: {e}");
            }
        }
    }));
    cortex_act::set_index_modified_callback(std::sync::Arc::new(|project_path, file_path| {
        if let Some(tx) = cortex_sync::indexer::GLOBAL_INDEXER_TX.get() {
            let event = cortex_sync::indexer::IndexEvent::FileModified {
                project_path,
                file_path,
            };
            if let Err(e) = tx.blocking_send(event) {
                tracing::warn!(target: "cortex_fs_manage", "index-modified send failed: {e}");
            }
        }
    }));

    // ── 3. Background auto-indexing: scan sibling repos and persist to DB ─
    // Pure synchronous I/O — runs in a plain OS thread, never blocks the MCP loop.
    // Results land in `known_projects` (SQLite) so they survive across sessions
    // and are shared with cortex_mesh_manage_map actions (track / refresh).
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
                    let Ok(pool) = cortex_db::LanceDb::open_default_sync() else {
                        return;
                    };

                    if let Ok(data) = serde_json::from_str::<serde_json::Value>(&json_str) {
                        let count = data["count"].as_u64().unwrap_or(0);
                        if let Some(projects) = data["projects"].as_array() {
                            for proj in projects {
                                let path = proj["path"].as_str().unwrap_or("");
                                let name = proj["project_name"].as_str().unwrap_or("");
                                if !path.is_empty() {
                                    let _ =
                                        cortex_db::project_store::upsert(&pool, path, name, false);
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

    tracing::info!(
        "cortex-mcp v{} ready — stdin MCP loop started",
        env!("CARGO_PKG_VERSION")
    );

    // ── 5. Delayed boot notifier (Ping-Pong Delay protocol) ──────────────
    // When this process is restarted by the supervisor after a hot-reload, the
    // IDE's MCP client is "deaf" to notifications emitted immediately on boot.
    // We use an mpsc channel to decouple the signal (notifications/initialized)
    // from the emission (notifications/tools/list_changed).
    //
    // IMPORTANT: We do NOT use `stdout.lock()` for the main write loop.
    // Using `BufWriter<StdoutLock>` holds the stdout mutex for the entire loop
    // duration, blocking the background thread from writing.  Instead we wrap
    // `std::io::stdout()` (BufWriter<Stdout>) so each flush() call acquires and
    // immediately releases the mutex — safe to share with the notifier thread.
    let (boot_tx, boot_rx) = std::sync::mpsc::channel::<()>();
    std::thread::Builder::new()
        .name("boot-notifier".into())
        .spawn(move || {
            // Block until notifications/initialized arrives and we signal.
            if boot_rx.recv().is_err() {
                return; // main loop exited before we got initialised
            }

            use std::io::Write;

            // Step A: ping — forces the IDE's message-processing layer awake.
            let ping = serde_json::json!({
                "jsonrpc": "2.0",
                "method": "notifications/message",
                "params": {
                    "level": "info",
                    "logger": "cortex-mcp",
                    "data": "Cortex MCP Server restarted. Initialising tools and proxy…"
                }
            });
            let mut ping_s = serde_json::to_string(&ping).unwrap_or_default();
            ping_s.push('\n');
            let _ = std::io::stdout().write_all(ping_s.as_bytes());
            let _ = std::io::stdout().flush();

            // Step B: sleep to allow IDE client state machine to fully settle.
            std::thread::sleep(std::time::Duration::from_millis(2000));

            // Step C: notify that cortex-sync is the LLM settings source-of-truth.
            let sync_notif = serde_json::json!({
                "jsonrpc": "2.0",
                "method": "notifications/message",
                "params": {
                    "level": "info",
                    "logger": "cortex-mcp",
                    "data": "✓ cortex-sync ready → http://127.0.0.1:47474  |  Configure inference via GET/POST /api/inference/settings"
                }
            });
            let mut proxy_s = serde_json::to_string(&sync_notif).unwrap_or_default();
            proxy_s.push('\n');
            let _ = std::io::stdout().write_all(proxy_s.as_bytes());
            let _ = std::io::stdout().flush();

            // Step D: emit the actual cache-bust notification.
            let notif = serde_json::json!({
                "jsonrpc": "2.0",
                "method": "notifications/tools/list_changed"
            });
            let mut notif_s = serde_json::to_string(&notif).unwrap_or_default();
            notif_s.push('\n');
            let _ = std::io::stdout().write_all(notif_s.as_bytes());
            let _ = std::io::stdout().flush();

            tracing::info!("boot-notifier: cortex-sync ready, emitted notifications/tools/list_changed");
        })
        .expect("failed to spawn boot-notifier thread");

    // Note: cortex-proxy has been removed. LLM inference is now routed through
    // external providers (Ollama, LM Studio, OpenAI) configured via
    // POST http://127.0.0.1:47474/api/inference/settings  (managed by cortex-sync).

    let stdin = std::io::stdin();
    // Use BufWriter<Stdout> (NOT StdoutLock) so the stdout mutex is released
    // between flushes, letting the boot-notifier thread write independently.
    let mut out = std::io::BufWriter::new(std::io::stdout());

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

        // ── cortex_mcp_hot_reload: Seamless Rebirth step 1 ───────────────────
        // Write the success response first so the agent gets acknowledgement,
        // then flush, then let hot_reload::run() spawn the exit(42) thread.
        // The supervisor will restart the worker; the new binary will auto-emit
        // notifications/tools/list_changed when it receives notifications/initialized.
        if method == "tools/call"
            && params
                .get("name")
                .and_then(|n| n.as_str())
                .map(|n| n == "cortex_mcp_hot_reload")
                .unwrap_or(false)
        {
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            let msg_text = cortex_act::act::hot_reload::run(&args)
                .unwrap_or_else(|e| format!("hot_reload error: {e}"));
            let tool_resp = serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{"type": "text", "text": msg_text}],
                    "isError": false
                }
            });
            let mut s = serde_json::to_string(&tool_resp)?;
            s.push('\n');
            out.write_all(s.as_bytes())?;
            out.flush()?;
            // hot_reload::run() already spawned the exit(42) thread; loop will
            // terminate when the process exits ~500ms from now.
            continue;
        }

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
                            "tools": { "listChanged": true },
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
            // Seamless Rebirth step 3: signal the boot-notifier thread.
            // The thread will emit a ping, sleep 2 s, then emit
            // notifications/tools/list_changed — decoupled from the boot
            // phase so the IDE client is fully awake when it arrives.
            "notifications/initialized" => {
                boot_tx.send(()).ok();
                tracing::info!("boot: signalled boot-notifier (list_changed in ~2 s)");
                continue;
            }
            "notifications/cancelled" => continue,

            "ping" => serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": {} }),

            "resources/list" => serde_json::json!({
                "jsonrpc": "2.0", "id": id,
                "result": {
                    "resources": [
                        {
                            "uri":         "cortex://mesh/project_map",
                            "name":        "Cortex Mesh Project Map",
                            "mimeType":    "application/json",
                            "description": "A real-time map of all sibling repositories/projects available in the current workspace. Use this to know which projects you can target with cortex_act_shell_exec (with cwd) or cortex_mesh_remote_tool_call."
                        },
                        {
                            "uri":         "cortex://memory/recent",
                            "name":        "Recent Cortex Memory",
                            "mimeType":    "text/markdown",
                            "description": "The 8 most-recent entries saved to the Cortex memory ledger — automatically populated at startup. READ THIS FIRST so you know what was recently worked on before asking a user to clarify context."
                        },
                        {
                            "uri":         "cortex://rules/active",
                            "name":        "Active Agent Rules",
                            "mimeType":    "text/markdown",
                            "description": "All learnt rules persisted via cortex_learn_rule. MANDATORY READ at session start alongside memory/recent — these are hard constraints the agent must follow."
                        }
                    ]
                }
            }),

            "resources/read" => {
                let uri = params.get("uri").and_then(|u| u.as_str()).unwrap_or("");

                if uri == "cortex://mesh/project_map" {
                    // Query the persistent DB for both auto-discovered and
                    // manually-tracked projects (hybrid map).
                    let content = cortex_db::LanceDb::open_default_sync()
                        .ok()
                        .and_then(|pool| {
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
                } else if uri == "cortex://memory/recent" {
                    let content = cortex_db::LanceDb::open_default_sync()
                        .ok()
                        .and_then(|pool| cortex_db::memory_store::load_recent(&pool, 8).ok())
                        .map(|entries| {
                            if entries.is_empty() {
                                return "*No memory entries found yet. \
                                        The ledger will populate as you work.*"
                                    .to_string();
                            }
                            let mut md = String::from(
                                                                "# Recent Cortex Memory\n\
                                                                 > Auto-injected at session start. \
                                                                     Use `cortex_memory_manager` with action=`semantic_search` for semantic search.\n\n",
                            );
                            for (i, e) in entries.iter().enumerate() {
                                md.push_str(&format!(
                                    "## Entry {} — {}\n\
                                     **Project:** `{}`  \n\
                                     **Intent:** {}  \n\
                                     **Decision:** {}  \n\
                                     **Tags:** {}  \n\n\
                                     ---\n\n",
                                    i + 1,
                                    e.ts,
                                    e.project_path,
                                    e.intent,
                                    e.decision,
                                    e.tags.join(", "),
                                ));
                            }
                            md
                        })
                        .unwrap_or_else(|| {
                            "*Cortex memory ledger unavailable (DB not yet initialised).*"
                                .to_string()
                        });

                    serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "contents": [{
                                "uri":      "cortex://memory/recent",
                                "mimeType": "text/markdown",
                                "text":     content
                            }]
                        }
                    })
                } else if uri.starts_with("cortex://rules/active") {
                    // Optional project scope: URI query param `?project=/abs/path`
                    // or `params.project_path`.  Falls back to cwd.
                    let project_scope: String = uri
                        .find('?')
                        .and_then(|i| {
                            uri[i + 1..].split('&').find_map(|kv| {
                                let mut parts = kv.splitn(2, '=');
                                let k = parts.next()?;
                                let v = parts.next()?;
                                if k == "project" {
                                    Some(v.to_string())
                                } else {
                                    None
                                }
                            })
                        })
                        .or_else(|| {
                            params
                                .get("project_path")
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_string())
                        })
                        .unwrap_or_else(|| {
                            std::env::current_dir()
                                .map(|p| p.to_string_lossy().into_owned())
                                .unwrap_or_default()
                        });

                    let scopes: Vec<&str> = vec!["global", project_scope.as_str()];

                    // Strict DB-only load. If DB fails, return explicit system error text.
                    let mut loaded_from_db = false;
                    let content = match cortex_db::LanceDb::open_default_sync()
                        .ok()
                        .and_then(|pool| {
                            cortex_db::rules_store::list_rules_for_scopes(&pool, &scopes).ok()
                        })
                    {
                        Some(rules) => {
                            loaded_from_db = true;
                            format_rules_markdown(&rules, &project_scope)
                        }
                        None => "*System Error: Active rules not found in DB. Please configure them in Cortex Studio before proceeding.*".to_string(),
                    };
                    if loaded_from_db {
                        tools::mark_rules_read();
                    }

                    serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "contents": [{
                                "uri":      "cortex://rules/active",
                                "mimeType": "text/markdown",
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
            }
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
                })
            }
        };

        let mut s = serde_json::to_string(&response)?;
        s.push('\n');
        out.write_all(s.as_bytes())?;
        out.flush()?;
    }

    // Signal sync daemon to stop when stdin closes (IDE disconnected).
    // Thin-client instances skip this — there is no daemon to stop.
    keep_running.store(false, Ordering::Relaxed);

    // Phase 52: signal gRPC server to shut down gracefully and free port 47477.
    // Works for both the Leader (server running) and thin-client instances
    // (server never started; the send is a harmless no-op in that case).
    grpc_shutdown_tx.send(()).ok();

    if let Some(handle) = sync_handle {
        tracing::info!("stdin closed — waiting for cortex-sync to flush WAL and exit…");
        // Joining ensures in-progress SQLite writes complete before the process exits.
        // Without this, a DuckDB / SQLite WAL flush in progress could be interrupted.
        handle.join().ok();
    } else {
        tracing::info!("stdin closed — thin-client exiting (daemon owned by another instance).");
    }
    Ok(())
}

fn wait_for_grpc_storage_ready() {
    const READY_TIMEOUT_SECS: u64 = 180;
    const READY_POLL_MS: u64 = 200;

    let addr: std::net::SocketAddr = cortex_db::grpc_server::GRPC_ADDR
        .parse()
        .expect("invalid gRPC readiness addr");

    tracing::info!(
        target: "cortex_db",
        addr = %addr,
        timeout_secs = READY_TIMEOUT_SECS,
        "waiting for gRPC storage service warmup"
    );

    for attempt in 0..((READY_TIMEOUT_SECS * 1000) / READY_POLL_MS) {
        if std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(200)).is_ok() {
            if attempt > 0 {
                tracing::info!(
                    target: "cortex_db",
                    attempts = attempt + 1,
                    "gRPC storage service is ready"
                );
            }
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(READY_POLL_MS));
    }

    tracing::warn!(
        target: "cortex_db",
        timeout_secs = READY_TIMEOUT_SECS,
        "gRPC storage service did not become ready before startup timeout; continuing"
    );
}

// ─── Helpers ──────────────────────────────────────────────────────────────────

/// Render rules as dense Markdown, grouped by scope (global first, then project).
fn format_rules_markdown(
    rules: &[cortex_db::rules_store::AgentRule],
    project_scope: &str,
) -> String {
    if rules.is_empty() {
        return format!(
            "*No learnt rules for `global` or `{project_scope}`. \
             Use `cortex_learn_rule` to add constraints.*"
        );
    }

    let mut md = String::from(
        "# Active Agent Rules\n\
         > Injected at session start. Every rule is a hard constraint — ignore at your peril.\n\n",
    );

    // Global section
    let global: Vec<_> = rules.iter().filter(|r| r.scope == "global").collect();
    if !global.is_empty() {
        md.push_str("## [GLOBAL]\n");
        for r in &global {
            md.push_str(&format!("- `[GLOBAL]` {}\n", r.rule));
        }
        md.push('\n');
    }

    // Project-specific section
    let project: Vec<_> = rules.iter().filter(|r| r.scope != "global").collect();
    if !project.is_empty() {
        md.push_str(&format!("## [PROJECT: {}]\n", project_scope));
        for r in &project {
            md.push_str(&format!("- `[{}]` {}\n", r.scope, r.rule));
        }
        md.push('\n');
    }

    md
}
