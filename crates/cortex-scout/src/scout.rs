//! # cortex_scout — Unified Dispatch Interface (The Magnificent 7)
//!
//! This module is the **sole public API surface** that `cortex-mcp` uses.
//! It exposes:
//! * [`TOOL_NAMES`]  — the 7 consolidated tool name strings.
//! * [`tools`]       — full MCP JSON schemas for all 7 tools.
//! * [`dispatch`]    — synchronous entry point that routes `(tool_name, args)` to
//!                     the correct async handler inside a dedicated Tokio runtime.
//!
//! ## Tool Consolidation Map
//!
//! | New unified tool           | Old ShadowCrawl tools                              |
//! |----------------------------|----------------------------------------------------|
//! | `cortex_scout_fetch`       | scrape_url · scrape_batch · extract_structured · fetch_then_extract |
//! | `cortex_scout_web_search`  | search_web · search_structured · non_robot_search  |
//! | `cortex_scout_visual`      | visual_scout                                       |
//! | `cortex_scout_human_auth`  | human_auth_session                                 |
//! | `cortex_scout_proxy`       | proxy_manager                                      |
//! | `cortex_scout_crawl`       | crawl_website                                      |
//! | `cortex_scout_deep_research` | deep_research (multi-hop)                        |
//!
//! *Discarded:* `research_history` / `memory_search` — replaced by
//! `cortex_memory_search` vector mode from `cortex-act` + unified `cortex-db`.

use anyhow::Result;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};

use crate::core::AppState;

// ─────────────────────────────────────────────────────────────────────────────
// Shared state (lazy-init singleton)
// ─────────────────────────────────────────────────────────────────────────────

static SCOUT_STATE: OnceLock<Arc<AppState>> = OnceLock::new();

/// Lazily create (or reuse) the shared AppState.
///
/// Called from inside the tokio runtime created by [`dispatch`].
async fn shared_state() -> Arc<AppState> {
    // OnceLock can only be set once.  When multiple parallel tool calls arrive
    // they all end up using the same Arc — thread-safe and zero-copy after init.
    if let Some(s) = SCOUT_STATE.get() {
        return s.clone();
    }
    let http = reqwest::Client::builder()
        .user_agent(
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) \
             AppleWebKit/537.36 (KHTML, like Gecko) \
             Chrome/123.0.0.0 Safari/537.36",
        )
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .expect("Failed to create reqwest client");
    let state = Arc::new(AppState::new(http));
    let _ = SCOUT_STATE.set(state.clone()); // ignore Err when already set in race
    state
}

// ─────────────────────────────────────────────────────────────────────────────
// Tool name registry
// ─────────────────────────────────────────────────────────────────────────────

pub const TOOL_NAMES: &[&str] = &[
    // ── Stateless research tools (original 7) ────────────────────────────
    "cortex_scout_fetch",
    "cortex_scout_web_search",
    "cortex_scout_visual",
    "cortex_scout_human_auth",
    "cortex_scout_proxy",
    "cortex_scout_crawl",
    "cortex_scout_deep_research",
    // ── Stateful interactive browser tools (Phase 17) ────────────────────
    "scout_browser_navigate",
    "scout_browser_snapshot",
    "scout_browser_action",
    "scout_browser_eval",
    "scout_browser_close",
];

// ─────────────────────────────────────────────────────────────────────────────
// JSON Schema definitions (MCP tools/list)
// ─────────────────────────────────────────────────────────────────────────────

