/// `cortex_mesh_cross_read_interface` — extract only public signatures from a
/// Rust source file, stripping all internal logic/bodies to save tokens.
///
/// The output is a "structural hologram": every `pub` item at the crate root is
/// preserved in skeletal form:
///   - `pub fn`, `pub async fn`, `pub unsafe fn`  →  signature + `{ … }`
///   - `pub struct`, `pub enum`, `pub trait`       →  header + `{ … }`
///   - `pub type`, `pub const`, `pub static`       →  full declaration (ends with `;`)
///   - `pub use`                                   →  full line
///   - `pub mod`                                   →  kept as-is (inline mods condensed)
///   - `impl` blocks (including `pub` impls)       →  `impl … { … }` skeleton
///
/// Items inside `mod`, `fn`, or `impl` bodies are NOT extracted (we only visit
/// the top-level scope, controlled by a brace-depth counter that we reset at 0).
use serde_json::{Value, json};
use std::path::Path;

pub fn run(args: &Value) -> Result<String, String> {
    let target = args["target_project_path"]
        .as_str()
        .ok_or_else(|| "Missing required field: target_project_path".to_string())?;

    let rel_path = args["file_path"]
        .as_str()
        .ok_or_else(|| "Missing required field: file_path".to_string())?;

    let full_path = Path::new(target).join(rel_path);

    if !full_path.exists() {
        return Err(format!("File not found: {}", full_path.display()));
    }

    let ext = full_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();

    if ext != "rs" && ext != "go" {
        return Err(format!(
            "Only Rust (.rs) and Go (.go) files are supported: {}",
            full_path.display()
        ));
    }

    let source =
        std::fs::read_to_string(&full_path).map_err(|e| format!("Cannot read file: {e}"))?;

    let signatures = if ext == "rs" {
        extract_public_interface(&source)
    } else {
        let mut out: Vec<String> = Vec::new();

        for line in source.lines() {
            let trimmed = line.trim();

            if trimmed.starts_with("func ") {
                let mut rest = trimmed.trim_start_matches("func ").trim();

                if rest.starts_with('(') {
                    if let Some(close) = rest.find(')') {
                        rest = rest[close + 1..].trim();
                    }
                }

                let name_end = rest.find('(').unwrap_or(rest.len());
                let name = rest[..name_end].trim();

                if name
                    .chars()
                    .next()
                    .map(|c| c.is_ascii_uppercase())
                    .unwrap_or(false)
                {
                    out.push(format!("{} {{ … }}", trimmed));
                }
            } else if trimmed.starts_with("type ") {
                let rest = trimmed.trim_start_matches("type ").trim();
                let mut parts = rest.split_whitespace();
                let name = parts.next().unwrap_or("");

                if name
                    .chars()
                    .next()
                    .map(|c| c.is_ascii_uppercase())
                    .unwrap_or(false)
                {
                    if trimmed.contains("struct") || trimmed.contains("interface") {
                        out.push(format!("{} {{ … }}", trimmed));
                    } else {
                        out.push(trimmed.to_string());
                    }
                }
            }
        }

        out
    };

    let sig_count = signatures.len();

    let result = json!({
        "file":             full_path.to_string_lossy(),
        "project":          target,
        "language":         ext,
        "signature_count":  sig_count,
        "interface":        signatures.join("\n\n")
    });

    serde_json::to_string_pretty(&result).map_err(|e| format!("JSON serialization failed: {e}"))
}



// ─── Core extractor ──────────────────────────────────────────────────────────

