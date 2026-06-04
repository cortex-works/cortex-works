//! # Stateful CDP Session Manager
//!
//! A process-global, long-lived Chromium session (browser process + persistent tab).
//! Interactive browser tools share this one session; no browser restart cost between calls.
//!
//! ## Lifecycle
//! * Lazily created on the first `navigate()` call.
//! * Torn down explicitly via `close()`, or implicitly when the process exits.
//!
//! ## Thread-safety
//! The session is wrapped in a `tokio::sync::Mutex` and accessed exclusively
//! through async functions, safe to call from concurrent MCP tool calls.

use anyhow::{Result, anyhow};
use chromiumoxide::{Browser, Page};
use futures::StreamExt;
use std::sync::LazyLock;
use tokio::sync::Mutex;
use tracing::{info, warn};

use crate::scraping::browser_manager;

// ── Global singleton ──────────────────────────────────────────────────────────

struct CdpSession {
    /// Kept alive so the browser process keeps running; drop = kill Chromium.
    _browser: Browser,
    /// The single persistent tab all interactive tools operate on.
    page: Page,
}

static SESSION: LazyLock<Mutex<Option<CdpSession>>> = LazyLock::new(|| Mutex::new(None));

// ── Public API ────────────────────────────────────────────────────────────────

/// Open the browser (if not already open), navigate to `url`, and wait for
/// network idle.  Returns a JSON object `{"status":"ok","url":"<final url>"}`.
pub async fn navigate(url: &str) -> Result<String> {
    let mut guard = SESSION.lock().await;
    // Lazily launch the browser on first use.
    if guard.is_none() {
        *guard = Some(launch_session().await?);
    }
    let session = guard.as_mut().unwrap();

    session
        .page
        .goto(url)
        .await
        .map_err(|e| anyhow!("Navigation failed: {e}"))?;

    // Wait for network to settle; non-fatal timeout.
    let _ = browser_manager::wait_until_stable(&session.page, 500, 12_000).await;

    let current_url = session
        .page
        .url()
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| url.to_string());

    info!("[browser] navigated → {current_url}");
    Ok(serde_json::to_string(&serde_json::json!({
        "status": "ok",
        "url": current_url
    }))?)
}