pub fn tools() -> Vec<Value> {
    vec![
        // ── 1. cortex_scout_fetch ─────────────────────────────────────────────
        json!({
            "name": "cortex_scout_fetch",
            "description": "Fetch a URL and return clean text/JSON. Use output_format=clean_json + strict_relevance=true + query for max token savings. Retry with use_proxy=true on 403/429.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url":                      { "type": "string",  "description": "The URL to fetch." },
                    "urls":                     { "type": "array", "items": { "type": "string" }, "description": "Fetch multiple URLs in parallel (batch mode). Provide either `url` (single) or `urls` (batch)." },
                    "use_proxy":                { "type": "boolean", "default": false, "description": "Route request through proxy to avoid IP rate-limiting." },
                    "quality_mode":             { "type": "string",  "enum": ["balanced", "aggressive", "high"], "description": "Scraper quality. Use aggressive for JS-heavy sites." },
                    "output_format":            { "type": "string",  "enum": ["text", "json", "clean_json"], "description": "Output format. 'clean_json' strips boilerplate for max token savings." },
                    "query":                    { "type": "string",  "description": "Optional query for Semantic Shaving — keeps only query-relevant paragraphs." },
                    "strict_relevance":         { "type": "boolean", "default": false, "description": "Enable Semantic Shaving (requires query)." },
                    "relevance_threshold":      { "type": "number",  "default": 0.35, "description": "Cosine similarity threshold [0–1]. Lower = keep more." },
                    "max_chars":                { "type": "integer", "description": "Hard cap on total output payload." },
                    "extract_app_state":        { "type": "boolean", "default": false, "description": "Force-return embedded SPA JSON (Next/Nuxt/Remix)." },
                    "extract_relevant_sections":{ "type": "boolean", "default": false, "description": "Return ONLY the most relevant sections (requires query)." },
                    "section_limit":            { "type": "integer", "default": 5,  "description": "Max sections to keep when extract_relevant_sections=true." },
                    "extraction_schema":        { "type": "object",  "description": "Optional JSON schema — if provided, runs structured data extraction on the page." },
                    "max_concurrent":           { "type": "integer", "default": 3,  "description": "Max concurrent connections (batch mode only)." }
                },
                "required": []
            }
        }),
        // ── 2. cortex_scout_web_search ───────────────────────────────────────
        json!({
            "name": "cortex_scout_web_search",
            "description": "Multi-engine web search (Google/Bing/DDG/Brave). Use output_format=json_summary for structured results with scraped content.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query":           { "type": "string",  "description": "Search query." },
                    "max_results":     { "type": "integer", "default": 10, "description": "Maximum results per engine." },
                    "output_format":   { "type": "string",  "enum": ["url_list", "json_summary"], "default": "url_list", "description": "url_list = plain URLs + snippets; json_summary = structured JSON with scraped content." },
                    "engines":         { "type": "string",  "description": "Comma-separated engine list (google,bing,duckduckgo,brave)." },
                    "language":        { "type": "string",  "description": "Language code (e.g. 'en', 'th')." },
                    "safesearch":      { "type": "integer", "enum": [0, 1, 2], "description": "Safe search level." },
                    "time_range":      { "type": "string",  "description": "Time range: day, week, month, year." },
                    "use_proxy":       { "type": "boolean", "default": false },
                    "snippet_chars":   { "type": "integer", "description": "Characters per result snippet." }
                },
                "required": ["query"]
            }
        }),
        // ── 3. cortex_scout_visual ───────────────────────────────────────────
        json!({
            "name": "cortex_scout_visual",
            "description": "Screenshot a URL and return visual analysis. Use to confirm login forms/CAPTCHAs before calling cortex_scout_human_auth.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url":           { "type": "string",  "description": "URL to screenshot." },
                    "proxy_url":     { "type": "string",  "description": "Optional proxy URL." },
                    "width":         { "type": "integer", "default": 1280 },
                    "height":        { "type": "integer", "default": 800 },
                    "output_format": { "type": "string",  "enum": ["json", "text"], "default": "json" }
                },
                "required": ["url"]
            }
        }),
        // ── 4. cortex_scout_human_auth ───────────────────────────────────────
        json!({
            "name": "cortex_scout_human_auth",
            "description": "Open a real browser for the user to solve CAPTCHA or log in. Call only after cortex_scout_visual confirms an auth wall.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url":                  { "type": "string",  "description": "The URL that is blocking standard bot access." },
                    "instruction_message":  { "type": "string",  "description": "Message displayed inside the browser overlay telling the user what to do." },
                    "keep_open":            { "type": "boolean", "default": false, "description": "Leave the browser window open after content is extracted." },
                    "auto_scroll":          { "type": "boolean", "default": false, "description": "Scroll down to trigger lazy-loaded items." },
                    "challenge_grace_seconds": { "type": "integer", "default": 5 },
                    "human_timeout_seconds": { "type": "integer",  "default": 1200 },
                    "max_chars":            { "type": "integer",   "default": 10000 },
                    "output_format":        { "type": "string",    "enum": ["text", "json"], "default": "json" },
                    "quality_mode":         { "type": "string",    "enum": ["balanced", "aggressive", "high"] },
                    "use_proxy":            { "type": "boolean",   "default": false }
                },
                "required": ["url"]
            }
        }),
        // ── 5. cortex_scout_proxy ────────────────────────────────────────────
        json!({
            "name": "cortex_scout_proxy",
            "description": "Manage proxies (grab/list/switch/test). Call with action=grab immediately when fetch/search returns 403 or 429, then retry with use_proxy=true.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action":           { "type": "string", "enum": ["grab", "list", "status", "switch", "test"], "description": "Proxy operation." },
                    "limit":            { "type": "integer", "minimum": 1 },
                    "proxy_type":       { "type": "string", "enum": ["http", "https", "socks5", "socks4", "sock5", "sock4"] },
                    "random":           { "type": "boolean", "default": false },
                    "append":           { "type": "boolean", "default": false },
                    "clear_ip_txt":     { "type": "boolean", "default": false },
                    "force_new":        { "type": "boolean", "default": false },
                    "proxy_url":        { "type": "string" },
                    "store_ip_txt":     { "type": "boolean", "default": false },
                    "show_proxy_type":  { "type": "boolean", "default": true },
                    "target_url":       { "type": "string" }
                },
                "required": ["action"]
            }
        }),
        // ── 6. cortex_scout_crawl ────────────────────────────────────────────
        json!({
            "name": "cortex_scout_crawl",
            "description": "Crawl a site's link structure to discover sub-pages. Returns found URLs with content. For multi-page documentation sites.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url":                { "type": "string",  "description": "Start URL to crawl." },
                    "max_depth":          { "type": "integer", "default": 3 },
                    "max_pages":          { "type": "integer", "default": 50 },
                    "max_concurrent":     { "type": "integer", "default": 5 },
                    "same_domain_only":   { "type": "boolean", "default": true },
                    "include_patterns":   { "type": "array", "items": { "type": "string" } },
                    "exclude_patterns":   { "type": "array", "items": { "type": "string" } },
                    "max_chars_per_page": { "type": "integer", "default": 5000 },
                    "quality_mode":       { "type": "string",  "enum": ["balanced", "aggressive", "high"] },
                    "use_proxy":          { "type": "boolean", "default": false }
                },
                "required": ["url"]
            }
        }),
        // ── 7. cortex_scout_deep_research ────────────────────────────────────
        json!({
            "name": "cortex_scout_deep_research",
            "description": "Multi-hop search+scrape+summarize pipeline (depth 1-3). LLM synthesis uses centralized inference settings cached in cortex-scout.json.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query":                { "type": "string",  "description": "The research question or topic to investigate." },
                    "depth":                { "type": "integer", "default": 1, "minimum": 1, "maximum": 3, "description": "Number of search+scrape hops." },
                    "max_sources":          { "type": "integer", "default": 10, "maximum": 20, "minimum": 1 },
                    "max_chars_per_source": { "type": "integer", "default": 20000 },
                    "max_concurrent":       { "type": "integer", "default": 3, "maximum": 10, "minimum": 1 },
                    "quality_mode":         { "type": "string",  "enum": ["balanced", "aggressive"] },
                    "relevance_threshold":  { "type": "number",  "default": 0.25, "minimum": 0, "maximum": 1 },
                    "use_proxy":            { "type": "boolean", "default": false }
                },
                "required": ["query"]
            }
        }),
        // ── 8. scout_browser_navigate ─────────────────────────────────────────
        json!({
            "name": "scout_browser_navigate",
            "description": "Open a persistent Chrome/Brave browser (headless, stealth) and navigate to a URL. Waits for network idle. The browser stays alive between calls — use snapshot/action/eval on the same session. Call scout_browser_close when done.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "The URL to navigate to." }
                },
                "required": ["url"]
            }
        }),
        // ── 9. scout_browser_snapshot ─────────────────────────────────────────
        json!({
            "name": "scout_browser_snapshot",
            "description": "Return a compact JSON snapshot of the current page DOM — title, URL, and up to 300 visible interactive elements (links, buttons, inputs) and headings with their CSS selectors. Use this to see what is on screen and which selectors to target with scout_browser_action.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "required": []
            }
        }),
        // ── 10. scout_browser_action ──────────────────────────────────────────
        json!({
            "name": "scout_browser_action",
            "description": "Interact with a DOM element in the active browser session using a CSS selector. Supports click, hover, type (sets input value, React-compatible), and clear. Always call scout_browser_snapshot first to find the correct selector.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action":   { "type": "string", "enum": ["click", "hover", "type", "clear"], "description": "The interaction to perform." },
                    "selector": { "type": "string", "description": "CSS selector for the target element (from scout_browser_snapshot)." },
                    "text":     { "type": "string", "description": "Text to type (required when action=type)." }
                },
                "required": ["action", "selector"]
            }
        }),
        // ── 11. scout_browser_eval ────────────────────────────────────────────
        json!({
            "name": "scout_browser_eval",
            "description": "Execute arbitrary JavaScript in the live page context and return the JSON-serialised result. Ideal for assertions: e.g. \"return document.title;\" or \"return document.querySelector('.price').innerText;\"",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "javascript": { "type": "string", "description": "JS expression or IIFE to evaluate. The return value is JSON-serialised." }
                },
                "required": ["javascript"]
            }
        }),
        // ── 12. scout_browser_close ───────────────────────────────────────────
        json!({
            "name": "scout_browser_close",
            "description": "Gracefully close the persistent browser session and free resources. Call this when you are done with interactive testing to avoid leaving zombie Chromium processes.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "required": []
            }
        }),
    ]
}

