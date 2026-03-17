//! cortex_test_runner — autonomous TDD test executor with clean failure extraction.
//!
//! Executes any test command, strips ANSI noise, extracts only failure summaries
//! and assertion mismatches, and returns a compact JSON object. This keeps the
//! LLM context window clean during iterative TDD cycles.
//!
//! ## Failure extraction heuristics
//! Looks for lines that signal test failures across common frameworks:
//! - Rust/cargo: `FAILED`, `panicked at`, `assertion`, `error[E`, `thread '`
//! - Jest/Vitest: `✕`, `✗`, `FAIL`, `expect(`, `● `, `Error:`
//! - pytest: `FAILED`, `AssertionError`, `E   `, `ERRORS`
//! - Go: `--- FAIL`, `FAIL\t`

use anyhow::Result;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::OnceLock;

// ── ANSI stripping ────────────────────────────────────────────────────────────

fn ansi_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        // Matches ESC + CSI sequences (colors, cursor moves, etc.)
        Regex::new(r"\x1b\[[0-9;]*[A-Za-z]|\x1b\][^\x07]*\x07|\x1b[^[\\]]")
            .expect("ANSI regex compile failed")
    })
}

fn strip_ansi(s: &str) -> String {
    ansi_re().replace_all(s, "").to_string()
}

// ── Failure line detection ────────────────────────────────────────────────────

fn failure_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?ix)
            FAILED |
            panicked\ at |
            assertion |
            thread\ ' |
            error\[E |
            ^E\ + |
            ---\ FAIL |
            FAIL\t |
            ●\ |
            ✕|✗|ERRORS |
            expect\( |
            AssertionError",
        )
        .expect("failure regex compile failed")
    })
}

/// Extract the most informative lines from raw (ANSI-stripped) output.
/// Returns at most `max_chars` characters of failure context.
fn extract_failures(output: &str, max_chars: usize) -> String {
    let re = failure_re();

    // Sliding window: when we hit a failure-signal line, grab ±5 surrounding lines.
    let lines: Vec<&str> = output.lines().collect();
    let mut included: Vec<bool> = vec![false; lines.len()];

    for (i, line) in lines.iter().enumerate() {
        if re.is_match(line) {
            let start = i.saturating_sub(2);
            let end = (i + 8).min(lines.len());
            for j in start..end {
                included[j] = true;
            }
        }
    }

    let extracted: Vec<&str> = lines
        .iter()
        .zip(included.iter())
        .filter_map(|(line, &inc)| if inc { Some(*line) } else { None })
        .collect();

    if extracted.is_empty() {
        // Fallback: last 60 lines of output
        let tail: Vec<&str> = lines.iter().rev().take(60).copied().collect();
        let text = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
        return if text.len() > max_chars {
            format!("...(truncated)\n{}", &text[text.len() - max_chars..])
        } else {
            text
        };
    }

    let text = extracted.join("\n");
    if text.len() > max_chars {
        format!("...(truncated)\n{}", &text[text.len() - max_chars..])
    } else {
        text
    }
}

// ── Public entry point ────────────────────────────────────────────────────────

/// Called by `dispatch.rs` for `cortex_test_runner` tool calls.
pub fn run(args: &Value) -> Result<String> {
    let test_command = args
        .get("test_command")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'test_command' required"))?;

    let cwd = args.get("cwd").and_then(|v| v.as_str());
    let timeout_secs = args
        .get("timeout_secs")
        .and_then(|v| v.as_u64())
        .unwrap_or(120);

    // Reuse the shell_exec timeout machinery — avoids duplicating thread/kill logic.
    let shell_result = crate::act::shell_exec::run_sync(test_command, cwd, timeout_secs)
        .map_err(|e| anyhow::anyhow!("Failed to spawn test command: {}", e))?;

    let combined_raw = format!("{}\n{}", shell_result.stdout, shell_result.stderr);
    let combined = strip_ansi(&combined_raw);

    let exit_code = shell_result.exit_code.unwrap_or(-1);
    let passed = exit_code == 0 && !shell_result.timed_out;

    let result = if passed {
        // Passed: return a light summary (last 10 lines).
        let summary: String = combined
            .lines()
            .filter(|l| !l.trim().is_empty())
            .rev()
            .take(10)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");

        json!({
            "passed": true,
            "exit_code": exit_code,
            "summary": summary,
        })
    } else {
        // Failed: extract concise failure block.
        let failures = if shell_result.timed_out {
            format!(
                "Test command timed out after {} seconds. Partial output:\n{}",
                timeout_secs,
                extract_failures(&combined, 2000)
            )
        } else {
            extract_failures(&combined, 2000)
        };

        json!({
            "passed": false,
            "exit_code": exit_code,
            "timed_out": shell_result.timed_out,
            "failures": failures,
        })
    };

    Ok(serde_json::to_string_pretty(&result)?)
}
