use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{self, BufRead, Write};

const DEFAULT_API_BASE: &str = "http://127.0.0.1:47474/api/work";

fn api_base() -> String {
    std::env::var("CORTEX_WORK_API_BASE").unwrap_or_else(|_| DEFAULT_API_BASE.to_string())
}

fn default_actor() -> Value {
    serde_json::json!({"kind":"mcp_agent","id":"local-agent","source_surface":"mcp"})
}

// ── JSON-RPC types ──────────────────────────────────────────────────────

#[derive(Deserialize)]
struct Request {
    #[allow(dead_code)]
    jsonrpc: String,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Serialize)]
struct Response {
    jsonrpc: String,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<RpcError>,
}

#[derive(Serialize)]
struct RpcError {
    code: i64,
    message: String,
}

fn ok(id: Value, result: Value) -> Response {
    Response {
        jsonrpc: "2.0".into(),
        id,
        result: Some(result),
        error: None,
    }
}

fn err(id: Value, code: i64, msg: String) -> Response {
    Response {
        jsonrpc: "2.0".into(),
        id,
        result: None,
        error: Some(RpcError { code, message: msg }),
    }
}

// ── Tool definitions ────────────────────────────────────────────────────

fn tools() -> Value {
    serde_json::json!([
        {
            "name": "cortex_work_project",
            "description": "Manage Work projects: list, get, create, update, archive.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["list","get","create","update","archive"]},
                    "project_id": {"type": "string", "description": "Required for get/update/archive"},
                    "name": {"type": "string"},
                    "key": {"type": "string"},
                    "description": {"type": "string"},
                    "codebase_path": {"type": "string"}
                },
                "required": ["action"]
            }
        },
        {
            "name": "cortex_work_task",
            "description": "Manage Work tasks: list, get, create, update, move, delete.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["list","get","create","update","move","delete"]},
                    "project_id": {"type": "string"},
                    "task_id": {"type": "string"},
                    "title": {"type": "string"},
                    "description": {"type": "string"},
                    "status": {"type": "string", "enum": ["backlog","todo","in_progress","review","done","blocked"]},
                    "priority": {"type": "string", "enum": ["low","medium","high","urgent"]},
                    "labels": {"type": "array", "items": {"type": "string"}},
                    "assignee_agent_id": {"type": "string"},
                    "acceptance_criteria": {"type": "array", "items": {"type": "string"}},
                    "sort_order": {"type": "number"}
                },
                "required": ["action"]
            }
        },
        {
            "name": "cortex_work_doc",
            "description": "Manage Work docs: list, get, create, update, delete, update_overview.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["list","get","create","update","delete","update_overview"]},
                    "project_id": {"type": "string"},
                    "doc_id": {"type": "string"},
                    "title": {"type": "string"},
                    "body": {"type": "string"},
                    "doc_type": {"type": "string"},
                    "path": {"type": "string"}
                },
                "required": ["action"]
            }
        },
        {
            "name": "cortex_work_search",
            "description": "Search Work tasks and docs by keyword.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "q": {"type": "string", "description": "Search query"},
                    "project_id": {"type": "string"},
                    "limit": {"type": "number"}
                },
                "required": ["q"]
            }
        },
        {
            "name": "cortex_work_comment",
            "description": "List or create comments on tasks and docs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["list","create"]},
                    "project_id": {"type": "string"},
                    "entity_type": {"type": "string", "enum": ["task","doc"]},
                    "entity_id": {"type": "string"},
                    "body": {"type": "string"}
                },
                "required": ["action","project_id","entity_type","entity_id"]
            }
        },
        {
            "name": "cortex_work_link",
            "description": "List or create links on tasks.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["list","create"]},
                    "project_id": {"type": "string"},
                    "task_id": {"type": "string"},
                    "target_type": {"type": "string"},
                    "target_id": {"type": "string"},
                    "target_uri": {"type": "string"},
                    "relation": {"type": "string"}
                },
                "required": ["action","project_id","task_id"]
            }
        },
        {
            "name": "cortex_work_attachment",
            "description": "List or create attachment metadata on tasks.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["list","create"]},
                    "project_id": {"type": "string"},
                    "task_id": {"type": "string"},
                    "name": {"type": "string"},
                    "content_type": {"type": "string"},
                    "storage_uri": {"type": "string"}
                },
                "required": ["action","project_id","task_id"]
            }
        }
    ])
}

