use anyhow::{Context, Result};
use std::path::Path;
use tree_sitter::{Language, Node, Parser};

#[derive(Debug)]
pub struct DataEdit {
    pub target: String, // e.g., "$.paths['/users'].get"
    pub action: String, // "set", "delete"
    pub value: Option<String>,
}

pub fn apply_data_edits(file_path: &Path, edits: Vec<DataEdit>) -> Result<String> {
    let source_bytes = std::fs::read(file_path).context("Failed to read original source")?;
    let mut current_source = String::from_utf8_lossy(&source_bytes).into_owned();

    let ext = file_path.extension().and_then(|e| e.to_str()).unwrap_or("");

    // Use Language::from(LanguageFn) — the correct API for tree-sitter >= 0.24
    // For toml (depends on tree-sitter 0.20.x), use transmute_copy since Language is private
    let lang: Language = match ext {
        "json" => Language::from(tree_sitter_json::LANGUAGE),
        "yaml" | "yml" => Language::from(tree_sitter_yaml::LANGUAGE),
        "toml" => {
            let l = tree_sitter_toml::language();
            // Safety: tree_sitter_0_20::Language and tree_sitter_0_26::Language
            // share identical layout: newtype(*const TSLanguage). ABI 13 is
            // within tree-sitter 0.26's accepted range [13..=14].
            unsafe { std::mem::transmute_copy::<_, Language>(&l) }
        }
        _ => anyhow::bail!("Unsupported file type for data graph editor: {}", ext),
    };

    let mut operations = Vec::new();

    for edit in edits {
        // We pass &lang to avoid move
        let (start, end) = find_node_range(&current_source, &lang, ext, &edit.target)?;
        operations.push((start, end, edit));
    }

    // Sort descending (Bottom-Up) to preserve byte offsets
    operations.sort_by(|a, b| b.0.cmp(&a.0));

    // Apply edits in-memory
    for (start, end, edit) in operations {
        let prefix = &current_source[..start];
        let suffix = &current_source[end..];
        let replacement = match edit.action.as_str() {
            "delete" => "".to_string(),
            "replace" | "set" => {
                let raw = edit.value.clone().unwrap_or_default();
                // For JSON files, ensure the replacement is a valid JSON token.
                // A bare string like `Hacked by Cortex` would produce invalid JSON;
                // coerce_json_value wraps it in quotes and escapes inner quotes/backslashes.
                if ext == "json" {
                    coerce_json_value(&raw)
                } else {
                    raw
                }
            }
            _ => anyhow::bail!("Unknown action: {}", edit.action),
        };
        current_source = format!("{}{}{}", prefix, replacement, suffix);
    }

    std::fs::write(file_path, &current_source).context("Failed to write to file")?;
    Ok(current_source)
}



/// Parse a simple JSONPath-like string into segments
/// Coerce a user-supplied value string into a valid JSON token.
///
/// Rules (applied in order):
///  1. JSON literal (`true`, `false`, `null`) → pass through unchanged.
///  2. Already a properly quoted JSON string (starts and ends with `"`) → pass through.
///  3. Parses as a finite f64 (JSON number) → pass through.
///  4. Starts with `{` or `[` (JSON object / array) → pass through.
///  5. Anything else → treat as a plain text string: escape `\` and `"`, then wrap in `"\u2026"`.
fn coerce_json_value(val: &str) -> String {
    let t = val.trim();
    // JSON literals
    if matches!(t, "true" | "false" | "null") {
        return t.to_string();
    }
    // Already a quoted JSON string
    if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 {
        return t.to_string();
    }
    // JSON number
    if !t.is_empty() && t.parse::<f64>().is_ok() {
        return t.to_string();
    }
    // JSON object or array passthrough
    if t.starts_with('{') || t.starts_with('[') {
        return t.to_string();
    }
    // Plain string: escape backslashes and double-quotes, then wrap
    let escaped = t.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{}\"", escaped)
}