// ─────────────────────────────────────────────────────────────────────────────
// Synchronous dispatch (called from cortex-mcp MCP main loop)
// ─────────────────────────────────────────────────────────────────────────────

/// Synchronous entry-point called from the cortex-mcp tool dispatcherer.
///
/// Internally spins up a dedicated Tokio multi-thread runtime so we can drive
/// async Scout tools from the synchronous MCP main thread.
///
/// The runtime is created **once per process** then reused (OnceLock pattern).
pub fn dispatch(tool_name: &str, args: &Value) -> Result<String> {
    let rt = scout_runtime();
    rt.block_on(dispatch_async(tool_name, args))
}

fn scout_runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        let rt = tokio::runtime::Builder::new_multi_thread()
            // ── Cap to 2 workers so scout's RT doesn't compete
            // aggressively with the cortex-sync daemon's own runtime. ──────
            .worker_threads(2)
            .thread_name("cortex-scout-worker")
            .enable_all()
            .build()
            .expect("failed to create cortex-scout tokio runtime");

        // ── Zombie browser cleanup on graceful shutdown ───────────────────
        // Spawn a background task that listens for SIGTERM / Ctrl-C and
        // kills any lingering headless Chromium processes before exiting.
        rt.spawn(async {
            #[cfg(unix)]
            {
                use tokio::signal::unix::{SignalKind, signal};
                match signal(SignalKind::terminate()) {
                    Ok(mut sigterm) => tokio::select! {
                        _ = sigterm.recv() => {}
                        _ = tokio::signal::ctrl_c() => {}
                    },
                    Err(_) => {
                        let _ = tokio::signal::ctrl_c().await;
                    }
                }
            }
            #[cfg(not(unix))]
            {
                let _ = tokio::signal::ctrl_c().await;
            }
            tracing::info!("[scout] shutdown signal — killing zombie browser processes");
            let _ = std::process::Command::new("pkill")
                .args(["-f", "chromium"])
                .status();
            let _ = std::process::Command::new("pkill")
                .args(["-f", "chrome"])
                .status();
        });

        rt
    })
}