/// Return a compact, LLM-optimised snapshot of the current DOM.
///
/// The snapshot includes:
/// * Page title and current URL.
/// * Up to 300 visible interactive elements (buttons, links, inputs, selects,
///   form controls) and heading elements with their CSS selectors and text.
///
/// The JS runs entirely in the page context — no extra CDP round-trips.
pub async fn snapshot() -> Result<String> {
    let guard = SESSION.lock().await;
    let session = guard
        .as_ref()
        .ok_or_else(|| anyhow!("No browser session — call scout_browser_navigate first"))?;

    // Language: returns a plain JS object (no JSON.stringify needed;
    // chromiumoxide's into_value::<serde_json::Value>() handles serialisation).
    const SNAPSHOT_JS: &str = r#"
(function() {
    function isVisible(el) {
        if (!el.getBoundingClientRect) return false;
        var r = el.getBoundingClientRect();
        if (!r || r.width === 0 || r.height === 0) return false;
        try {
            var s = window.getComputedStyle(el);
            return s.display !== 'none'
                && s.visibility !== 'hidden'
                && parseFloat(s.opacity || '1') > 0;
        } catch(e) { return true; }
    }

    function getText(el) {
        var t;
        if (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA') {
            t = el.value || el.placeholder || '';
        } else {
            t = (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim();
        }
        return t.length > 120 ? t.slice(0, 120) + '...' : t;
    }

    function getSelector(el) {
        if (el.id) return '#' + el.id;
        var parts = [];
        var node = el;
        var depth = 0;
        while (node && node !== document.documentElement && depth < 6) {
            if (!node.tagName) break;
            if (node.id) { parts.unshift('#' + node.id); break; }
            var tag = node.tagName.toLowerCase();
            var par = node.parentElement;
            if (par) {
                var sibs = [];
                for (var i = 0; i < par.children.length; i++) {
                    if (par.children[i].tagName === node.tagName) sibs.push(par.children[i]);
                }
                if (sibs.length > 1) {
                    tag = tag + ':nth-of-type(' + (sibs.indexOf(node) + 1) + ')';
                }
            }
            parts.unshift(tag);
            node = node.parentElement;
            depth++;
        }
        return parts.join('>');
    }

    var INTERACTIVE = {'a':1,'button':1,'input':1,'select':1,'textarea':1,'details':1,'summary':1};
    var HEADINGS    = {'h1':1,'h2':1,'h3':1,'h4':1,'h5':1,'h6':1};
    var nodes = [];
    var seen  = {};
    var all   = document.querySelectorAll('*');

    for (var i = 0; i < all.length && nodes.length < 300; i++) {
        var el  = all[i];
        var tag = el.tagName.toLowerCase();
        var role = el.getAttribute('role');
        var isInt = INTERACTIVE[tag]
            || (role && /^(button|link|checkbox|radio|textbox|combobox|listbox|menuitem|tab|switch|option)$/.test(role))
            || el.hasAttribute('onclick')
            || el.hasAttribute('ng-click')
            || (el.tabIndex >= 0 && !INTERACTIVE[tag] && !HEADINGS[tag] && tag !== 'div' && tag !== 'span');
        var isHead = HEADINGS[tag];
        if (!isInt && !isHead) continue;
        if (!isVisible(el)) continue;

        var sel = getSelector(el);
        if (seen[sel]) continue;
        seen[sel] = 1;

        var entry = { tag: tag, selector: sel };
        var text = getText(el);
        if (text) entry.text = text;
        if (role)  entry.role = role;
        var type_ = el.getAttribute('type');
        if (type_) entry.type = type_;
        if (tag === 'a' && el.href) entry.href = el.href;
        if (el.name) entry.name = el.name;
        if (el.placeholder) entry.placeholder = el.placeholder;
        if ((tag === 'input' || tag === 'textarea') && el.value !== undefined) entry.value = el.value;
        entry.interactive = !!isInt;
        nodes.push(entry);
    }

    return { title: document.title, url: window.location.href, node_count: nodes.length, nodes: nodes };
})()
"#;

    let result = session
        .page
        .evaluate(SNAPSHOT_JS)
        .await
        .map_err(|e| anyhow!("Snapshot JS failed: {e}"))?;

    let value: serde_json::Value = result
        .into_value()
        .map_err(|e| anyhow!("Snapshot deserialize failed: {e}"))?;

    Ok(serde_json::to_string_pretty(&value)?)
}

/// Interact with a DOM element identified by a CSS `selector`.
///
/// | action  | behaviour |
/// |---------|-----------|
/// | `click` | Scroll into view, click. |
/// | `hover` | Scroll into view, dispatch `mouseover`/`mouseenter`. |
/// | `type`  | Focus, set value via React-compatible native setter, dispatch `input`+`change`. |
/// | `clear` | Focus, set value to `""`, dispatch `input`+`change`. |
///
/// Returns JSON `{"ok":true,"action":"…","selector":"…"}` or
/// `{"ok":false,"error":"…"}` when the selector finds nothing.
pub async fn action(act: &str, selector: &str, text: Option<&str>) -> Result<String> {
    let guard = SESSION.lock().await;
    let session = guard
        .as_ref()
        .ok_or_else(|| anyhow!("No browser session — call scout_browser_navigate first"))?;

    // Build the JS body — all branches return a plain object.
    let js: String = match act {
        "click" => format!(
            r#"(function(){{
                var el = document.querySelector({sel});
                if (!el) return {{ ok:false, error:"selector not found: " + {sel} }};
                el.scrollIntoView({{block:'center', behavior:'instant'}});
                el.click();
                return {{ ok:true, action:"click", selector:{sel} }};
            }})()"#,
            sel = serde_json::to_string(selector).unwrap()
        ),
        "hover" => format!(
            r#"(function(){{
                var el = document.querySelector({sel});
                if (!el) return {{ ok:false, error:"selector not found: " + {sel} }};
                el.scrollIntoView({{block:'center', behavior:'instant'}});
                el.dispatchEvent(new MouseEvent('mouseover',  {{bubbles:true}}));
                el.dispatchEvent(new MouseEvent('mouseenter', {{bubbles:false}}));
                return {{ ok:true, action:"hover", selector:{sel} }};
            }})()"#,
            sel = serde_json::to_string(selector).unwrap()
        ),
        "clear" => format!(
            r#"(function(){{
                var el = document.querySelector({sel});
                if (!el) return {{ ok:false, error:"selector not found: " + {sel} }};
                el.focus();
                var setter = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype,'value')
                           || Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype,'value');
                if (setter && setter.set) {{ setter.set.call(el, ''); }}
                else {{ el.value = ''; }}
                el.dispatchEvent(new Event('input',  {{bubbles:true}}));
                el.dispatchEvent(new Event('change', {{bubbles:true}}));
                return {{ ok:true, action:"clear", selector:{sel} }};
            }})()"#,
            sel = serde_json::to_string(selector).unwrap()
        ),
        "type" => {
            let text_json = serde_json::to_string(text.unwrap_or("")).unwrap();
            format!(
                r#"(function(){{
                    var el = document.querySelector({sel});
                    if (!el) return {{ ok:false, error:"selector not found: " + {sel} }};
                    el.focus();
                    var val = {text};
                    // React-compatible: use native input value setter so onChange fires properly.
                    var inputProto    = window.HTMLInputElement.prototype;
                    var textareaProto = window.HTMLTextAreaElement.prototype;
                    var nativeSetter  = (Object.getOwnPropertyDescriptor(inputProto,    'value') ||
                                        Object.getOwnPropertyDescriptor(textareaProto, 'value') || {{}}).set;
                    if (nativeSetter) {{ nativeSetter.call(el, val); }}
                    else              {{ el.value = val; }}
                    el.dispatchEvent(new Event('input',  {{bubbles:true}}));
                    el.dispatchEvent(new Event('change', {{bubbles:true}}));
                    return {{ ok:true, action:"type", selector:{sel}, typed_chars: val.length }};
                }})()"#,
                sel = serde_json::to_string(selector).unwrap(),
                text = text_json
            )
        }
        other => {
            return Err(anyhow!(
                "Unknown action '{}'; valid values: click | hover | type | clear",
                other
            ));
        }
    };

    let raw = session
        .page
        .evaluate(js.as_str())
        .await
        .map_err(|e| anyhow!("Action JS failed: {e}"))?;

    let value: serde_json::Value = raw
        .into_value()
        .map_err(|e| anyhow!("Action result parse failed: {e}"))?;

    Ok(serde_json::to_string(&value)?)
}