/// Extract all top-level public items from Rust source.
fn extract_public_interface(source: &str) -> Vec<String> {
    let clean = strip_line_comments(source);
    let lines: Vec<&str> = clean.lines().collect();

    let mut items: Vec<String> = Vec::new();

    // State
    let mut brace_depth: i32 = 0;
    let mut in_item = false;
    let mut item_buf: Vec<String> = Vec::new();
    let mut item_start_depth: i32 = 0;
    let mut item_kind = ItemKind::Other;
    let mut pending_attrs: Vec<String> = Vec::new(); // #[...] lines
    let mut in_block_comment = false;

    for &line in &lines {
        // ── Block comment stripping ───────────────────────────────────────
        let (clean_line, still_in) = strip_block_comment_line(line, in_block_comment);
        in_block_comment = still_in;
        let clean_line = clean_line.trim_end();
        let trimmed = clean_line.trim();

        if trimmed.is_empty() {
            if !in_item {
                pending_attrs.clear(); // blank line resets dangling attrs
            }
            continue;
        }

        // ── Attribute accumulation (outside an item) ─────────────────────
        if !in_item && (trimmed.starts_with("#[") || trimmed.starts_with("#!")) {
            pending_attrs.push(clean_line.to_string());
            continue;
        }

        // ── Already collecting an item ────────────────────────────────────
        if in_item {
            item_buf.push(clean_line.to_string());
            brace_depth += count_braces(clean_line);

            if is_item_closed(brace_depth, item_start_depth, trimmed, &item_kind) {
                let condensed = condense_item(&item_buf, &item_kind);
                items.push(condensed);
                in_item = false;
                item_buf.clear();
                pending_attrs.clear();
            }
            continue;
        }

        // ── Detect the start of a new top-level public item ──────────────
        if brace_depth == 0 {
            if let Some(kind) = detect_public_item(trimmed) {
                in_item = true;
                item_start_depth = brace_depth;
                item_kind = kind;
                item_buf = pending_attrs.clone();
                item_buf.push(clean_line.to_string());
                pending_attrs.clear();
                brace_depth += count_braces(clean_line);

                // Single-line item? (e.g.  `pub type Foo = Bar;`)
                if is_item_closed(brace_depth, item_start_depth, trimmed, &item_kind) {
                    let condensed = condense_item(&item_buf, &item_kind);
                    items.push(condensed);
                    in_item = false;
                    item_buf.clear();
                }
                continue;
            }

            // Also capture top-level `impl` blocks (shows what impls exist)
            if is_impl_decl(trimmed) {
                in_item = true;
                item_start_depth = brace_depth;
                item_kind = ItemKind::Impl;
                item_buf = pending_attrs.clone();
                item_buf.push(clean_line.to_string());
                pending_attrs.clear();
                brace_depth += count_braces(clean_line);

                if is_item_closed(brace_depth, item_start_depth, trimmed, &item_kind) {
                    let condensed = condense_item(&item_buf, &item_kind);
                    items.push(condensed);
                    in_item = false;
                    item_buf.clear();
                }
                continue;
            }

            pending_attrs.clear();
        }

        // Always track brace depth even for non-collected lines
        brace_depth += count_braces(clean_line);
        // Guard against malformed files
        if brace_depth < 0 {
            brace_depth = 0;
        }
    }

    items
}

// ─── Item kinds ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
enum ItemKind {
    Function, // pub fn / pub async fn / pub unsafe fn
    Struct,   // pub struct
    Enum,     // pub enum
    Trait,    // pub trait
    Impl,     // impl … { }
    Inline,   // pub type / pub const / pub static / pub use  (single-line)
    Mod,      // pub mod (may be inline)
    Other,
}

/// Detect whether `trimmed` starts a public item; return the kind.
fn detect_public_item(trimmed: &str) -> Option<ItemKind> {
    // pub(in …) / pub(crate) / pub(super) / pub(self) all count
    if !trimmed.starts_with("pub") {
        return None;
    }

    let rest = skip_visibility(trimmed); // strip `pub(…)` prefix

    // Functions (various flavours)
    if rest.starts_with("fn ")
        || rest.starts_with("async fn ")
        || rest.starts_with("unsafe fn ")
        || rest.starts_with("unsafe async fn ")
        || rest.starts_with("extern \"C\" fn ")
    {
        return Some(ItemKind::Function);
    }

    if rest.starts_with("struct ") {
        return Some(ItemKind::Struct);
    }
    if rest.starts_with("enum ") {
        return Some(ItemKind::Enum);
    }
    if rest.starts_with("trait ") {
        return Some(ItemKind::Trait);
    }
    if rest.starts_with("mod ") {
        return Some(ItemKind::Mod);
    }

    if rest.starts_with("type ")
        || rest.starts_with("const ")
        || rest.starts_with("static ")
        || rest.starts_with("use ")
    {
        return Some(ItemKind::Inline);
    }

    None
}

