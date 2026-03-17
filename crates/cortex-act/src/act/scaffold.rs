//! # Legacy Whisperer — AST-Aware Bulk Scaffolding (Phase 31)
//!
//! | Tool                     | What it does                                         |
//! |--------------------------|------------------------------------------------------|
//! | `cortex_act_bulk_scaffold` | Bulk-generate typed data models from JSON definitions |
//!                               and inject them into a target source file.           |
//!
//! Supported languages: `rust`, `typescript`, `dart`, `python`.
//! Model types:         `struct`, `class`, `interface`.

use anyhow::{bail, Result};
use serde_json::Value;
use std::fs;
use std::path::Path;

// ── Public entry-point ────────────────────────────────────────────────────────

pub fn bulk_scaffold(args: &Value) -> Result<String, String> {
    let file_path = args
        .get("file_path")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or("'file_path' is required")?;
    let language = args
        .get("language")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or("'language' is required")?;
    let models = args
        .get("models")
        .and_then(|v| v.as_array())
        .ok_or("'models' must be a non-empty array")?;

    if models.is_empty() {
        return Err("'models' array is empty — nothing to scaffold".to_string());
    }

    run_bulk_scaffold(file_path, language, models)
        .map_err(|e| format!("cortex_act_bulk_scaffold failed: {e}"))
}

// ── Implementation ────────────────────────────────────────────────────────────

fn run_bulk_scaffold(file_path: &str, language: &str, models: &[Value]) -> Result<String> {
    validate_language(language)?;

    // Read existing file content (or start with empty string for new files).
    let path = Path::new(file_path);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let existing = if path.exists() {
        fs::read_to_string(path)?
    } else {
        String::new()
    };

    // Generate code for each model.
    let mut blocks: Vec<String> = Vec::with_capacity(models.len());
    let mut names: Vec<String> = Vec::with_capacity(models.len());

    for model in models {
        let name = model
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("Each model must have a 'name' field"))?;
        let model_type = model
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("struct");
        let fields = model
            .get("fields")
            .and_then(|v| v.as_array())
            .map(|a| a.as_slice())
            .unwrap_or(&[]);

        skip_if_duplicate(&existing, name, language)?;

        let block = generate_model(language, model_type, name, fields)?;
        names.push(name.to_string());
        blocks.push(block);
    }

    // Assemble the new content: existing (if any) + a blank separator + all blocks.
    let separator = if existing.is_empty() {
        String::new()
    } else if existing.ends_with("\n\n") {
        String::new()
    } else if existing.ends_with('\n') {
        "\n".to_string()
    } else {
        "\n\n".to_string()
    };

    let suffix = blocks.join("\n");
    let new_content = format!("{existing}{separator}{suffix}");
    fs::write(path, &new_content)?;

    let count = names.len();
    let names_list = names.join(", ");
    Ok(format!(
        "Scaffolded {count} model(s) into '{file_path}' ({language}): {names_list}."
    ))
}

// ── Duplicate guard ───────────────────────────────────────────────────────────

/// Return an error if a definition for `name` already exists in the file so the
/// tool never silently clobbers hand-written code.
fn skip_if_duplicate(existing: &str, name: &str, language: &str) -> Result<()> {
    // Lightweight heuristic: look for the definition keyword immediately before the name.
    let pattern: String = match language {
        "rust"       => format!("struct {name}"),
        "typescript" => format!("interface {name}"),
        "dart"       => format!("class {name}"),
        "python"     => format!("class {name}"),
        _            => format!("{name}"),
    };
    if existing.contains(&pattern) {
        bail!(
            "Definition for '{name}' already exists in the target file. \
             Remove or rename the existing definition before scaffolding."
        );
    }
    Ok(())
}

// ── Language validators ───────────────────────────────────────────────────────

