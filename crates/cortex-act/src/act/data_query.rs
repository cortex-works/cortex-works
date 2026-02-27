use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;
use anyhow::{Context, Result};
use duckdb::{Connection, types::ValueRef};

/// Hard limit on rows returned — prevents OOM on huge files.
const MAX_ROWS: usize = 500;
/// Timeout for the DuckDB worker thread (abort() in DuckDB C lib cannot be
/// caught by catch_unwind, so we run the operation on a scoped thread and
/// join with a timeout. If the thread is killed by abort(), the join fails
/// and we return a clean error to the MCP caller instead of crashing the
/// whole server process).
const DUCKDB_TIMEOUT_SECS: u64 = 30;

/// Convert a DuckDB ValueRef to a serde_json Value without panicking.
fn value_ref_to_json(v: ValueRef<'_>) -> serde_json::Value {
    match v {
        ValueRef::Null                             => serde_json::Value::Null,
        ValueRef::Boolean(b)                       => serde_json::Value::Bool(b),
        ValueRef::TinyInt(i)                       => serde_json::json!(i),
        ValueRef::SmallInt(i)                      => serde_json::json!(i),
        ValueRef::Int(i)                           => serde_json::json!(i),
        ValueRef::BigInt(i)                        => serde_json::json!(i),
        ValueRef::HugeInt(i)                       => serde_json::Value::String(i.to_string()),
        ValueRef::UTinyInt(i)                      => serde_json::json!(i),
        ValueRef::USmallInt(i)                     => serde_json::json!(i),
        ValueRef::UInt(i)                          => serde_json::json!(i),
        ValueRef::UBigInt(i)                       => serde_json::json!(i),
        ValueRef::Float(f)                         => serde_json::json!(f),
        ValueRef::Double(f)                        => serde_json::json!(f),
        ValueRef::Text(s)                          => serde_json::Value::String(String::from_utf8_lossy(s).into_owned()),
        ValueRef::Blob(b)                          => serde_json::Value::String(format!("<blob {} bytes>", b.len())),
        ValueRef::Date32(d)                        => serde_json::Value::String(format!("date:{}", d)),
        ValueRef::Time64(_, t)                     => serde_json::Value::String(format!("time:{}", t)),
        ValueRef::Timestamp(_, ts)                 => serde_json::Value::String(format!("ts:{}", ts)),
        ValueRef::Interval { months, days, nanos } => serde_json::Value::String(format!("{}mo {}d {}ns", months, days, nanos)),
        ValueRef::Decimal(d)                       => serde_json::Value::String(d.to_string()),
        _                                          => serde_json::Value::String("<complex>".to_string()),
    }
}

/// Build the CREATE VIEW statement for the given file extension.
fn create_view_sql(table_name: &str, file_path: &Path, ext: &str) -> Result<String> {
    let p = file_path.to_string_lossy();
    Ok(match ext {
        "csv" => format!(
            "CREATE VIEW {table_name} AS SELECT * FROM read_csv_auto('{p}')"),
        // JSONL/NDJSON: DuckDB auto-detects newline-delimited format from the
        // .jsonl extension when using read_json_auto. Using read_json with
        // format='newline_delimited' causes a null-pointer panic in duckdb-rs 1.4.4.
        "jsonl" | "ndjson" => format!(
            "CREATE VIEW {table_name} AS SELECT * FROM read_json_auto('{p}')"),
        "json" => format!(
            "CREATE VIEW {table_name} AS SELECT * FROM read_json_auto('{p}')"),
        "parquet" => format!(
            "CREATE VIEW {table_name} AS SELECT * FROM read_parquet('{p}')"),
        other => anyhow::bail!("Unsupported file type for DuckDB: .{other}  (use csv/jsonl/json/parquet)"),
    })
}

/// Inject a LIMIT clause if the query has none, to prevent OOM on large scans.
fn ensure_limit(query: &str) -> String {
    let upper = query.to_uppercase();
    if upper.contains("LIMIT") {
        query.to_string()
    } else {
        format!("{} LIMIT {}", query.trim_end_matches(';'), MAX_ROWS)
    }
}