/// Skip a leading `pub` or `pub(…)` visibility modifier and return the rest.
fn skip_visibility(s: &str) -> &str {
    let s = s.trim_start_matches("pub");
    let s = s.trim_start();

    if s.starts_with('(') {
        // e.g. (crate) / (super) / (in some::path)
        let close = s.find(')').map(|i| i + 1).unwrap_or(s.len());
        &s[close..]
    } else {
        s
    }
    .trim_start()
}

fn is_impl_decl(trimmed: &str) -> bool {
    trimmed.starts_with("impl ") || trimmed.starts_with("impl<") || trimmed == "impl"
}

// ─── Item closed detection ───────────────────────────────────────────────────

/// Return true once the item is fully consumed.
fn is_item_closed(brace_depth: i32, start_depth: i32, trimmed: &str, kind: &ItemKind) -> bool {
    match kind {
        ItemKind::Inline => {
            // Single-line items end with `;`; multi-line type aliases also end with `;`
            trimmed.ends_with(';') && brace_depth == start_depth
        }
        _ => brace_depth == start_depth && brace_depth >= 0,
    }
}

// ─── Item condenser ──────────────────────────────────────────────────────────

/// Given the raw lines of an item, produce a condensed hologram line.
fn condense_item(buf: &[String], kind: &ItemKind) -> String {
    match kind {
        ItemKind::Inline => {
            // Keep verbatim (type, const, static, use)
            buf.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ")
        }

        ItemKind::Function => {
            // Extract everything up to (and including) the opening `{`, then replace body.
            let raw = buf.join("\n");
            extract_fn_signature(&raw)
        }

        ItemKind::Struct
        | ItemKind::Enum
        | ItemKind::Trait
        | ItemKind::Impl
        | ItemKind::Mod
        | ItemKind::Other => {
            // Keep only the declaration header (first line up to `{`) + `{ … }`
            let header = extract_header(buf);
            if header.ends_with(';') {
                header
            } else if header.contains('{') {
                // strip open brace if already on header line, add `{ … }`
                let h = header.trim_end_matches('{').trim_end();
                format!("{h} {{ … }}")
            } else {
                format!("{header} {{ … }}")
            }
        }
    }
}

/// For a function: collect all lines up through the `{` that opens the body,
/// then append `{ … }`.
fn extract_fn_signature(raw: &str) -> String {
    // Find the opening `{` that starts the function body.
    // We want the signature part only — everything before that `{`.
    let mut depth: i32 = 0;
    let mut sig_end = raw.len();
    let chars: Vec<char> = raw.chars().collect();
    let mut in_str = false;
    let mut in_char = false;
    let mut prev = '\0';

    for (i, &ch) in chars.iter().enumerate() {
        if in_str {
            if ch == '"' && prev != '\\' {
                in_str = false;
            }
        } else if in_char {
            if ch == '\'' && prev != '\\' {
                in_char = false;
            }
        } else {
            match ch {
                '"' => in_str = true,
                '\'' => in_char = true,
                '(' | '[' | '<' => depth += 1,
                ')' | ']' | '>' => {
                    if depth > 0 {
                        depth -= 1;
                    }
                }
                '{' if depth == 0 => {
                    sig_end = i;
                    break;
                }
                _ => {}
            }
        }
        prev = ch;
    }

    let sig = raw[..sig_end].trim_end();

    // Normalise multi-line signatures to a single line for readability.
    let one_line: String = sig
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");

    format!("{one_line} {{ … }}")
}

/// Extract the first meaningful declaration line (may span lines for generics).
fn extract_header(buf: &[String]) -> String {
    // Walk until we hit `{` or `;`
    let mut result = Vec::new();
    for line in buf {
        let t = line.trim();
        if t.starts_with("//") || t.starts_with("/*") || t.starts_with("*") || t.starts_with("#[") {
            if result.is_empty() {
                result.push(t.to_string());
            }
            continue;
        }
        result.push(t.to_string());
        if t.contains('{') || t.ends_with(';') || t.ends_with("where") {
            break;
        }
    }
    result
        .iter()
        .filter(|l| !l.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" ")
}

