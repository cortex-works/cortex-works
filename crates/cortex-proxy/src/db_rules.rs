//! # db_rules — Database-Driven System Prompt Loader (cortex-proxy)
//!
//! Identical contract to `cortex-mcp/src/tools/db_rules.rs`.
//! Fetches rules from `agent_rules` LanceDB table (scope-filtered) so every
//! proxy transform uses the rules the user configured in cortex-studio UI.
//! Zero hardcoded language-specific prompt text lives in this crate.

/// Load all rules for `scope` from the DB and join them as a system prompt.
/// Strict mode: returns explicit error when DB/scope is unavailable.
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
