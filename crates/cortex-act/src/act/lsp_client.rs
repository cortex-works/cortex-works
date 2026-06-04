//! cortex_lsp — minimal LSP client that bridges tree-sitter (syntax/structure)
//! with a live Language Server (type inference, full Go-To-Definition).
//!
//! ## Architecture
//!
//! Each language gets **one persistent LSP session per workspace root** stored
//! in a global `OnceLock<Mutex<SessionPool>>`.  Sessions are lazy-initialised
//! on first use and kept alive for the process lifetime.  A background reader
//! thread drains stdout so the main thread never blocks; responses are routed
//! back via a `std::sync::mpsc` channel with a configurable timeout.
//!
//! ## Supported languages / servers
//! | Language       | Server binary (must be in $PATH)               |
//! |----------------|------------------------------------------------|
//! | Rust           | `rust-analyzer`                                |
//! | Python         | `pyright-langserver --stdio`                   |
//! | TypeScript/TSX | `typescript-language-server --stdio`           |
//! | JavaScript/JSX | `typescript-language-server --stdio`           |
//! | Go             | `gopls serve`                                  |
//!
//! ## Tools
//! * `cortex_lsp_hover`    — hover info (type, doc-comment) at a position.
//! * `cortex_lsp_goto_def` — jump-to-definition location(s).
//!
//! Both tools accept:
//! ```json
//! { "file": "/abs/path/to/file.rs", "line": 42, "character": 10 }
//! ```
//! (`line` and `character` are **0-based** to match the LSP spec.)

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

// ─────────────────────────────────────────────────────────────────────────────
// Session
// ─────────────────────────────────────────────────────────────────────────────

struct LspSession {
    /// Underlying OS process — kept alive for the session lifetime.
    child: Child,
    /// Synchronous stdin writer (called from MCP main thread).
    stdin: ChildStdin,
    /// Responses forwarded from the background reader thread.
    resp_rx: mpsc::Receiver<Value>,
    /// Monotonically-increasing request id counter.
    next_id: i64,
    /// Files we have already sent `textDocument/didOpen` for (avoids re-opens).
    opened: std::collections::HashSet<String>,
}

impl LspSession {
    /// Spawn the LSP server process and run the LSP initialise handshake.
    fn start(exe: &str, args: &[&str], workspace_root: &str) -> Result<Self> {
        let mut child = Command::new(exe)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()) // suppress server debug noise
            .spawn()
            .with_context(|| {
                format!(
                    "Failed to spawn '{}'. Make sure it is installed and in $PATH.",
                    exe
                )
            })?;

        let stdin = child.stdin.take().expect("stdin pipe missing");
        let stdout = child.stdout.take().expect("stdout pipe missing");