fn validate_language(lang: &str) -> Result<()> {
    match lang {
        "rust" | "typescript" | "dart" | "python" => Ok(()),
        other => bail!(
            "Unsupported language '{}'. Supported: rust, typescript, dart, python.",
            other
        ),
    }
}

// ── Per-language code generators ──────────────────────────────────────────────

fn generate_model(language: &str, model_type: &str, name: &str, fields: &[Value]) -> Result<String> {
    match language {
        "rust"       => gen_rust(model_type, name, fields),
        "typescript" => gen_typescript(model_type, name, fields),
        "dart"       => gen_dart(model_type, name, fields),
        "python"     => gen_python(model_type, name, fields),
        _            => unreachable!("validated above"),
    }
}

// ── Rust ─────────────────────────────────────────────────────────────────────

fn gen_rust(model_type: &str, name: &str, fields: &[Value]) -> Result<String> {
    // For Rust everything becomes a `struct`; `class` / `interface` are mapped to struct too.
    let _ = model_type; // intentionally ignored; Rust has no class/interface keyword.

    let mut lines = Vec::new();
    lines.push(format!("#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]"));
    lines.push(format!("pub struct {name} {{"));

    for field in fields {
        let (fname, ftype, desc) = extract_field(field)?;
        if let Some(d) = desc {
            lines.push(format!("    /// {d}"));
        }
        // Map common JSON/TS types to idiomatic Rust.
        let rust_type = map_to_rust_type(&ftype);
        lines.push(format!("    pub {fname}: {rust_type},"));
    }

    lines.push("}".to_string());
    lines.push(String::new()); // trailing newline
    Ok(lines.join("\n"))
}

fn map_to_rust_type(t: &str) -> String {
    match t.to_lowercase().trim() {
        "string" | "str"       => "String".to_string(),
        "int" | "integer" | "i64" | "i32" => "i64".to_string(),
        "float" | "f64" | "f32" | "number" => "f64".to_string(),
        "bool" | "boolean"     => "bool".to_string(),
        "datetime" | "date"    => "String".to_string(), // serde-parseable ISO string
        other                  => {
            // Capitalise first letter for custom types; wrap Vec/Option as-is.
            let mut c = other.chars();
            match c.next() {
                None    => String::new(),
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            }
        }
    }
}

// ── TypeScript ───────────────────────────────────────────────────────────────

fn gen_typescript(model_type: &str, name: &str, fields: &[Value]) -> Result<String> {
    // Prefer `interface` for pure data shapes; `class` for runtime objects.
    let keyword = match model_type {
        "class"     => "class",
        "struct" | "interface" | _ => "interface",
    };

    let mut lines = Vec::new();
    lines.push(format!("export {keyword} {name} {{"));

    for field in fields {
        let (fname, ftype, desc) = extract_field(field)?;
        if let Some(d) = desc {
            lines.push(format!("  /** {d} */"));
        }
        let ts_type = map_to_ts_type(&ftype);
        lines.push(format!("  {fname}: {ts_type};"));
    }

    lines.push("}".to_string());
    lines.push(String::new());
    Ok(lines.join("\n"))
}

fn map_to_ts_type(t: &str) -> String {
    match t.to_lowercase().trim() {
        "string" | "str" | "text" | "datetime" | "date" => "string".to_string(),
        "int" | "integer" | "i64" | "i32" | "float" | "f64" | "f32" | "number" => {
            "number".to_string()
        }
        "bool" | "boolean" => "boolean".to_string(),
        other => {
            let mut c = other.chars();
            match c.next() {
                None    => String::new(),
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            }
        }
    }
}

// ── Dart ─────────────────────────────────────────────────────────────────────