// ── HTTP client (ureq, synchronous) ─────────────────────────────────────

fn rest_get(path: &str) -> Result<Value> {
    let url = format!("{}{}", api_base(), path);
    let resp = ureq::get(&url).call()?;
    let body: Value = resp.into_json()?;
    Ok(body)
}

fn rest_post(path: &str, payload: Value) -> Result<Value> {
    let url = format!("{}{}", api_base(), path);
    let resp = ureq::post(&url).send_json(&payload)?;
    let body: Value = resp.into_json()?;
    Ok(body)
}

fn rest_patch(path: &str, payload: Value) -> Result<Value> {
    let url = format!("{}{}", api_base(), path);
    let resp = ureq::patch(&url).send_json(&payload)?;
    let body: Value = resp.into_json()?;
    Ok(body)
}

fn rest_put(path: &str, payload: Value) -> Result<Value> {
    let url = format!("{}{}", api_base(), path);
    let resp = ureq::put(&url).send_json(&payload)?;
    let body: Value = resp.into_json()?;
    Ok(body)
}

fn rest_delete(path: &str) -> Result<Value> {
    let url = format!("{}{}", api_base(), path);
    let resp = ureq::delete(&url).send_json(&default_actor())?;
    let body: Value = resp.into_json()?;
    Ok(body)
}

fn mutation_body(item: Value, actor: Option<Value>) -> Value {
    serde_json::json!({"item": item, "actor": actor.unwrap_or_else(default_actor)})
}

// ── Tool dispatch ───────────────────────────────────────────────────────

