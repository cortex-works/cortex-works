//! # Interactive Browser Tools
//!
//! Async runner functions for the five stateful QA tools.
//! Each function accepts the raw MCP `args` Value, validates parameters,
//! delegates to [`crate::cdp::session`], and returns a JSON string.

use anyhow::{Result, anyhow};
use serde_json::Value;

use crate::cdp::session;

// ── scout_browser_navigate ────────────────────────────────────────────────────

/// Open the browser (lazy) and navigate to `url`.
pub async fn navigate(args: &Value) -> Result<String> {
    let url = args
        .get("url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("'url' is required"))?;
    session::navigate(url).await
}

// ── scout_browser_snapshot ────────────────────────────────────────────────────

/// Return a compact DOM snapshot of the current page.
pub async fn snapshot(_args: &Value) -> Result<String> {
    session::snapshot().await
}

// ── scout_browser_action ──────────────────────────────────────────────────────

/// Interact with an element via a CSS selector.
pub async fn browser_action(args: &Value) -> Result<String> {
    let action = args
        .get("action")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("'action' is required (click|hover|type|clear)"))?;
    let selector = args
        .get("selector")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("'selector' is required (CSS selector string)"))?;
    let text = args.get("text").and_then(|v| v.as_str());

    session::action(action, selector, text).await
}

// ── scout_browser_eval ────────────────────────────────────────────────────────

/// Execute arbitrary JS in the live page context.
pub async fn browser_eval(args: &Value) -> Result<String> {
    let js = args
        .get("javascript")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("'javascript' is required"))?;
    session::eval(js).await
}

// ── scout_browser_close ───────────────────────────────────────────────────────

/// Tear down the persistent browser session.
pub async fn browser_close(_args: &Value) -> Result<String> {
    session::close().await
}