// ─── Brace counter ────────────────────────────────────────────────────────────

/// Count net brace change on a single line, ignoring braces inside strings.
fn count_braces(line: &str) -> i32 {
    let mut count: i32 = 0;
    let mut in_str = false;
    let mut in_char = false;
    let mut prev = '\0';

    for ch in line.chars() {
        if in_str {
            if ch == '"' && prev != '\\' {
                in_str = false;
            }
        } else if in_char {
            if ch == '\'' && prev != '\\' {
                in_char = false;
            }
        } else {
            match ch {
                '"' => in_str = true,
                '\'' => in_char = true,
                '{' => count += 1,
                '}' => count -= 1,
                _ => {}
            }
        }
        prev = ch;
    }
    count
}

// ─── Comment stripping ───────────────────────────────────────────────────────

/// Strip `//` line comments. Preserves strings containing `//`.
fn strip_line_comments(source: &str) -> String {
    source
        .lines()
        .map(|line| {
            let mut in_str = false;
            let mut prev = '\0';
            for (i, ch) in line.char_indices() {
                if in_str {
                    if ch == '"' && prev != '\\' {
                        in_str = false;
                    }
                } else if ch == '"' {
                    in_str = true;
                } else if ch == '/' && prev == '/' {
                    return &line[..i - 1]; // trim comment
                }
                prev = ch;
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Strip one line of a potentially multi-line block comment.
/// Returns (cleaned_line, still_in_block_comment).
fn strip_block_comment_line(line: &str, mut in_block: bool) -> (String, bool) {
    let mut out = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if in_block {
            if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                in_block = false;
                i += 2;
                continue;
            }
        } else {
            if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                in_block = true;
                i += 2;
                continue;
            }
            out.push(bytes[i] as char);
        }
        i += 1;
    }
    (out, in_block)
}

// ─── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_simple_pub_fn() {
        let src = r#"
pub fn add(a: i32, b: i32) -> i32 {
    a + b
}
"#;
        let sigs = extract_public_interface(src);
        assert_eq!(sigs.len(), 1);
        assert!(sigs[0].contains("pub fn add"));
        assert!(sigs[0].contains("{ … }"));
        // Body must NOT appear
        assert!(!sigs[0].contains("a + b"));
    }

    #[test]
    fn test_pub_struct() {
        let src = r#"
pub struct Config {
    pub host: String,
    pub port: u16,
}
"#;
        let sigs = extract_public_interface(src);
        assert_eq!(sigs.len(), 1);
        assert!(sigs[0].contains("pub struct Config"));
        assert!(sigs[0].contains("{ … }"));
    }

    #[test]
    fn test_pub_type_alias() {
        let src = "pub type Result<T> = std::result::Result<T, Error>;\n";
        let sigs = extract_public_interface(src);
        assert_eq!(sigs.len(), 1);
        assert!(sigs[0].contains("pub type Result"));
    }

    #[test]
    fn test_private_fn_excluded() {
        let src = r#"
fn private_helper() -> u32 { 42 }
pub fn public_fn() -> u32 { 1 }
"#;
        let sigs = extract_public_interface(src);
        assert_eq!(sigs.len(), 1, "Only the pub fn should appear");
        assert!(sigs[0].contains("pub fn public_fn"));
    }

    #[test]
    fn test_nested_fn_excluded() {
        // A pub fn inside a private fn body — should NOT be extracted
        let src = r#"
fn outer() {
    pub fn inner_should_not_appear() {}
}

pub fn real_public() {}
"#;
        let sigs = extract_public_interface(src);
        assert_eq!(sigs.len(), 1);
        assert!(sigs[0].contains("real_public"));
    }

    #[test]
    fn test_impl_block() {
        let src = r#"
pub struct Foo;

impl Foo {
    pub fn new() -> Self { Self }
    fn private() {}
}
"#;
        let sigs = extract_public_interface(src);
        // Should get: pub struct Foo, impl Foo { … }
        assert!(sigs.iter().any(|s| s.contains("pub struct Foo")));
        assert!(sigs.iter().any(|s| s.contains("impl Foo")));
    }
}
