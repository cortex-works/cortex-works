//! cortex_review_diff — structured, token-efficient git diff parser.
//!
//! Converts raw `git diff` output into a compact JSON array that an LLM can
//! scan quickly without wading through unchanged context lines.
//!
//! Output shape:
//! ```json
//! {
//!   "truncated": false,
//!   "total_diff_lines": 142,
//!   "files": [
//!     {
//!       "file": "src/main.rs",
//!       "old_file": "src/main.rs",   // differs on renames
//!       "changes": [
//!         { "type": "add",    "line": 42, "content": "+    let x = 1;" },
//!         { "type": "remove", "line": 41, "content": "-    let x = 0;" },
//!         { "type": "hunk",   "line": 40, "content": "@@ -40,6 +40,6 @@" }
//!       ]
//!     }
//!   ]
//! }
//! ```
//!
//! Context lines (unchanged) are stripped entirely — only `+`, `-`, and `@@`
//! hunk headers survive.  This saves ~70 % of the tokens a raw diff would use.

use serde_json::{json, Value};
use std::process::Command;

/// Hard line limit before we truncate and set `truncated: true`.
const MAX_DIFF_LINES: usize = 2_000;

pub fn run(args: &Value) -> Result<String, String> {
    let staged_only = args
        .get("staged_only")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let cwd = args.get("cwd").and_then(|v| v.as_str());

    // ── 1. Run git diff ──────────────────────────────────────────────────
    let mut cmd = Command::new("git");
    cmd.arg("diff");
    if staged_only {
        cmd.arg("--staged");
    }
    // Unified context = 0 — we don't need context lines for code review.
    // Agents can use cortex_code_explorer to pull surrounding context when needed.
    cmd.args(["--unified=3", "--no-color"]);

    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }

    let output = cmd
        .output()
        .map_err(|e| format!("Failed to run git diff: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("git diff failed: {stderr}"));
    }

    let raw = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = raw.lines().collect();

    // ── 2. Count total diff lines for budget tracking ────────────────────
    let total_diff_lines = lines.len();
    let truncated = total_diff_lines > MAX_DIFF_LINES;
    let working_lines = if truncated {
        &lines[..MAX_DIFF_LINES]
    } else {
        &lines[..]
    };

    // ── 3. Parse into per-file change lists ──────────────────────────────
    let files = parse_diff(working_lines);

    // ── 4. Serialize result ───────────────────────────────────────────────
    let mut result = json!({
        "truncated": truncated,
        "total_diff_lines": total_diff_lines,
        "files": files,
    });

    if truncated {
        result["warning"] = json!(format!(
            "Diff exceeds {MAX_DIFF_LINES} lines. Showing first {MAX_DIFF_LINES} lines only. \
             Use `git diff <file>` with cwd to review individual files."
        ));
    }

    if total_diff_lines == 0 {
        result["message"] = json!("No changes detected (working tree is clean for this scope).");
    }

    serde_json::to_string_pretty(&result).map_err(|e| e.to_string())
}

// ── Diff parser ────────────────────────────────────────────────────────────

#[derive(Default)]
struct FileDiff {
    file: String,
    old_file: String,
    changes: Vec<Value>,
}

fn parse_diff(lines: &[&str]) -> Vec<Value> {
    let mut files: Vec<Value> = Vec::new();
    let mut current: Option<FileDiff> = None;

    // Track current hunk's new-file line counter
    let mut new_line_no: u32 = 0;
    let mut old_line_no: u32 = 0;

    for line in lines {
        if line.starts_with("diff --git ") {
            // Flush previous file
            if let Some(fd) = current.take() {
                files.push(file_diff_to_value(fd));
            }
            // Start a new file entry — name extracted from the `b/` side
            let file_name = extract_b_path(line);
            current = Some(FileDiff {
                file: file_name.clone(),
                old_file: file_name,
                changes: Vec::new(),
            });
            new_line_no = 0;
            old_line_no = 0;
            continue;
        }

        let fd = match current.as_mut() {
            Some(fd) => fd,
            None => continue,
        };

        // ── File rename / path headers ────────────────────────────────
        if let Some(rest) = line.strip_prefix("--- a/") {
            fd.old_file = rest.to_string();
            continue;
        }
        if let Some(rest) = line.strip_prefix("+++ b/") {
            fd.file = rest.to_string();
            continue;
        }
        // Handle /dev/null for new/deleted files
        if *line == "--- /dev/null" || *line == "+++ /dev/null" {
            continue;
        }

        // ── Hunk header ───────────────────────────────────────────────
        if line.starts_with("@@ ") {
            // Parse "@@ -old_start,old_count +new_start,new_count @@"
            if let Some((ol, nl)) = parse_hunk_header(line) {
                old_line_no = ol;
                new_line_no = nl;
            }
            fd.changes.push(json!({
                "type": "hunk",
                "line": new_line_no,
                "content": *line
            }));
            continue;
        }

        // ── Added line ────────────────────────────────────────────────
        if line.starts_with('+') && !line.starts_with("+++") {
            fd.changes.push(json!({
                "type": "add",
                "line": new_line_no,
                "content": *line
            }));
            new_line_no += 1;
            continue;
        }

        // ── Removed line ──────────────────────────────────────────────
        if line.starts_with('-') && !line.starts_with("---") {
            fd.changes.push(json!({
                "type": "remove",
                "line": old_line_no,
                "content": *line
            }));
            old_line_no += 1;
            continue;
        }

        // ── Context line (unchanged) — advance counters, skip output ──
        if line.starts_with(' ') {
            new_line_no += 1;
            old_line_no += 1;
        }
        // Binary/index/mode lines and anything else are silently skipped
    }

    // Flush last file
    if let Some(fd) = current {
        files.push(file_diff_to_value(fd));
    }

    files
}

fn file_diff_to_value(fd: FileDiff) -> Value {
    if fd.old_file != fd.file {
        json!({
            "file":     fd.file,
            "old_file": fd.old_file,
            "changes":  fd.changes,
        })
    } else {
        json!({
            "file":    fd.file,
            "changes": fd.changes,
        })
    }
}

/// Extracts the `b/<path>` portion from a `diff --git a/foo b/foo` line.
fn extract_b_path(line: &str) -> String {
    // Format: "diff --git a/<old> b/<new>"
    // We want the part after the last " b/"
    if let Some(pos) = line.rfind(" b/") {
        line[pos + 3..].to_string()
    } else {
        line.to_string()
    }
}

/// Parses "@@ -old_start[,old_count] +new_start[,new_count] @@" and returns
/// `(old_start, new_start)` as 1-based line numbers.
fn parse_hunk_header(line: &str) -> Option<(u32, u32)> {
    // Example: "@@ -10,6 +10,8 @@ fn foo() {"
    let inner = line.trim_start_matches('@').trim_start_matches(' ');
    let mut parts = inner.split_whitespace();
    let old_part = parts.next()?; // "-10,6"
    let new_part = parts.next()?; // "+10,8"

    let old_start = old_part
        .trim_start_matches('-')
        .split(',')
        .next()?
        .parse::<u32>()
        .ok()?;

    let new_start = new_part
        .trim_start_matches('+')
        .split(',')
        .next()?
        .parse::<u32>()
        .ok()?;

    Some((old_start, new_start))
}