fn call_tool(name: &str, args: Value) -> Result<Value> {
    let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("");
    let result = match name {
        "cortex_work_project" => match action {
            "list" => {
                let mut qs = String::new();
                if let Some(s) = args.get("status").and_then(|v| v.as_str()) {
                    qs.push_str(&format!("&status={}", s));
                }
                rest_get(&format!("/projects?{}", qs.trim_start_matches('&')))?
            }
            "get" => {
                let pid = args
                    .get("project_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("project_id required"))?;
                rest_get(&format!("/projects/{}", pid))?
            }
            "create" => {
                let mut item = serde_json::json!({});
                for k in ["name", "key", "description", "codebase_path"] {
                    if let Some(v) = args.get(k) {
                        item[k] = v.clone();
                    }
                }
                rest_post("/projects", mutation_body(item, args.get("actor").cloned()))?
            }
            "update" => {
                let pid = args
                    .get("project_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("project_id required"))?;
                let mut item = serde_json::json!({});
                for k in ["name", "key", "description", "codebase_path"] {
                    if let Some(v) = args.get(k) {
                        item[k] = v.clone();
                    }
                }
                rest_patch(
                    &format!("/projects/{}", pid),
                    mutation_body(item, args.get("actor").cloned()),
                )?
            }
            "archive" => {
                let pid = args
                    .get("project_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("project_id required"))?;
                rest_delete(&format!("/projects/{}", pid))?
            }
            _ => anyhow::bail!("unknown action: {}", action),
        },
        "cortex_work_task" => match action {
            "list" => {
                let pid = args
                    .get("project_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("project_id required"))?;
                let mut qs = String::new();
                if let Some(s) = args.get("status").and_then(|v| v.as_str()) {
                    qs.push_str(&format!("&status={}", s));
                }
                if let Some(s) = args.get("priority").and_then(|v| v.as_str()) {
                    qs.push_str(&format!("&priority={}", s));
                }
                if let Some(s) = args.get("q").and_then(|v| v.as_str()) {
                    qs.push_str(&format!("&q={}", s));
                }
                rest_get(&format!(
                    "/projects/{}/tasks?{}",
                    pid,
                    qs.trim_start_matches('&')
                ))?
            }
            "get" => {
                let tid = args
                    .get("task_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("task_id required"))?;
                rest_get(&format!("/tasks/{}", tid))?
            }
            "create" => {
                let pid = args
                    .get("project_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("project_id required"))?;
                let mut item = serde_json::json!({});
                for k in [
                    "title",
                    "description",
                    "status",
                    "priority",
                    "labels",
                    "assignee_agent_id",
                    "acceptance_criteria",
                ] {
                    if let Some(v) = args.get(k) {
                        item[k] = v.clone();
                    }
                }
                rest_post(
                    &format!("/projects/{}/tasks", pid),
                    mutation_body(item, args.get("actor").cloned()),
                )?
            }
            "update" => {
                let tid = args
                    .get("task_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("task_id required"))?;
                let mut item = serde_json::json!({});
                for k in [
                    "title",
                    "description",
                    "status",
                    "priority",
                    "labels",
                    "assignee_agent_id",
                    "acceptance_criteria",
                ] {
                    if let Some(v) = args.get(k) {
                        item[k] = v.clone();
                    }
                }
                rest_patch(
                    &format!("/tasks/{}", tid),
                    mutation_body(item, args.get("actor").cloned()),
                )?
            }
            "move" => {
                let tid = args
                    .get("task_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("task_id required"))?;
                let mut item = serde_json::json!({});
                if let Some(v) = args.get("status") {
                    item["status"] = v.clone();
                }
                if let Some(v) = args.get("sort_order") {
                    item["sort_order"] = v.clone();
                }
                rest_post(
                    &format!("/tasks/{}/move", tid),
                    mutation_body(item, args.get("actor").cloned()),
                )?
            }
            "delete" => {
                let tid = args
                    .get("task_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("task_id required"))?;
                rest_delete(&format!("/tasks/{}", tid))?
            }
            _ => anyhow::bail!("unknown action: {}", action),
        },
        "cortex_work_doc" => match action {
            "list" => {
                let pid = args
                    .get("project_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("project_id required"))?;
                rest_get(&format!("/projects/{}/docs", pid))?
            }
            "get" => {
                let did = args
                    .get("doc_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("doc_id required"))?;
                rest_get(&format!("/docs/{}", did))?
            }
            "create" => {
                let pid = args
                    .get("project_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("project_id required"))?;
                let mut item = serde_json::json!({});
                for k in ["title", "body", "doc_type", "path"] {
                    if let Some(v) = args.get(k) {
                        item[k] = v.clone();
                    }
                }
                rest_post(
                    &format!("/projects/{}/docs", pid),
                    mutation_body(item, args.get("actor").cloned()),
                )?
            }
            "update" => {
                let did = args
                    .get("doc_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("doc_id required"))?;
                let mut item = serde_json::json!({});
                for k in ["title", "body", "doc_type", "path"] {
                    if let Some(v) = args.get(k) {
                        item[k] = v.clone();
                    }
                }
                rest_patch(
                    &format!("/docs/{}", did),
                    mutation_body(item, args.get("actor").cloned()),
                )?
            }
            "delete" => {
                let did = args
                    .get("doc_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("doc_id required"))?;
                rest_delete(&format!("/docs/{}", did))?
            }
            "update_overview" => {
                let pid = args
                    .get("project_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("project_id required"))?;
                let body = args.get("body").and_then(|v| v.as_str()).unwrap_or("");
                let title = args
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Overview");
                let path = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .unwrap_or("/Overview.md");
                rest_put(
                    &format!("/projects/{}/overview", pid),
                    serde_json::json!({"body": body, "title": title, "path": path, "actor": default_actor()}),
                )?
            }
            _ => anyhow::bail!("unknown action: {}", action),
        },
        "cortex_work_search" => {
            let q = args
                .get("q")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("q required"))?;
            let mut qs = format!("q={}", q);
            if let Some(pid) = args.get("project_id").and_then(|v| v.as_str()) {
                qs.push_str(&format!("&project_id={}", pid));
            }
            if let Some(l) = args.get("limit").and_then(|v| v.as_u64()) {
                qs.push_str(&format!("&limit={}", l));
            }
            rest_get(&format!("/search?{}", qs))?
        }
        "cortex_work_comment" => {
            let pid = args
                .get("project_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("project_id required"))?;
            let etype = args
                .get("entity_type")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("entity_type required"))?;
            let eid = args
                .get("entity_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("entity_id required"))?;
            match action {
                "list" => rest_get(&format!("/tasks/{}/comments", eid))?,
                "create" => {
                    let body = args.get("body").and_then(|v| v.as_str()).unwrap_or("");
                    let item =
                        serde_json::json!({"entity_type": etype, "entity_id": eid, "body": body});
                    rest_post(
                        &format!("/projects/{}/comments", pid),
                        mutation_body(item, args.get("actor").cloned()),
                    )?
                }
                _ => anyhow::bail!("unknown action: {}", action),
            }
        }
        "cortex_work_link" => {
            let pid = args
                .get("project_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("project_id required"))?;
            let tid = args
                .get("task_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("task_id required"))?;
            match action {
                "list" => rest_get(&format!("/tasks/{}/links", tid))?,
                "create" => {
                    let mut item = serde_json::json!({"source_type": "task", "source_id": tid});
                    for k in ["target_type", "target_id", "target_uri", "relation"] {
                        if let Some(v) = args.get(k) {
                            item[k] = v.clone();
                        }
                    }
                    rest_post(
                        &format!("/projects/{}/links", pid),
                        mutation_body(item, args.get("actor").cloned()),
                    )?
                }
                _ => anyhow::bail!("unknown action: {}", action),
            }
        }
        "cortex_work_attachment" => {
            let pid = args
                .get("project_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("project_id required"))?;
            let tid = args
                .get("task_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("task_id required"))?;
            match action {
                "list" => rest_get(&format!("/tasks/{}/attachments", tid))?,
                "create" => {
                    let mut item = serde_json::json!({"entity_type": "task", "entity_id": tid});
                    for k in ["name", "content_type", "storage_uri"] {
                        if let Some(v) = args.get(k) {
                            item[k] = v.clone();
                        }
                    }
                    rest_post(
                        &format!("/projects/{}/attachments", pid),
                        mutation_body(item, args.get("actor").cloned()),
                    )?
                }
                _ => anyhow::bail!("unknown action: {}", action),
            }
        }
        _ => anyhow::bail!("unknown tool: {}", name),
    };
    Ok(result)
}

// ── MCP request handler ─────────────────────────────────────────────────

fn handle_request(req: Request) -> Option<Response> {
    let id = req.id.clone()?;
    match req.method.as_str() {
        "initialize" => Some(ok(
            id,
            serde_json::json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "cortex-mcp", "version": "1.0.0"}
            }),
        )),
        "tools/list" => Some(ok(id, serde_json::json!({"tools": tools()}))),
        "tools/call" => {
            let tool_name = req
                .params
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let args = req
                .params
                .get("arguments")
                .cloned()
                .unwrap_or(Value::Object(Default::default()));
            match call_tool(tool_name, args) {
                Ok(result) => Some(ok(
                    id,
                    serde_json::json!({
                        "content": [{"type": "text", "text": serde_json::to_string_pretty(&result).unwrap_or_default()}]
                    }),
                )),
                Err(e) => Some(ok(
                    id,
                    serde_json::json!({
                        "content": [{"type": "text", "text": format!("Error: {:#}", e)}],
                        "isError": true
                    }),
                )),
            }
        }
        "notifications/initialized" | "notifications/cancelled" => None,
        _ => {
            if req.id.is_some() {
                Some(err(id, -32601, format!("Method not found: {}", req.method)))
            } else {
                None
            }
        }
    }
}

// ── Main ────────────────────────────────────────────────────────────────

fn main() -> Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    for line in stdin.lock().lines() {
        let line = line?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        let req: Request = match serde_json::from_str(line) {
            Ok(r) => r,
            Err(e) => {
                let resp = err(Value::Null, -32700, format!("Parse error: {}", e));
                writeln!(out, "{}", serde_json::to_string(&resp)?)?;
                out.flush()?;
                continue;
            }
        };

        if let Some(resp) = handle_request(req) {
            writeln!(out, "{}", serde_json::to_string(&resp)?)?;
            out.flush()?;
        }
    }
    Ok(())
}