fn gen_dart(model_type: &str, name: &str, fields: &[Value]) -> Result<String> {
    let _ = model_type; // Dart uses `class` for everything.

    let mut lines = Vec::new();
    lines.push(format!("class {name} {{"));

    // Field declarations
    for field in fields {
        let (fname, ftype, desc) = extract_field(field)?;
        if let Some(d) = desc {
            lines.push(format!("  // {d}"));
        }
        let dart_type = map_to_dart_type(&ftype);
        lines.push(format!("  final {dart_type} {fname};"));
    }

    lines.push(String::new());

    // Constructor
    let ctor_params: Vec<String> = fields
        .iter()
        .filter_map(|f| f.get("name").and_then(|v| v.as_str()))
        .map(|n| format!("    required this.{n},"))
        .collect();

    lines.push(format!("  const {name}({{"));
    lines.extend(ctor_params);
    lines.push("  });".to_string());

    // fromJson factory
    lines.push(String::new());
    lines.push(format!("  factory {name}.fromJson(Map<String, dynamic> json) {{"));
    lines.push(format!("    return {name}("));
    for field in fields {
        let (fname, ftype, _) = extract_field(field)?;
        let dart_type = map_to_dart_type(&ftype);
        lines.push(format!(
            "      {fname}: json['{fname}'] as {dart_type},",
        ));
    }
    lines.push("    );".to_string());
    lines.push("  }".to_string());

    // toJson
    lines.push(String::new());
    lines.push("  Map<String, dynamic> toJson() => {".to_string());
    for field in fields {
        let (fname, _, _) = extract_field(field)?;
        lines.push(format!("    '{fname}': {fname},"));
    }
    lines.push("  };".to_string());

    lines.push("}".to_string());
    lines.push(String::new());
    Ok(lines.join("\n"))
}

fn map_to_dart_type(t: &str) -> String {
    match t.to_lowercase().trim() {
        "string" | "str" | "text" | "datetime" | "date" => "String".to_string(),
        "int" | "integer" | "i64" | "i32"               => "int".to_string(),
        "float" | "f64" | "f32" | "number"              => "double".to_string(),
        "bool" | "boolean"                               => "bool".to_string(),
        other => {
            let mut c = other.chars();
            match c.next() {
                None    => String::new(),
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            }
        }
    }
}

// ── Python ───────────────────────────────────────────────────────────────────

fn gen_python(model_type: &str, name: &str, fields: &[Value]) -> Result<String> {
    let _ = model_type; // Python uses `class` for everything.

    // Emit a `dataclasses.dataclass`-flavoured class; works for class and struct alike.
    let mut lines = Vec::new();
    lines.push("from dataclasses import dataclass".to_string());
    lines.push(String::new());
    lines.push("@dataclass".to_string());
    lines.push(format!("class {name}:"));

    if fields.is_empty() {
        lines.push("    pass".to_string());
    } else {
        for field in fields {
            let (fname, ftype, desc) = extract_field(field)?;
            if let Some(d) = desc {
                lines.push(format!("    # {d}"));
            }
            let py_type = map_to_python_type(&ftype);
            lines.push(format!("    {fname}: {py_type}"));
        }
    }

    lines.push(String::new());
    Ok(lines.join("\n"))
}

fn map_to_python_type(t: &str) -> String {
    match t.to_lowercase().trim() {
        "string" | "str" | "text"                       => "str".to_string(),
        "int" | "integer" | "i64" | "i32"               => "int".to_string(),
        "float" | "f64" | "f32" | "number"              => "float".to_string(),
        "bool" | "boolean"                               => "bool".to_string(),
        "datetime" | "date"                              => "str".to_string(),
        other => {
            let mut c = other.chars();
            match c.next() {
                None    => String::new(),
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            }
        }
    }
}

// ── Field extractor ───────────────────────────────────────────────────────────

/// Pull `(name, type, Option<description>)` out of a field JSON object.
fn extract_field(field: &Value) -> Result<(String, String, Option<String>)> {
    let name = field
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("Each field must have a 'name'"))?
        .to_string();
    let ftype = field
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("String")
        .to_string();
    let desc = field
        .get("description")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    Ok((name, ftype, desc))
}
