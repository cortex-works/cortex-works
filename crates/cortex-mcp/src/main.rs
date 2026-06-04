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
                    "limit": {"type": "number"},
                    "offset": {"type": "number"}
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
                    "storage_uri": {"type": "string"},
                    "size_bytes": {"type": "number"},
                    "content_hash": {"type": "string"},
                    "summary": {"type": "string"}
                },
                "required": ["action","project_id","task_id"]
            }
        }
    ])
}

// ── HTTP client (ureq, synchronous) ─────────────────────────────────────

fn rest_call(method: &str, path: &str, payload: Option<Value>) -> Result<Value> {
    let url = format!("{}{}", api_base(), path);
    let result = match method {
        "GET" => ureq::get(&url).call(),
        "POST" => {
            let body = payload.unwrap_or(Value::Object(Default::default()));
            ureq::post(&url).send_json(&body)
        }
        "PATCH" => {
            let body = payload.unwrap_or(Value::Object(Default::default()));
            ureq::patch(&url).send_json(&body)
        }
        "PUT" => {
            let body = payload.unwrap_or(Value::Object(Default::default()));
            ureq::put(&url).send_json(&body)
        }
        "DELETE" => ureq::delete(&url).send_json(&default_actor()),
        _ => anyhow::bail!("unsupported method: {}", method),
    };
    match result {
        Ok(resp) => Ok(resp.into_json()?),
        Err(ureq::Error::Status(status, resp)) => {
            let body = resp.into_string().unwrap_or_default();
            anyhow::bail!("HTTP {} {}: {}", status, path, body)
        }
        Err(e) => anyhow::bail!("{} {}: {:#}", method, path, e),
    }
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
                rest_call(
                    "GET",
                    &format!("/projects?{}", qs.trim_start_matches('&')),
                    None,
                )?
            }
            "get" => {
                let pid = required_str(&args, "project_id")?;
                rest_call("GET", &format!("/projects/{}", pid), None)?
            }
            "create" => {
                let mut item = serde_json::json!({});
                for k in ["name", "key", "description", "codebase_path"] {
                    if let Some(v) = args.get(k) {
                        item[k] = v.clone();
                    }
                }
                rest_call(
                    "POST",
                    "/projects",
                    Some(mutation_body(item, args.get("actor").cloned())),
                )?
            }
            "update" => {
                let pid = required_str(&args, "project_id")?;
                let mut item = serde_json::json!({});
                for k in ["name", "key", "description", "codebase_path"] {
                    if let Some(v) = args.get(k) {
                        item[k] = v.clone();
                    }
                }
                rest_call(
                    "PATCH",
                    &format!("/projects/{}", pid),
                    Some(mutation_body(item, args.get("actor").cloned())),
                )?
            }
            "archive" => {
                let pid = required_str(&args, "project_id")?;
                rest_call("DELETE", &format!("/projects/{}", pid), None)?
            }
            _ => anyhow::bail!("unknown action: {}", action),
        },
        "cortex_work_task" => match action {
            "list" => {
                let pid = required_str(&args, "project_id")?;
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
                rest_call(
                    "GET",
                    &format!("/projects/{}/tasks?{}", pid, qs.trim_start_matches('&')),
                    None,
                )?
            }
            "get" => {
                let tid = required_str(&args, "task_id")?;
                rest_call("GET", &format!("/tasks/{}", tid), None)?
            }
            "create" => {
                let pid = required_str(&args, "project_id")?;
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
                rest_call(
                    "POST",
                    &format!("/projects/{}/tasks", pid),
                    Some(mutation_body(item, args.get("actor").cloned())),
                )?
            }
            "update" => {
                let tid = required_str(&args, "task_id")?;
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
                rest_call(
                    "PATCH",
                    &format!("/tasks/{}", tid),
                    Some(mutation_body(item, args.get("actor").cloned())),
                )?
            }
            "move" => {
                let tid = required_str(&args, "task_id")?;
                let mut item = serde_json::json!({});
                if let Some(v) = args.get("status") {
                    item["status"] = v.clone();
                }
                if let Some(v) = args.get("sort_order") {
                    item["sort_order"] = v.clone();
                }
                rest_call(
                    "POST",
                    &format!("/tasks/{}/move", tid),
                    Some(mutation_body(item, args.get("actor").cloned())),
                )?
            }
            "delete" => {
                let tid = required_str(&args, "task_id")?;
                rest_call("DELETE", &format!("/tasks/{}", tid), None)?
            }
            _ => anyhow::bail!("unknown action: {}", action),
        },
        "cortex_work_doc" => match action {
            "list" => {
                let pid = required_str(&args, "project_id")?;
                rest_call("GET", &format!("/projects/{}/docs", pid), None)?
            }
            "get" => {
                let did = required_str(&args, "doc_id")?;
                rest_call("GET", &format!("/docs/{}", did), None)?
            }
            "create" => {
                let pid = required_str(&args, "project_id")?;
                let mut item = serde_json::json!({});
                for k in ["title", "body", "doc_type", "path"] {
                    if let Some(v) = args.get(k) {
                        item[k] = v.clone();
                    }
                }
                rest_call(
                    "POST",
                    &format!("/projects/{}/docs", pid),
                    Some(mutation_body(item, args.get("actor").cloned())),
                )?
            }
            "update" => {
                let did = required_str(&args, "doc_id")?;
                let mut item = serde_json::json!({});
                for k in ["title", "body", "doc_type", "path"] {
                    if let Some(v) = args.get(k) {
                        item[k] = v.clone();
                    }
                }
                rest_call(
                    "PATCH",
                    &format!("/docs/{}", did),
                    Some(mutation_body(item, args.get("actor").cloned())),
                )?
            }
            "delete" => {
                let did = required_str(&args, "doc_id")?;
                rest_call("DELETE", &format!("/docs/{}", did), None)?
            }
            "update_overview" => {
                let pid = required_str(&args, "project_id")?;
                let body = args.get("body").and_then(|v| v.as_str()).unwrap_or("");
                let title = args
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Overview");
                let path = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .unwrap_or("/Overview.md");
                let item = serde_json::json!({"body": body, "title": title, "path": path});
                rest_call(
                    "PUT",
                    &format!("/projects/{}/overview", pid),
                    Some(mutation_body(item, args.get("actor").cloned())),
                )?
            }
            _ => anyhow::bail!("unknown action: {}", action),
        },
        "cortex_work_search" => {
            let q = required_str(&args, "q")?;
            let mut body = serde_json::json!({"q": q});
            if let Some(pid) = args.get("project_id").and_then(|v| v.as_str()) {
                body["project_id"] = serde_json::json!(pid);
            }
            if let Some(l) = args.get("limit").and_then(|v| v.as_u64()) {
                body["limit"] = serde_json::json!(l);
            }
            if let Some(o) = args.get("offset").and_then(|v| v.as_u64()) {
                body["offset"] = serde_json::json!(o);
            }
            rest_call("POST", "/search", Some(body))?
        }
        "cortex_work_comment" => {
            let _pid = required_str(&args, "project_id")?;
            let etype = required_str(&args, "entity_type")?;
            let eid = required_str(&args, "entity_id")?;
            let path_prefix = if etype == "doc" { "docs" } else { "tasks" };
            match action {
                "list" => rest_call("GET", &format!("/{}/{}/comments", path_prefix, eid), None)?,
                "create" => {
                    let body = args.get("body").and_then(|v| v.as_str()).unwrap_or("");
                    let item = serde_json::json!({"body": body});
                    rest_call(
                        "POST",
                        &format!("/{}/{}/comments", path_prefix, eid),
                        Some(mutation_body(item, args.get("actor").cloned())),
                    )?
                }
                _ => anyhow::bail!("unknown action: {}", action),
            }
        }
        "cortex_work_link" => {
            let _pid = required_str(&args, "project_id")?;
            let tid = required_str(&args, "task_id")?;
            match action {
                "list" => rest_call("GET", &format!("/tasks/{}/links", tid), None)?,
                "create" => {
                    let mut item = serde_json::json!({});
                    for k in ["target_type", "target_id", "target_uri", "relation"] {
                        if let Some(v) = args.get(k) {
                            item[k] = v.clone();
                        }
                    }
                    rest_call(
                        "POST",
                        &format!("/tasks/{}/links", tid),
                        Some(mutation_body(item, args.get("actor").cloned())),
                    )?
                }
                _ => anyhow::bail!("unknown action: {}", action),
            }
        }
        "cortex_work_attachment" => {
            let _pid = required_str(&args, "project_id")?;
            let tid = required_str(&args, "task_id")?;
            match action {
                "list" => rest_call("GET", &format!("/tasks/{}/attachments", tid), None)?,
                "create" => {
                    let mut item = serde_json::json!({});
                    for k in [
                        "name",
                        "content_type",
                        "storage_uri",
                        "size_bytes",
                        "content_hash",
                        "summary",
                    ] {
                        if let Some(v) = args.get(k) {
                            item[k] = v.clone();
                        }
                    }
                    rest_call(
                        "POST",
                        &format!("/tasks/{}/attachments", tid),
                        Some(mutation_body(item, args.get("actor").cloned())),
                    )?
                }
                _ => anyhow::bail!("unknown action: {}", action),
            }
        }
        _ => anyhow::bail!("unknown tool: {}", name),
    };
    Ok(result)
}

fn required_str<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("{} required", key))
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
