//! # cortex_learn_rule — Self-Evolution Tool
//!
//! Persists a newly discovered agent constraint into the `agent_rules` LanceDB
//! table so it survives process restarts and is injected at session start via
//! the `cortex://rules/active` MCP resource.
//!
//! ## Parameters
//! | Name  | Type   | Required | Description                              |
//! |-------|--------|----------|------------------------------------------|
//! | scope | string | yes      | Category for the rule (e.g. "refactor")  |
//! | rule  | string | yes      | The constraint text to memorise          |

use anyhow::Result;
use serde_json::Value;

pub fn run(args: &Value) -> Result<String> {
    let scope = args
        .get("scope")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'scope' required"))?;
    let rule = args
        .get("rule")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'rule' required"))?;

    let db = cortex_db::LanceDb::open_default_sync()?;
    let id = cortex_db::rules_store::insert_rule(&db, scope, rule)?;

    Ok(format!(
        "Rule saved (id: `{id}`).\n\
         **Scope:** {scope}\n\
         **Rule:** {rule}\n\n\
         The rule is now active and will be injected at every session start via `cortex://rules/active`."
    ))
}