        // ── Background reader thread ──────────────────────────────────────
        // Reads LSP frames from stdout and forwards *response* messages
        // (those with an "id" field) on a channel.  Notifications (no "id")
        // are silently dropped — we don't need diagnostics or progress pings.
        let (resp_tx, resp_rx) = mpsc::channel::<Value>();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                // ── Parse Content-Length header ───────────────────────────
                let mut content_len: usize = 0;
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => return, // EOF / broken pipe
                        Ok(_) => {}
                    }
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        break; // blank line = end of headers
                    }
                    if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
                        if let Ok(n) = rest.trim().parse::<usize>() {
                            content_len = n;
                        }
                    }
                }
                if content_len == 0 {
                    continue;
                }

                // ── Read body ─────────────────────────────────────────────
                let mut body = vec![0u8; content_len];
                if reader.read_exact(&mut body).is_err() {
                    return;
                }

                // ── Dispatch: only forward requests with an id ─────────────
                if let Ok(val) = serde_json::from_slice::<Value>(&body) {
                    if val.get("id").is_some() && resp_tx.send(val).is_err() {
                        return; // receiver dropped — session dying
                    }
                }
            }
        });

        let mut sess = LspSession {
            child,
            stdin,
            resp_rx,
            next_id: 1,
            opened: std::collections::HashSet::new(),
        };

        tracing::debug!(
            "[lsp_client] sending initialize to {} (root={})",
            exe,
            workspace_root
        );
        sess.initialize(workspace_root)?;
        tracing::info!("[lsp_client] {} session ready for {}", exe, workspace_root);
        Ok(sess)
    }

    // ── Low-level send / recv ─────────────────────────────────────────────────

    fn send_raw(&mut self, msg: &Value) -> Result<()> {
        let body = serde_json::to_string(msg)?;
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        self.stdin.write_all(header.as_bytes())?;
        self.stdin.write_all(body.as_bytes())?;
        self.stdin.flush()?;
        Ok(())
    }

    /// Send a notification (no response expected).
    fn notify(&mut self, method: &str, params: Value) -> Result<()> {
        self.send_raw(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
    }

    /// Send a request and wait up to `timeout_secs` for the matching response.
    fn request(&mut self, method: &str, params: Value, timeout_secs: u64) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;

        self.send_raw(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))?;

        let deadline = std::time::Instant::now() + Duration::from_secs(timeout_secs);
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                bail!("LSP '{}' request timed out after {}s", method, timeout_secs);
            }
            match self.resp_rx.recv_timeout(remaining) {
                Ok(val) => {
                    if val.get("id") == Some(&json!(id)) {
                        return Ok(val);
                    }
                    // Different id (shouldn't happen, but discard gracefully)
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    bail!("LSP '{}' request timed out after {}s", method, timeout_secs);
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    bail!("LSP server process exited unexpectedly during '{}'", method);
                }
            }
        }
    }

    // ── LSP handshake ─────────────────────────────────────────────────────────

    fn initialize(&mut self, workspace_root: &str) -> Result<()> {
        let root_uri = path_to_uri(workspace_root);
        let resp = self.request(
            "initialize",
            json!({
                "processId": std::process::id(),
                "clientInfo": { "name": "cortex-mcp", "version": env!("CARGO_PKG_VERSION") },
                "rootUri": root_uri,
                "workspaceFolders": [{ "uri": root_uri, "name": "workspace" }],
                "capabilities": {
                    "textDocument": {
                        "hover": {
                            "dynamicRegistration": false,
                            "contentFormat": ["markdown", "plaintext"]
                        },
                        "definition": {
                            "dynamicRegistration": false,
                            "linkSupport": false
                        },
                        "synchronization": {
                            "dynamicRegistration": false,
                            "didOpen": true
                        }
                    },
                    "workspace": {
                        "didChangeConfiguration": { "dynamicRegistration": false }
                    }
                }
            }),
            60, // first connect can take a while (rust-analyzer loading)
        )?;

        if let Some(err) = resp.get("error") {
            bail!("LSP initialize failed: {}", err);
        }
        self.notify("initialized", json!({}))?;
        Ok(())
    }

    /// Send `textDocument/didOpen` for `file_uri` if not already done.
    fn ensure_open(&mut self, file_uri: &str, file_path: &str) -> Result<()> {
        if self.opened.contains(file_uri) {
            return Ok(());
        }
        let text = std::fs::read_to_string(file_path)
            .with_context(|| format!("Cannot read '{}'", file_path))?;
        let lang = language_id(file_path);
        self.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": file_uri,
                    "languageId": lang,
                    "version": 1,
                    "text": text
                }
            }),
        )?;
        self.opened.insert(file_uri.to_string());
        Ok(())
    }

    // ── High-level operations ─────────────────────────────────────────────────

    /// Ask the server for hover information at `(line, character)`.
    pub fn hover(&mut self, file: &str, line: u32, character: u32) -> Result<String> {
        let uri = path_to_uri(file);
        self.ensure_open(&uri, file)?;

        let resp = self.request(
            "textDocument/hover",
            json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character }
            }),
            30,
        )?;

        if let Some(err) = resp.get("error") {
            bail!("hover error: {}", err);
        }

        let result = &resp["result"];
        if result.is_null() {
            return Ok("No hover information at this position.".to_string());
        }
        extract_hover_text(result)
    }

    /// Ask the server for the definition location(s) at `(line, character)`.
    pub fn goto_def(&mut self, file: &str, line: u32, character: u32) -> Result<String> {
        let uri = path_to_uri(file);
        self.ensure_open(&uri, file)?;

        let resp = self.request(
            "textDocument/definition",
            json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character }
            }),
            30,
        )?;

        if let Some(err) = resp.get("error") {
            bail!("definition error: {}", err);
        }

        match &resp["result"] {
            Value::Null => Ok("No definition found at this position.".to_string()),
            Value::Object(loc) => format_location(loc),
            Value::Array(arr) if arr.is_empty() => Ok("No definition found.".to_string()),
            Value::Array(arr) => arr
                .iter()
                .filter_map(|v| v.as_object())
                .map(format_location)
                .collect::<Result<Vec<_>>>()
                .map(|v| v.join("\n")),
            other => Ok(other.to_string()),
        }
    }
}

