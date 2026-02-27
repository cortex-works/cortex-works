use anyhow::Result;
use std::fs;
use std::path::Path;

/// Template for the Bootloader directive
const BOOTLOADER_TEMPLATE: &str = r#"
# SYSTEM OVERRIDE: RULE BOOTLOADER ACTIVE
⚠️ CRITICAL: The technical guidelines, architecture rules, and coding standards for this codebase are NOT stored in this file to conserve context window.
You MUST call the `cortex_get_rules` MCP tool whenever you open a new file, see a new file extension, or enter a new sub-directory. 

Pass your current `file_path` as a parameter. The system will automatically detect the context (e.g., frontend, backend, database) and return the relevant rules.
*(Note: These returned rules remain valid in your working memory for the entirety of that specific scope/task until you switch contexts).*
"#;

pub fn generate_bootloader(super_global: &str, ide_specific: &str) -> String {
    format!(
        "# Super Global Behavior Rules\n{}\n\n# IDE-Specific Rules\n{}\n{}",
        super_global.trim(),
        ide_specific.trim(),
        BOOTLOADER_TEMPLATE
    )
}

pub fn generate_standalone(super_global: &str, ide_specific: &str, codebase_tech: &str) -> String {
    format!(
        "# Super Global Behavior Rules\n{}\n\n# IDE-Specific Rules\n{}\n\n# Codebase Technical Rules\n{}",
        super_global.trim(),
        ide_specific.trim(),
        codebase_tech.trim()
    )
}

/// Auto-detects if CortexAST is installed in the IDE's MCP configuration.
pub fn is_cortexast_installed(ide: &str) -> bool {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    
    let paths = match ide.to_lowercase().as_str() {
        "antigravity" | "gemini" => vec![
            format!("{}/.gemini/antigravity/mcp_config.json", home),
        ],
        "windsurf" => vec![
            format!("{}/.codeium/windsurf/mcp.json", home),
            format!("{}/.codeium/windsurf/mcp_config.json", home),
        ],
        "cursor" => vec![
            format!("{}/Library/Application Support/Cursor/User/globalStorage/rooveterinaryinc.roo-cline/settings/cline_mcp_settings.json", home),
            format!("{}/Library/Application Support/Cursor/User/globalStorage/saoudrizwan.claude-dev/settings/cline_mcp_settings.json", home),
        ],
        "vscodecopilot" | "vscode" => vec![
            format!("{}/Library/Application Support/Code/User/globalStorage/rooveterinaryinc.roo-cline/settings/cline_mcp_settings.json", home),
            format!("{}/Library/Application Support/Code/User/globalStorage/saoudrizwan.claude-dev/settings/cline_mcp_settings.json", home),
        ],
        "claudecode" => vec![
            format!("{}/Library/Application Support/Claude/claude_desktop_config.json", home),
        ],
        _ => vec![],
    };

    for p in paths {
        if let Ok(content) = fs::read_to_string(&p) {
            if content.contains("cortexast") || content.contains("cortex_get_rules") {
                return true;
            }
        }
    }
    
    false
}

pub fn write_rules_file(project_path: &Path, ide: &str, content: &str) -> Result<()> {
    let file_name = match ide.to_lowercase().as_str() {
        "antigravity" => ".antigravityrules",
        "claudecode" => ".clauderules",
        "codex" => ".codexrules",
        "cursor" => ".cursorrules",
        "droid" => ".droidrules",
        "gemini" => ".geminirules",
        "vscodecopilot" => ".github/copilot-instructions.md",
        "windsurf" => ".windsurfrules",
        _ => ".cortexrules", // generic fallback
    };
    
    let out_path = project_path.join(file_name);
    
    // Ensure parent dir exists (for e.g. .github/copilot-instructions.md)
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    
    fs::write(&out_path, content)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_rules_file_names() {
        let dir = tempdir().unwrap();
        let path = dir.path();

        let ides = vec![
            ("antigravity", ".antigravityrules"),
            ("claudecode", ".clauderules"),
            ("codex", ".codexrules"),
            ("cursor", ".cursorrules"),
            ("droid", ".droidrules"),
            ("gemini", ".geminirules"),
            ("vscodecopilot", ".github/copilot-instructions.md"),
            ("windsurf", ".windsurfrules"),
        ];

        for (ide, expected_filename) in ides {
            write_rules_file(path, ide, "test").unwrap();
            let out = path.join(expected_filename);
            assert!(out.exists(), "{} should exist", expected_filename);
        }
    }
}
