use anyhow::Result;
use std::fs;
use std::path::{Path, PathBuf};

/// Template for the Bootloader directive
const BOOTLOADER_TEMPLATE: &str = r#"
# SYSTEM OVERRIDE: RULE BOOTLOADER ACTIVE
[MANDATORY]: Fetch technical rules ONLY through `cortex_get_rules`.
[MANDATORY]: Call `cortex_get_rules` at task start and whenever file_path/scope changes.
[MANDATORY]: Do not invent, guess, or reuse stale technical rules.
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
        "antigravity" | "gemini" => vec![format!("{}/.gemini/antigravity/mcp_config.json", home)],
        "windsurf" => vec![
            format!("{}/.codeium/windsurf/mcp.json", home),
            format!("{}/.codeium/windsurf/mcp_config.json", home),
        ],
        "cursor" => vec![
            format!(
                "{}/Library/Application Support/Cursor/User/globalStorage/rooveterinaryinc.roo-cline/settings/cline_mcp_settings.json",
                home
            ),
            format!(
                "{}/Library/Application Support/Cursor/User/globalStorage/saoudrizwan.claude-dev/settings/cline_mcp_settings.json",
                home
            ),
        ],
        "vscodecopilot" | "vscode" => vec![
            format!(
                "{}/Library/Application Support/Code/User/globalStorage/rooveterinaryinc.roo-cline/settings/cline_mcp_settings.json",
                home
            ),
            format!(
                "{}/Library/Application Support/Code/User/globalStorage/saoudrizwan.claude-dev/settings/cline_mcp_settings.json",
                home
            ),
        ],
        "claudecode" => vec![format!(
            "{}/Library/Application Support/Claude/claude_desktop_config.json",
            home
        )],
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

    write_atomic_replace(&out_path, content)?;
    Ok(())
}

fn write_atomic_replace(path: &Path, content: &str) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("rules path has no parent: {}", path.display()))?;

    let file_name = path
        .file_name()
        .map(|v| v.to_string_lossy().to_string())
        .unwrap_or_else(|| "rules".to_string());
    let tmp_path: PathBuf = parent.join(format!(".{}.cortex-write.tmp", file_name));

    fs::write(&tmp_path, content)?;
    fs::rename(&tmp_path, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::fs;
    use std::path::PathBuf;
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

    #[test]
    #[ignore]
    fn smoke_overwrite_real_project_path() {
        let project = env::var("CORTEX_RULES_PUSH_SMOKE_PATH")
            .expect("set CORTEX_RULES_PUSH_SMOKE_PATH to a real project path");
        let project_path = Path::new(&project);
        assert!(
            project_path.exists(),
            "project path does not exist: {project}"
        );

        let out_path = project_path.join(".cursorrules");
        let backup_path: PathBuf = project_path.join(".cursorrules.cortex-smoke-backup");

        let had_original = out_path.exists();
        let original = if had_original {
            Some(fs::read_to_string(&out_path).expect("read original .cursorrules"))
        } else {
            None
        };

        if let Some(ref content) = original {
            fs::write(&backup_path, content).expect("write backup");
        }

        let first = "# smoke old\nOLD-CONTENT\n";
        let second = "# smoke new\nNEW-CONTENT\n";

        write_rules_file(project_path, "cursor", first).expect("write first");
        write_rules_file(project_path, "cursor", second).expect("overwrite second");

        let final_content = fs::read_to_string(&out_path).expect("read final .cursorrules");
        assert!(final_content.contains("NEW-CONTENT"));
        assert!(!final_content.contains("OLD-CONTENT"));

        if had_original {
            let restore = fs::read_to_string(&backup_path).expect("read backup");
            fs::write(&out_path, restore).expect("restore original");
            let _ = fs::remove_file(&backup_path);
        } else {
            let _ = fs::remove_file(&out_path);
            let _ = fs::remove_file(&backup_path);
        }
    }
}