fn parse_path(target: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut in_quote = false;

    let target = target.strip_prefix('$').unwrap_or(target);

    for c in target.chars() {
        match c {
            '\'' | '"' => in_quote = !in_quote,
            '.' if !in_quote => {
                if !current.is_empty() {
                    segments.push(current.clone());
                    current.clear();
                }
            }
            '[' if !in_quote => {
                if !current.is_empty() {
                    segments.push(current.clone());
                    current.clear();
                }
            }
            ']' if !in_quote => {
                if !current.is_empty() {
                    segments.push(current.clone());
                    current.clear();
                }
            }
            _ => {
                if !in_quote || (c != '\'' && c != '"') {
                    current.push(c);
                }
            }
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }
    segments
}



fn find_node_range(
    source: &str,
    lang: &Language,
    ext: &str,
    target: &str,
) -> Result<(usize, usize)> {
    let mut parser = Parser::new();
    parser
        .set_language(lang)
        .context("Failed to set language")?;
    let tree = parser
        .parse(source, None)
        .context("Failed to parse data file")?;
    let root = tree.root_node();

    let segments = parse_path(target);
    if segments.is_empty() {
        return Ok((root.start_byte(), root.end_byte()));
    }

    let mut current_node = root;

    for seg in &segments {
        // Detect numeric index (array access)
        let maybe_index: Option<usize> = seg.parse().ok();

        let mut found = false;
        let mut cursor = current_node.walk();
        let children: Vec<Node> = current_node.children(&mut cursor).collect();

        for child in &children {
            // ── JSON ──────────────────────────────────────────────────────
            if ext == "json" {
                if child.kind() == "pair" {
                    if let Some(kn) = child.child_by_field_name("key") {
                        let kt = source[kn.start_byte()..kn.end_byte()].trim_matches('"');
                        if kt == seg.as_str() {
                            current_node = child.child_by_field_name("value").unwrap_or(*child);
                            found = true;
                            break;
                        }
                    }
                }
                // Array index: collect `value` children of an `array` node
                if child.kind() == "array" {
                    if let Some(idx) = maybe_index {
                        let mut arr_cursor = child.walk();
                        let items: Vec<Node> = child
                            .children(&mut arr_cursor)
                            .filter(|n| n.kind() != "," && n.kind() != "[" && n.kind() != "]")
                            .collect();
                        if let Some(&item) = items.get(idx) {
                            current_node = item;
                            found = true;
                            break;
                        }
                    }
                }
            // ── YAML ──────────────────────────────────────────────────────
            } else if ext == "yaml" || ext == "yml" {
                if child.kind() == "block_mapping_pair" || child.kind() == "flow_pair" {
                    if let Some(kn) = child.child_by_field_name("key") {
                        let kt =
                            source[kn.start_byte()..kn.end_byte()].trim_matches(&['"', '\''][..]);
                        if kt == seg.as_str() {
                            current_node = child.child_by_field_name("value").unwrap_or(*child);
                            found = true;
                            break;
                        }
                    }
                }
                // Sequence index
                if child.kind() == "block_sequence" || child.kind() == "flow_sequence" {
                    if let Some(idx) = maybe_index {
                        let mut seq_cursor = child.walk();
                        let items: Vec<Node> = child
                            .children(&mut seq_cursor)
                            .filter(|n| {
                                n.kind() == "block_sequence_item"
                                    || n.kind() == "flow_node"
                                    || n.kind() == "block_mapping"
                            })
                            .collect();
                        if let Some(&item) = items.get(idx) {
                            current_node = item;
                            found = true;
                            break;
                        }
                    }
                }
            // ── TOML ──────────────────────────────────────────────────────
            } else if ext == "toml" {
                if child.kind() == "pair" {
                    if let Some(kn) = child.child(0) {
                        let kt =
                            source[kn.start_byte()..kn.end_byte()].trim_matches(&['"', '\''][..]);
                        if kt == seg.as_str() {
                            current_node = child.child(2).unwrap_or(*child);
                            found = true;
                            break;
                        }
                    }
                }
            }
        }

        if !found {
            // Try deep search as fallback
            if let Some(n) = search_segment_deep(current_node, source, ext, seg.as_str()) {
                current_node = n;
                found = true;
            }
        }

        if !found {
            anyhow::bail!("Path segment '{}' not found in '{}'", seg, target);
        }
    }

    Ok((current_node.start_byte(), current_node.end_byte()))
}

fn search_segment_deep<'a>(node: Node<'a>, source: &str, ext: &str, seg: &str) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if ext == "json" {
            if child.kind() == "pair" {
                if let Some(kn) = child.child_by_field_name("key") {
                    let key_text = &source[kn.start_byte()..kn.end_byte()];
                    let kt = key_text.trim_matches('"');
                    if kt == seg {
                        return child.child_by_field_name("value").or(Some(child));
                    }
                }
            }
        } else if ext == "yaml" || ext == "yml" {
            if child.kind() == "block_mapping_pair" || child.kind() == "flow_pair" {
                if let Some(kn) = child.child_by_field_name("key") {
                    let key_text = &source[kn.start_byte()..kn.end_byte()];
                    let kt = key_text.trim_matches(&['"', '\''][..]);
                    if kt == seg {
                        return child.child_by_field_name("value").or(Some(child));
                    }
                }
            }
        } else if ext == "toml" {
            if child.kind() == "pair" {
                if let Some(kn) = child.child(0) {
                    let key_text = &source[kn.start_byte()..kn.end_byte()];
                    let kt = key_text.trim_matches(&['"', '\''][..]);
                    if kt == seg {
                        return child.child(2).or(Some(child));
                    }
                }
            }
        }
        if let Some(deeper) = search_segment_deep(child, source, ext, seg) {
            return Some(deeper);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::coerce_json_value;

    #[test]
    fn plain_string_gets_quoted() {
        assert_eq!(coerce_json_value("Hacked by Cortex"), r#""Hacked by Cortex""#);
    }

    #[test]
    fn string_with_quotes_is_escaped() {
        assert_eq!(coerce_json_value(r#"say "hello""#), r#""say \"hello\"""#);
    }

    #[test]
    fn json_literals_pass_through() {
        assert_eq!(coerce_json_value("true"), "true");
        assert_eq!(coerce_json_value("false"), "false");
        assert_eq!(coerce_json_value("null"), "null");
    }

    #[test]
    fn numbers_pass_through() {
        assert_eq!(coerce_json_value("42"), "42");
        assert_eq!(coerce_json_value("3.14"), "3.14");
        assert_eq!(coerce_json_value("-7"), "-7");
    }

    #[test]
    fn already_quoted_string_passes_through() {
        assert_eq!(coerce_json_value(r#""already quoted""#), r#""already quoted""#);
    }

    #[test]
    fn json_object_passes_through() {
        assert_eq!(coerce_json_value(r#"{"key": 1}"#), r#"{"key": 1}"#);
    }

    #[test]
    fn json_array_passes_through() {
        assert_eq!(coerce_json_value("[1, 2, 3]"), "[1, 2, 3]");
    }
}