/// The actual DuckDB work — runs inside an isolated thread so that a DuckDB
/// internal `abort()` (un-catchable with catch_unwind) kills only the worker
/// thread and not the entire MCP server process.
fn duckdb_work(
    file_path: std::path::PathBuf,
    query: String,
    mutation_query: Option<String>,
) -> Result<String> {
    let conn = Connection::open_in_memory()
        .context("Failed to open DuckDB in-memory connection")?;

    let ext = file_path.extension().and_then(|e| e.to_str()).unwrap_or("").to_string();
    let table_name = "data";

    let create_view = create_view_sql(table_name, &file_path, &ext)?;
    conn.execute(&create_view, [])
        .with_context(|| format!("Failed to register view for '{}'", file_path.display()))?;

    // ── Mutation path ──────────────────────────────────────────────────────
    if let Some(m_query) = mutation_query {
        let temp_table = "mutation_result";
        conn.execute(&format!("CREATE TABLE {temp_table} AS {m_query}"), [])
            .context("Failed to execute mutation query")?;

        // Build a safe temp path: same dir, same stem, "_cortex_tmp" suffix
        let stem = file_path.file_stem().unwrap_or_default().to_string_lossy();
        let temp_file = file_path.with_file_name(format!("{stem}_cortex_tmp.{ext}"));

        let copy_stmt = match ext.as_str() {
            "csv"              => format!("COPY {temp_table} TO '{}' (FORMAT CSV, HEADER)", temp_file.display()),
            "jsonl" | "ndjson" => format!("COPY {temp_table} TO '{}' (FORMAT JSON)", temp_file.display()),
            "json"             => format!("COPY {temp_table} TO '{}' (FORMAT JSON)", temp_file.display()),
            "parquet"          => format!("COPY {temp_table} TO '{}' (FORMAT PARQUET)", temp_file.display()),
            other              => anyhow::bail!("Unsupported export format: .{other}"),
        };
        conn.execute(&copy_stmt, [])
            .context("Failed to export mutation result to temp file")?;

        // Atomically replace original
        std::fs::rename(&temp_file, &file_path)
            .context("Failed to atomically replace original file with mutated version")?;

        return Ok(serde_json::to_string_pretty(&serde_json::json!({
            "status": "ok",
            "message": "Mutation applied successfully",
            "file": file_path.display().to_string()
        })).unwrap_or_default());
    }

    // ── Discovery query ────────────────────────────────────────────────────
    let bounded_query = ensure_limit(&query);
    let mut stmt = conn.prepare(&bounded_query)
        .with_context(|| format!("Failed to prepare query: {bounded_query}"))?;

    // IMPORTANT: call stmt.query() FIRST — column_names() panics if called
    // before execute (duckdb-rs 1.4.4, raw_statement.rs:241 unwrap on schema=None).
    // Access column names via rows.as_ref() to work around the borrow-checker
    // constraint (rows holds &stmt, so we can't also take &stmt directly).
    let mut rows = stmt.query([]).context("Failed to execute discovery query")?;
    let col_names: Vec<String> = rows
        .as_ref()
        .map(|s| s.column_names())
        .unwrap_or_default();
    let col_count = col_names.len();

    let mut results: Vec<serde_json::Map<String, serde_json::Value>> = Vec::new();
    let mut row_count = 0;
    while let Some(row) = rows.next().context("Error iterating result rows")? {
        if row_count >= MAX_ROWS { break; }
        let mut map = serde_json::Map::new();
        for i in 0..col_count {
            let col = col_names.get(i).map(|s| s.as_str()).unwrap_or("col");
            let val = match row.get_ref(i) {
                Ok(v)  => value_ref_to_json(v),
                Err(_) => serde_json::Value::Null,
            };
            map.insert(col.to_string(), val);
        }
        results.push(map);
        row_count += 1;
    }

    let mut out = serde_json::json!({ "rows": results, "count": row_count });
    if row_count == MAX_ROWS {
        out["warning"] = serde_json::json!(
            format!("Result capped at {MAX_ROWS} rows. Use a WHERE clause or explicit LIMIT to narrow the query.")
        );
    }
    Ok(serde_json::to_string_pretty(&out).unwrap_or_default())
}

/// Public entry point — wraps the work in a thread with a hard timeout so
/// that even an `abort()` from the DuckDB C library cannot kill the MCP
/// server. The calling thread joins with a timeout; if no response arrives
/// we assume the worker died and return a clean error.
pub fn run_duckdb_query(
    file_path: &Path,
    query: &str,
    mutation_query: Option<&str>,
) -> Result<String> {
    // Basic input sanity before touching DuckDB
    if query.trim().is_empty() {
        anyhow::bail!("'query' must not be empty");
    }
    if !file_path.exists() {
        anyhow::bail!("File not found: {}", file_path.display());
    }

    let path_owned   = file_path.to_path_buf();
    let query_owned  = query.to_string();
    let mut_owned    = mutation_query.map(|s| s.to_string());

    let (tx, rx) = mpsc::channel::<Result<String, String>>();

    std::thread::spawn(move || {
        let result = duckdb_work(path_owned, query_owned, mut_owned)
            .map_err(|e| e.to_string());
        let _ = tx.send(result);
    });

    match rx.recv_timeout(Duration::from_secs(DUCKDB_TIMEOUT_SECS)) {
        Ok(Ok(output))  => Ok(output),
        Ok(Err(e))      => anyhow::bail!("DuckDB error: {}", e),
        Err(mpsc::RecvTimeoutError::Timeout) =>
            anyhow::bail!("DuckDB operation timed out after {}s — the query may be too complex or the file too large", DUCKDB_TIMEOUT_SECS),
        Err(mpsc::RecvTimeoutError::Disconnected) =>
            anyhow::bail!("DuckDB worker thread terminated unexpectedly (possible internal DuckDB error). Check the file path and query syntax."),
    }
}
