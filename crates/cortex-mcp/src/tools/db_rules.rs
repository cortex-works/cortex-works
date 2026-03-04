//! # db_rules — Database-Driven System Prompt Loader
//!
//! Fetches agent rules from the `agent_rules` LanceDB table (written by
//! `cortex_learn_rule` and managed in cortex-studio UI) and assembles them
//! into a system prompt string for the local LLM.
//!
//! ## Scope convention
//! Rules are filtered by `scope` column:
//! - `"compressor"` → used by `cortex_prompt_compressor`
//! - `"responder"`  → used by `cortex_respond`
//!
//! ## Live updates
//! Because the DB is queried on every tool invocation, any rule the user
//! updates in cortex-studio UI takes effect immediately — no recompilation.

/// Load all rules for `scope` from DB and join them into one system prompt.
/// Strict mode: returns explicit error if DB is unreachable or scope is empty.
pub fn load_system_prompt(scope: &str) -> Result<String, String> {
    let db = cortex_db::LanceDb::open_default_sync().map_err(|e| {
        format!(
            "System Error: Rule DB unavailable ({e}). Please configure rules in Cortex Studio."
        )
    })?;

    let rules = cortex_db::rules_store::list_all_rules(&db).map_err(|e| {
        format!(
            "System Error: Failed to read rules from DB ({e}). Please configure rules in Cortex Studio."
        )
    })?;

    let matched: Vec<String> = rules
        .into_iter()
        .filter(|r| r.scope.trim().eq_ignore_ascii_case(scope))
        .map(|r| r.rule.trim().to_string())
        .filter(|r| !r.is_empty())
        .collect();

    if matched.is_empty() {
        Err(format!(
            "System Error: Rule not found in DB for scope '{scope}'. Please configure it in Cortex Studio."
        ))
    } else {
        Ok(matched.join("\n"))
    }
}
