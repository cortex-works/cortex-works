use serde_json::{Value, json};

pub fn run(args: &Value) -> Result<String, String> {
    let action = args
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();

    match action {
        "discover" => {
            let mut routed = json!({});
            if let Some(base) = args.get("base_dir") {
                routed["base_dir"] = base.clone();
            }
            if let Some(depth) = args.get("max_depth") {
                routed["max_depth"] = depth.clone();
            }
            super::discover::run(&routed)
        }
        "track" => {
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "'path' required for action='track'".to_string())?;
            super::track_project::run(&json!({ "path": path }))
        }
        "refresh" => {
            let mut routed = json!({});
            if let Some(base) = args.get("base_dir") {
                routed["base_dir"] = base.clone();
            }
            if let Some(depth) = args.get("max_depth") {
                routed["max_depth"] = depth.clone();
            }
            super::refresh_map::run(&routed)
        }
        _ => Err(
            "Invalid or missing 'action'. Use one of: discover | track | refresh".to_string(),
        ),
    }
}