/// Evaluate arbitrary JavaScript in the current page context.
/// Returns the JSON-serialised result of the expression, or `null`.
pub async fn eval(javascript: &str) -> Result<String> {
    let guard = SESSION.lock().await;
    let session = guard
        .as_ref()
        .ok_or_else(|| anyhow!("No browser session — call scout_browser_navigate first"))?;

    let raw = session
        .page
        .evaluate(javascript)
        .await
        .map_err(|e| anyhow!("eval failed: {e}"))?;

    let value: serde_json::Value = raw.into_value().unwrap_or(serde_json::Value::Null);
    Ok(serde_json::to_string(&value)?)
}

/// Gracefully close the browser session and free resources.
pub async fn close() -> Result<String> {
    let mut guard = SESSION.lock().await;
    if let Some(mut s) = guard.take() {
        let _ = s._browser.close().await;
        info!("[browser] session closed");
        Ok(serde_json::to_string(
            &serde_json::json!({"status": "closed"}),
        )?)
    } else {
        Ok(serde_json::to_string(
            &serde_json::json!({"status": "no_session"}),
        )?)
    }
}

// ── Private helpers ───────────────────────────────────────────────────────────

async fn launch_session() -> Result<CdpSession> {
    let exe = browser_manager::find_chrome_executable().ok_or_else(|| {
        anyhow!(
            "No Chromium-family browser found. \
             Install Brave, Chrome, or Chromium (or set CHROME_EXECUTABLE)."
        )
    })?;
    info!("[browser] launching session ({})", exe);

    let config = browser_manager::build_headless_config(&exe, None, 1440, 900)?;
    let (browser, mut handler) = chromiumoxide::Browser::launch(config)
        .await
        .map_err(|e| anyhow!("Failed to launch browser ({exe}): {e}"))?;

    // Drive the CDP event loop on a background task.
    tokio::spawn(async move {
        while let Some(ev) = handler.next().await {
            if let Err(e) = ev {
                warn!("[browser-handler] {e}");
            }
        }
    });

    let page = browser
        .new_page("about:blank")
        .await
        .map_err(|e| anyhow!("Failed to open initial tab: {e}"))?;

    info!("[browser] session ready");
    Ok(CdpSession {
        _browser: browser,
        page,
    })
}