async fn dispatch_async(tool_name: &str, args: &Value) -> Result<String> {
    let state = shared_state().await;

    let result = match tool_name {
        "cortex_scout_fetch" => run_fetch(&state, args).await,
        "cortex_scout_web_search" => run_web_search(&state, args).await,
        "cortex_scout_visual" => run_visual(args).await,
        "cortex_scout_human_auth" => run_human_auth(&state, args).await,
        "cortex_scout_proxy" => run_proxy(&state, args).await,
        "cortex_scout_crawl" => run_crawl(&state, args).await,
        "cortex_scout_deep_research" => run_deep_research(&state, args).await,
        // ── Stateful interactive browser tools (Phase 17) ────────────────
        "scout_browser_navigate" => crate::tools::interactive::navigate(args).await,
        "scout_browser_snapshot" => crate::tools::interactive::snapshot(args).await,
        "scout_browser_action"   => crate::tools::interactive::browser_action(args).await,
        "scout_browser_eval"     => crate::tools::interactive::browser_eval(args).await,
        "scout_browser_close"    => crate::tools::interactive::browser_close(args).await,
        other => anyhow::bail!("Unknown scout tool: '{}'", other),
    };

    // ── Step 1: Memory bridge — log research results to cortex_lance ─────────
    // Fire-and-forget: we spawn a task so the log write never blocks the caller.
    // Only the three "data-generating" tools produce research worth memorising.
    if let Ok(ref text) = result {
        let intent = match tool_name {
            "cortex_scout_fetch" => {
                let url_hint = args
                    .get("url")
                    .and_then(|v| v.as_str())
                    .or_else(|| {
                        args.get("urls")
                            .and_then(|v| v.as_array())
                            .and_then(|a| a.first())
                            .and_then(|v| v.as_str())
                    })
                    .unwrap_or("(batch)");
                format!("Web fetch: {}", &url_hint[..url_hint.len().min(120)])
            }
            "cortex_scout_web_search" => {
                let q = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
                format!("Web search: {}", &q[..q.len().min(120)])
            }
            "cortex_scout_deep_research" => {
                let q = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
                format!("Deep research: {}", &q[..q.len().min(120)])
            }
            _ => String::new(), // proxy/visual/crawl/human_auth — not research intent
        };
        if !intent.is_empty() {
            let snippet: String = text.chars().take(300).collect();
            let tool_tag = tool_name.to_string();
            tokio::task::spawn(async move {
                match cortex_db::LanceDb::open_default().await {
                    Ok(db) => {
                        let id = uuid::Uuid::new_v4().to_string();
                        let ts = chrono::Utc::now().to_rfc3339();
                        let payload = serde_json::json!({
                            "intent":     intent,
                            "decision":   snippet,
                            "source_ide": "cortex-scout",
                            "tags":       ["scout", tool_tag],
                        })
                        .to_string();
                        if let Err(e) = cortex_db::memory_store::insert_raw(
                            &db, &id, "scout", "global", &ts, &payload,
                        ) {
                            tracing::warn!("[scout] memory log failed (non-fatal): {e}");
                        }
                    }
                    Err(e) => {
                        tracing::warn!("[scout] could not open cortex_lance for memory log: {e}");
                    }
                }
            });
        }
    }

    result
}