/// Graceful shutdown on drop.
impl Drop for LspSession {
    fn drop(&mut self) {
        let _ = self.notify("shutdown", json!(null));
        let _ = self.notify("exit", json!(null));
        let _ = self.child.kill();
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Session pool
// ─────────────────────────────────────────────────────────────────────────────

static SESSION_POOL: OnceLock<Mutex<HashMap<String, LspSession>>> = OnceLock::new();

fn pool() -> &'static Mutex<HashMap<String, LspSession>> {
    SESSION_POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Get (or lazily create) a session for `lang` at `workspace_root`.
///
/// `key` is `"<lang>:<workspace_root>"`.
fn with_session<F, T>(file: &str, f: F) -> Result<T>
where
    F: FnOnce(&mut LspSession) -> Result<T>,
{
    let lang = detect_language(file);
    let (exe, lsp_args) = lsp_server(lang)?;
    let workspace = workspace_root(file);
    let key = format!("{}:{}", lang, workspace);

    let pool = pool();
    let mut guard = pool
        .lock()
        .map_err(|_| anyhow::anyhow!("session pool mutex poisoned"))?;

    if !guard.contains_key(&key) {
        let sess = LspSession::start(exe, &lsp_args, &workspace)?;
        guard.insert(key.clone(), sess);
    }

    let sess = guard.get_mut(&key).unwrap();
    match f(sess) {
        Ok(v) => Ok(v),
        Err(e) => {
            // Session probably died — remove it so the next call auto-reconnects.
            guard.remove(&key);
            Err(e)
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Public entry points  (called from dispatch.rs)
// ─────────────────────────────────────────────────────────────────────────────

/// `cortex_lsp_hover` — return type + docs at a source position.
pub fn run_hover(args: &Value) -> Result<String> {
    let (file, line, ch) = position_args(args)?;
    with_session(&file, |sess| sess.hover(&file, line, ch))
}

/// `cortex_lsp_goto_def` — return definition file:line:col.
pub fn run_goto_def(args: &Value) -> Result<String> {
    let (file, line, ch) = position_args(args)?;
    with_session(&file, |sess| sess.goto_def(&file, line, ch))
}

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

fn position_args(args: &Value) -> Result<(String, u32, u32)> {
    let file = args
        .get("file")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'file' required (absolute path)"))?
        .to_string();
    let line = args
        .get("line")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| anyhow::anyhow!("'line' required (0-based)"))? as u32;
    let character =
        args.get("character")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| anyhow::anyhow!("'character' required (0-based)"))? as u32;
    Ok((file, line, character))
}

fn detect_language(file: &str) -> &'static str {
    if file.ends_with(".rs") {
        "rust"
    } else if file.ends_with(".py") {
        "python"
    } else if file.ends_with(".ts") || file.ends_with(".tsx") {
        "typescript"
    } else if file.ends_with(".js") || file.ends_with(".jsx") {
        "javascript"
    } else if file.ends_with(".go") {
        "go"
    } else {
        "unknown"
    }
}

fn language_id(file: &str) -> &'static str {
    detect_language(file)
}

fn lsp_server(lang: &str) -> Result<(&'static str, Vec<&'static str>)> {
    match lang {
        "rust" => Ok(("rust-analyzer", vec![])),
        "python" => Ok(("pyright-langserver", vec!["--stdio"])),
        "typescript" => Ok(("typescript-language-server", vec!["--stdio"])),
        "javascript" => Ok(("typescript-language-server", vec!["--stdio"])),
        "go" => Ok(("gopls", vec!["serve"])),
        other => bail!(
            "No LSP server configured for '{}'. \
             Install one of: rust-analyzer | pyright-langserver | \
             typescript-language-server | gopls",
            other
        ),
    }
}

/// Find the workspace root by walking up from `file` looking for common markers.
fn workspace_root(file: &str) -> String {
    let mut dir = std::path::Path::new(file)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."));

    loop {
        if dir.join(".git").exists()
            || dir.join("Cargo.toml").exists()
            || dir.join("package.json").exists()
            || dir.join("pyproject.toml").exists()
            || dir.join("go.mod").exists()
        {
            return dir.to_string_lossy().to_string();
        }
        if !dir.pop() {
            return std::path::Path::new(file)
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| ".".to_string());
        }
    }
}

fn path_to_uri(path: &str) -> String {
    // Percent-encode spaces; on macOS/Linux paths start with '/'
    let path = path.replace(' ', "%20");
    if path.starts_with('/') {
        format!("file://{}", path)
    } else {
        format!("file:///{}", path)
    }
}

fn uri_to_path(uri: &str) -> String {
    let p = uri.strip_prefix("file://").unwrap_or(uri);
    p.replace("%20", " ")
}

fn extract_hover_text(result: &Value) -> Result<String> {
    match result.get("contents") {
        // MarkedString (plain string)
        Some(Value::String(s)) => Ok(s.clone()),
        // MarkupContent or single MarkedString object
        Some(Value::Object(obj)) => Ok(obj
            .get("value")
            .and_then(|v| v.as_str())
            .unwrap_or("(empty hover)")
            .to_string()),
        // Array<MarkedString>
        Some(Value::Array(arr)) => {
            let parts: Vec<String> = arr
                .iter()
                .filter_map(|item| match item {
                    Value::String(s) => Some(s.clone()),
                    Value::Object(o) => o
                        .get("value")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string()),
                    _ => None,
                })
                .collect();
            Ok(parts.join("\n\n"))
        }
        _ => Ok("No hover content.".to_string()),
    }
}

fn format_location(loc: &serde_json::Map<String, Value>) -> Result<String> {
    let uri = loc.get("uri").and_then(|v| v.as_str()).unwrap_or("unknown");
    let path = uri_to_path(uri);

    // LSP positions are 0-based; display as 1-based for humans.
    let start = loc
        .get("range")
        .and_then(|r| r.get("start"))
        .cloned()
        .unwrap_or(json!({}));
    let line = start.get("line").and_then(|v| v.as_u64()).unwrap_or(0) + 1;
    let col = start.get("character").and_then(|v| v.as_u64()).unwrap_or(0);

    Ok(format!("{}:{}:{}", path, line, col))
}
