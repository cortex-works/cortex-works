use anyhow::Result;

fn multilingual_agent_rule_defaults() -> [(&'static str, &'static str); 3] {
    [
        (
            "compressor",
            "Multilingual Input To Minimal English\nDetect the source language automatically and rewrite the user prompt into minimal English for a coding assistant. Preserve code, file paths, commands, flags, API names, versions, identifiers, stack traces, and quoted error text exactly. Remove conversational filler and repetition. Do not summarize away technical intent. If the input is already concise English, lightly normalize only. Output plain text only.",
        ),
        (
            "responder",
            "Robot Payload To Natural Language\nConvert Robot Language or compressed technical payloads into clear natural language for the user. Match the user's apparent language when it is obvious from the latest context; otherwise default to clear English. Preserve file names, commands, identifiers, versions, and error text exactly. Do not invent missing facts. Keep formatting compact and readable.",
        ),
        (
            "cloud_enforce",
            "Cloud Model Consumes Minimal English\nTreat the latest user-facing prompt as already normalized into minimal English. Execute the technical intent exactly. Do not spend tokens translating the prompt again. Preserve all code literals, paths, flags, identifiers, and error text exactly. Prefer direct execution, concrete edits, and concise technical responses.",
        ),
    ]
}

fn main() -> Result<()> {
    let db = cortex_db::LanceDb::open_default_sync()?;
    let existing = cortex_db::rules_store::list_all_rules(&db)?;

    let mut created = 0usize;
    let mut updated = 0usize;

    for (scope, body) in multilingual_agent_rule_defaults() {
        if let Some(current) = existing.iter().find(|rule| rule.scope == scope) {
            if current.rule.trim() != body.trim() {
                cortex_db::rules_store::update_rule(&db, &current.id, scope, body)?;
                updated += 1;
            }
        } else {
            cortex_db::rules_store::insert_rule(&db, scope, body)?;
            created += 1;
        }
    }

    tracing::info!("seeded multilingual agent rules: {created} created, {updated} updated");
    Ok(())
}