// ─────────────────────────────────────────────────────────────────────────────
// Per-tool async runners
// ─────────────────────────────────────────────────────────────────────────────

// ── cortex_scout_fetch ────────────────────────────────────────────────────────

async fn run_fetch(state: &Arc<AppState>, args: &Value) -> Result<String> {
    use crate::tools::scrape::{ScrapeUrlOptions, scrape_url_full};

    // Detect batch vs single mode
    let urls_val = args.get("urls").and_then(|v| v.as_array());
    if let Some(urls_arr) = urls_val {
        // ── Batch mode ──────────────────────────────────────────────────────
        use crate::tools::batch_scrape::scrape_batch;
        let urls: Vec<String> = urls_arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect();
        if urls.is_empty() {
            anyhow::bail!("'urls' array is empty");
        }
        let max_concurrent = args
            .get("max_concurrent")
            .and_then(|v| v.as_u64())
            .unwrap_or(3) as usize;
        let max_chars = args
            .get("max_chars")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize);
        let use_proxy = args
            .get("use_proxy")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let quality_mode = parse_quality_mode_opt(args);
        let results = scrape_batch(
            state,
            urls,
            max_concurrent,
            max_chars,
            use_proxy,
            quality_mode,
        )
        .await?;
        return Ok(serde_json::to_string_pretty(&results)?);
    }

    // ── Single mode ──────────────────────────────────────────────────────────
    let url = args
        .get("url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'url' or 'urls' required"))?;

    let extraction_schema = args.get("extraction_schema").cloned();

    let opts = ScrapeUrlOptions {
        use_proxy: args
            .get("use_proxy")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        quality_mode: parse_quality_mode_opt(args),
        query: args
            .get("query")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        strict_relevance: args
            .get("strict_relevance")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        relevance_threshold: args
            .get("relevance_threshold")
            .and_then(|v| v.as_f64())
            .map(|f| f as f32),
        extract_app_state: args
            .get("extract_app_state")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        extract_relevant_sections: args
            .get("extract_relevant_sections")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        section_limit: args
            .get("section_limit")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize),
        section_threshold: args
            .get("section_threshold")
            .and_then(|v| v.as_f64())
            .map(|f| f as f32),
    };

    let mut result = scrape_url_full(state, url, opts).await?;

    // Apply max_chars truncation
    let max_chars = args
        .get("max_chars")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or(10_000);
    if result.clean_content.len() > max_chars {
        result.clean_content.truncate(max_chars);
        result.clean_content.push_str("…");
    }

    // If extraction_schema provided, route through extraction layer
    if let Some(schema) = extraction_schema {
        use crate::tools::extract::extract_structured;
        let url_str = url.to_string();
        let use_proxy_flag = args
            .get("use_proxy")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        // Build ExtractField vec from schema's "properties" object if present
        let fields: Option<Vec<crate::core::types::ExtractField>> = schema
            .get("properties")
            .and_then(|p| p.as_object())
            .map(|obj| {
                obj.iter()
                    .map(|(k, v)| crate::core::types::ExtractField {
                        name: k.clone(),
                        description: v
                            .get("description")
                            .and_then(|d| d.as_str())
                            .unwrap_or("")
                            .to_string(),
                        field_type: v
                            .get("type")
                            .and_then(|t| t.as_str())
                            .map(|s| s.to_string()),
                        required: Some(true),
                    })
                    .collect()
            });
        let extracted = extract_structured(
            state,
            &url_str,
            fields,
            None,
            false,
            None,
            use_proxy_flag,
            None,
            None,
            None,
        )
        .await
        .unwrap_or_else(|e| crate::core::types::ExtractResponse {
            url: url_str.clone(),
            title: String::new(),
            extracted_data: serde_json::json!({ "error": e.to_string() }),
            raw_content_preview: String::new(),
            extraction_method: "error".to_string(),
            field_count: 0,
            confidence: 0.0,
            duration_ms: 0,
            warnings: vec![e.to_string()],
        });
        return Ok(serde_json::to_string_pretty(&extracted)?);
    }

    // Format by output_format
    let fmt = args
        .get("output_format")
        .and_then(|v| v.as_str())
        .unwrap_or("json");
    match fmt {
        "text" => Ok(format!(
            "# {}\n\nURL: {}\nStatus: {}\n\n{}\n\nLinks ({}): {}",
            result.title,
            result.url,
            result.status_code,
            result.clean_content,
            result.links.len(),
            result
                .links
                .iter()
                .take(10)
                .map(|l| l.url.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
        "clean_json" => {
            let clean = json!({
                "url": result.url,
                "title": result.title,
                "content": result.clean_content,
                "word_count": result.word_count,
                "status_code": result.status_code,
                "auth_risk_score": result.auth_risk_score,
            });
            Ok(serde_json::to_string_pretty(&clean)?)
        }
        _ => Ok(serde_json::to_string_pretty(&result)?),
    }
}

// ── cortex_scout_web_search ───────────────────────────────────────────────────

async fn run_web_search(state: &Arc<AppState>, args: &Value) -> Result<String> {
    use crate::tools::search::{SearchParamOverrides, search_web_with_params};

    let query = args
        .get("query")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'query' required"))?;

    let overrides = SearchParamOverrides {
        engines: args
            .get("engines")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        categories: None,
        language: args
            .get("language")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        safesearch: args
            .get("safesearch")
            .and_then(|v| v.as_i64())
            .and_then(|n| {
                if (0..=2).contains(&n) {
                    Some(n as u8)
                } else {
                    None
                }
            }),
        time_range: args
            .get("time_range")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        pageno: None,
    };

    let has_overrides = overrides.engines.is_some()
        || overrides.language.is_some()
        || overrides.safesearch.is_some()
        || overrides.time_range.is_some();

    let (results, _extras) = search_web_with_params(
        state,
        query,
        if has_overrides { Some(overrides) } else { None },
    )
    .await?;

    let output_format = args
        .get("output_format")
        .and_then(|v| v.as_str())
        .unwrap_or("url_list");
    let max_results = args
        .get("max_results")
        .and_then(|v| v.as_u64())
        .unwrap_or(10) as usize;
    let results = results.into_iter().take(max_results).collect::<Vec<_>>();

    match output_format {
        "json_summary" => Ok(serde_json::to_string_pretty(&results)?),
        _ => {
            // url_list — lean text format
            let text = results
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    format!(
                        "{}. [{}]({})\n   {}",
                        i + 1,
                        r.title,
                        r.url,
                        r.content.chars().take(200).collect::<String>()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            Ok(if text.is_empty() {
                format!("No results found for: {}", query)
            } else {
                format!("Search results for: {}\n\n{}", query, text)
            })
        }
    }
}

// ── cortex_scout_visual ───────────────────────────────────────────────────────

async fn run_visual(args: &Value) -> Result<String> {
    // ── Step 2: Browser panic isolation ──────────────────────────────────────
    // chromiumoxide can panic on unexpected CDP protocol errors. We wrap the
    // entire browser session in a `spawn` task.  If the task panics, tokio
    // returns JoinError::is_panic() == true and we convert it into a clean
    // JSON error so the MCP server never crashes.
    let url = args
        .get("url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'url' required"))?
        .to_string();
    let proxy = args
        .get("proxy_url")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let width = args.get("width").and_then(|v| v.as_u64()).map(|n| n as u32);
    let height = args
        .get("height")
        .and_then(|v| v.as_u64())
        .map(|n| n as u32);
    let fmt = args
        .get("output_format")
        .and_then(|v| v.as_str())
        .unwrap_or("json")
        .to_string();

    let task = tokio::task::spawn(async move {
        crate::features::visual_scout::take_screenshot(&url, proxy.as_deref(), width, height).await
    });

    // Decode the JoinHandle result: outer Err = panic, inner Err = anyhow error.
    let screenshot = match task.await {
        Err(join_err) => {
            let reason = if join_err.is_panic() {
                "Chromium CDP handler panicked (likely a headless rendering crash)"
            } else {
                "Browser task was cancelled unexpectedly"
            };
            return Ok(serde_json::to_string_pretty(&json!({
                "error":  reason,
                "code":   "BROWSER_UNAVAILABLE",
                "hint":   "Browser runtime missing or crashed on host. Do not retry visual tools."
            }))?);
        }
        Ok(Err(e)) => {
            // Normal failure: no browser found, launch failed, etc.
            return Ok(serde_json::to_string_pretty(&json!({
                "error":  e.to_string(),
                "code":   "BROWSER_UNAVAILABLE",
                "hint":   "Browser runtime missing on host. Do not retry visual tools."
            }))?);
        }
        Ok(Ok(r)) => r,
    };

    if fmt == "text" {
        Ok(format!(
            "📸 Visual Scout — {}\n\nTitle: {}\nFinal URL: {}\n{}\n\nScreenshot: {} bytes\nPath: {}",
            screenshot.url,
            screenshot.page_title,
            screenshot.url,
            screenshot.hint,
            screenshot.screenshot_bytes,
            screenshot.screenshot_path,
        ))
    } else {
        Ok(serde_json::to_string_pretty(&screenshot)?)
    }
}

// ── cortex_scout_human_auth ───────────────────────────────────────────────────

async fn run_human_auth(state: &Arc<AppState>, args: &Value) -> Result<String> {
    // ── Step 2: Browser panic isolation for HITL sessions ────────────────────
    // non_robot_search (which powers HITL auth) launches a real Chrome window.
    // Wrap in spawn so any panic in the browser driver doesn't propagate.
    let state_clone = state.clone();
    let args_clone = args.clone();

    let task = tokio::task::spawn(async move {
        crate::mcp::handlers::human_auth_session::handle(state_clone, &args_clone).await
    });

    let handler_result = match task.await {
        Err(join_err) => {
            let reason = if join_err.is_panic() {
                "HITL browser handler panicked (likely a Chromium crash)".to_string()
            } else {
                format!("HITL browser task cancelled: {join_err}")
            };
            return Ok(serde_json::to_string_pretty(&json!({
                "error":    reason,
                "code":     "BROWSER_UNAVAILABLE",
                "hint":     "Browser runtime missing or crashed. Do not retry visual tools."
            }))?);
        }
        Ok(r) => r,
    };

    match handler_result {
        Ok(json_resp) => {
            let text = json_resp
                .0
                .content
                .into_iter()
                .next()
                .map(|c| c.text)
                .unwrap_or_default();
            Ok(text)
        }
        Err((_, err_json)) => anyhow::bail!("{}", err_json.0.error),
    }
}

// ── cortex_scout_proxy ────────────────────────────────────────────────────────

async fn run_proxy(state: &Arc<AppState>, args: &Value) -> Result<String> {
    let handler_result = crate::mcp::handlers::proxy_manager::handle(state.clone(), args).await;
    match handler_result {
        Ok(json_resp) => {
            let text = json_resp
                .0
                .content
                .into_iter()
                .next()
                .map(|c| c.text)
                .unwrap_or_default();
            Ok(text)
        }
        Err((_, err_json)) => anyhow::bail!("{}", err_json.0.error),
    }
}

// ── cortex_scout_crawl ────────────────────────────────────────────────────────

async fn run_crawl(state: &Arc<AppState>, args: &Value) -> Result<String> {
    use crate::scraping::rust_scraper::QualityMode;
    use crate::tools::crawl::CrawlConfig;

    let url = args
        .get("url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'url' required"))?;

    let qm = match args
        .get("quality_mode")
        .and_then(|v| v.as_str())
        .unwrap_or("balanced")
    {
        "aggressive" => QualityMode::Aggressive,
        "high" => QualityMode::High,
        _ => QualityMode::Balanced,
    };

    let config = CrawlConfig {
        // Clamp at the API layer too (defence-in-depth; crawl.rs enforces the
        // same limits independently in case CrawlConfig is constructed elsewhere).
        max_depth: (args.get("max_depth").and_then(|v| v.as_u64()).unwrap_or(2) as usize)
            .min(crate::tools::crawl::MAX_DEPTH_HARD_LIMIT),
        max_pages: (args.get("max_pages").and_then(|v| v.as_u64()).unwrap_or(50) as usize)
            .min(crate::tools::crawl::MAX_PAGES_HARD_LIMIT),
        max_concurrent: args
            .get("max_concurrent")
            .and_then(|v| v.as_u64())
            .unwrap_or(5) as usize,
        same_domain_only: args
            .get("same_domain_only")
            .and_then(|v| v.as_bool())
            .unwrap_or(true),
        include_patterns: args
            .get("include_patterns")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default(),
        exclude_patterns: args
            .get("exclude_patterns")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default(),
        max_chars_per_page: args
            .get("max_chars_per_page")
            .and_then(|v| v.as_u64())
            .unwrap_or(5000) as usize,
        quality_mode: qm.as_str().to_string(),
    };

    let use_proxy = args
        .get("use_proxy")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let result = crate::tools::crawl::crawl_website(state, url, config, use_proxy).await?;
    Ok(serde_json::to_string_pretty(&result)?)
}

// ── cortex_scout_deep_research ────────────────────────────────────────────────

async fn run_deep_research(state: &Arc<AppState>, args: &Value) -> Result<String> {
    use crate::tools::deep_research::{DeepResearchConfig, deep_research};

    let query = args
        .get("query")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'query' required"))?
        .to_string();

    let config = DeepResearchConfig {
        depth: args
            .get("depth")
            .and_then(|v| v.as_u64())
            .map(|n| n.clamp(1, 3) as u8)
            .unwrap_or(1),
        max_sources_per_hop: args
            .get("max_sources")
            .and_then(|v| v.as_u64())
            .map(|n| n.clamp(1, 20) as usize)
            .unwrap_or(10),
        max_chars_per_source: args
            .get("max_chars_per_source")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or(20_000),
        max_concurrent: args
            .get("max_concurrent")
            .and_then(|v| v.as_u64())
            .map(|n| n.clamp(1, 10) as usize)
            .unwrap_or(3),
        use_proxy: args
            .get("use_proxy")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        quality_mode: parse_quality_mode_opt(args),
        relevance_threshold: args
            .get("relevance_threshold")
            .and_then(|v| v.as_f64())
            .map(|f| f.clamp(0.0, 1.0) as f32),
    };

    let result = deep_research(state.clone(), query, config).await?;
    Ok(serde_json::to_string_pretty(&result)?)
}

// ─────────────────────────────────────────────────────────────────────────────
// Shared parsing helpers
// ─────────────────────────────────────────────────────────────────────────────

fn parse_quality_mode_opt(args: &Value) -> Option<crate::scraping::rust_scraper::QualityMode> {
    use crate::scraping::rust_scraper::QualityMode;
    match args.get("quality_mode").and_then(|v| v.as_str()) {
        Some("aggressive") => Some(QualityMode::Aggressive),
        Some("high") => Some(QualityMode::High),
        Some("balanced") => Some(QualityMode::Balanced),
        _ => None,
    }
}
