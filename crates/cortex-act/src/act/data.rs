//! # Structured Data Engine — Phase 27
//!
//! SQL-powered query layer for local CSV, Parquet, and Excel files via Polars.
//!
//! | Tool                       | What it does                                              |
//! |----------------------------|-----------------------------------------------------------|
//! | `cortex_os_data_schema`    | Scan a file and return column names + data types.         |
//! | `cortex_os_data_query`     | Run a SQL query over a file and return the result.        |
//! | `cortex_os_data_transform` | Apply a SQL transformation and write the result to disk.  |
//!
//! `cortex_os_data_query` caps output at `MAX_ROWS` rows to protect the LLM
//! context window.  `cortex_os_data_transform` bypasses this limit intentionally
//! because it writes directly to disk and never returns row data to the agent.

use anyhow::{Result, bail};
use calamine::{Reader, Xlsx, open_workbook};
use polars::io::SerWriter;
use polars::prelude::*;
use polars::sql::SQLContext;
use serde_json::{Value, json};
use std::fs::File;
use std::path::Path;

/// Maximum number of result rows returned to the agent.  Rows beyond this
/// limit are truncated and a warning is appended.
const MAX_ROWS: usize = 100;

// ── Public entry-points ──────────────────────────────────────────────────────

pub fn transform(args: &Value) -> Result<String, String> {
    let source_file = args
        .get("source_file")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or("'source_file' is required")?;
    let table_name = args
        .get("table_name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or("'table_name' is required")?;
    let sql_query = args
        .get("sql_query")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or("'sql_query' is required")?;
    let output_file = args
        .get("output_file")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or("'output_file' is required")?;
    let output_format = args
        .get("output_format")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or("'output_format' is required (\"csv\" or \"parquet\")")?;

    run_transform(
        source_file,
        table_name,
        sql_query,
        output_file,
        output_format,
    )
    .map_err(|e| format!("cortex_os_data_transform failed: {e}"))
}

pub fn schema(args: &Value) -> Result<String, String> {
    let file_path = args
        .get("file_path")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or("'file_path' is required")?;

    run_schema(file_path).map_err(|e| format!("cortex_os_data_schema failed: {e}"))
}

pub fn query(args: &Value) -> Result<String, String> {
    let file_path = args
        .get("file_path")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or("'file_path' is required")?;
    let table_name = args
        .get("table_name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or("'table_name' is required")?;
    let sql_query = args
        .get("sql_query")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or("'sql_query' is required")?;

    run_query(file_path, table_name, sql_query)
        .map_err(|e| format!("cortex_os_data_query failed: {e}"))
}

// ── Implementation ────────────────────────────────────────────────────────

fn run_transform(
    source_file: &str,
    table_name: &str,
    sql_query: &str,
    output_file: &str,
    output_format: &str,
) -> Result<String> {
    let lf = scan_file(source_file)?;

    let mut ctx = SQLContext::new();
    ctx.register(table_name, lf);

    let result_lf = ctx
        .execute(sql_query)
        .map_err(|e| anyhow::anyhow!("SQL execution error: {e}"))?;

    // Collect the full result — no row cap here; we're writing to disk.
    let mut df = result_lf
        .collect()
        .map_err(|e| anyhow::anyhow!("DataFrame collection failed: {e}"))?;

    let rows_written = df.height();

    // Ensure parent directory exists.
    if let Some(parent) = Path::new(output_file).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| anyhow::anyhow!("Cannot create output directory: {e}"))?;
        }
    }

    match output_format.to_lowercase().as_str() {
        "csv" => {
            let mut file = File::create(output_file)
                .map_err(|e| anyhow::anyhow!("Cannot create output file '{output_file}': {e}"))?;
            CsvWriter::new(&mut file)
                .finish(&mut df)
                .map_err(|e| anyhow::anyhow!("CSV write failed: {e}"))?;
        }
        "parquet" => {
            let mut file = File::create(output_file)
                .map_err(|e| anyhow::anyhow!("Cannot create output file '{output_file}': {e}"))?;
            ParquetWriter::new(&mut file)
                .finish(&mut df)
                .map_err(|e| anyhow::anyhow!("Parquet write failed: {e}"))?;
        }
        other => bail!(
            "Unsupported output_format '{}'. Supported: \"csv\", \"parquet\".",
            other
        ),
    }

    Ok(format!(
        "Transformation complete. {rows_written} row(s) written to '{output_file}' (format: {output_format})."
    ))
}

fn run_schema(file_path: &str) -> Result<String> {
    let mut lf = scan_file(file_path)?;
    let schema = lf
        .collect_schema()
        .map_err(|e| anyhow::anyhow!("Schema extraction failed: {e}"))?;

    let columns: Vec<Value> = schema
        .iter_fields()
        .map(|f| {
            json!({
                "name":  f.name().as_str(),
                "dtype": f.dtype().to_string(),
            })
        })
        .collect();

    Ok(serde_json::to_string_pretty(&json!({
        "file":         file_path,
        "column_count": columns.len(),
        "columns":      columns,
    }))?)
}

fn run_query(file_path: &str, table_name: &str, sql_query: &str) -> Result<String> {
    let lf = scan_file(file_path)?;

    let mut ctx = SQLContext::new();
    ctx.register(table_name, lf);

    let result_lf = ctx
        .execute(sql_query)
        .map_err(|e| anyhow::anyhow!("SQL execution error: {e}"))?;

    // Collect — limit to MAX_ROWS + 1 so we can detect truncation cheaply.
    let df = result_lf
        .limit((MAX_ROWS as u32) + 1)
        .collect()
        .map_err(|e| anyhow::anyhow!("DataFrame collection failed: {e}"))?;

    let total = df.height();
    let truncated = total > MAX_ROWS;
    let df = if truncated {
        df.head(Some(MAX_ROWS))
    } else {
        df
    };

    let output = df_to_markdown(&df);

    let row_count = if truncated { MAX_ROWS } else { total };
    let trunc_note = if truncated {
        format!(
            " (truncated — only first {MAX_ROWS} shown; \
             refine your SQL with WHERE / LIMIT to see specific rows)"
        )
    } else {
        String::new()
    };

    let mut result = format!("Query returned {row_count} row(s){trunc_note}.\n\n{output}");

    if truncated {
        result.push_str(&format!(
            "\n\n\u{26a0}\u{fe0f}  Results truncated to {MAX_ROWS} rows to protect the context window."
        ));
    }

    Ok(result)
}

// ── File loader ───────────────────────────────────────────────────────────

/// Open any supported file and return a `LazyFrame`.
fn scan_file(file_path: &str) -> Result<LazyFrame> {
    let path = Path::new(file_path);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();

    match ext.as_str() {
        "csv" | "tsv" => {
            let sep = if ext == "tsv" { b'\t' } else { b',' };
            LazyCsvReader::new(PlRefPath::new(file_path))
                .with_has_header(true)
                .with_separator(sep)
                .finish()
                .map_err(|e| anyhow::anyhow!("CSV scan failed: {e}"))
        }
        "parquet" => LazyFrame::scan_parquet(PlRefPath::new(file_path), Default::default())
            .map_err(|e| anyhow::anyhow!("Parquet scan failed: {e}")),
        "xlsx" | "xls" | "xlsm" | "ods" => {
            let df = read_excel_to_df(file_path)?;
            Ok(df.lazy())
        }
        other => bail!(
            "Unsupported file type '.{other}'. \
             Supported: .csv, .tsv, .parquet, .xlsx, .xls, .xlsm, .ods"
        ),
    }
}

/// Read the first sheet of an Excel workbook into a Polars `DataFrame`.
///
/// Uses the `calamine` crate directly; all cell values are collected as
/// string columns so that mixed-type sheets are handled safely.
fn read_excel_to_df(file_path: &str) -> Result<DataFrame> {
    let mut workbook: Xlsx<_> = open_workbook(file_path)
        .map_err(|e| anyhow::anyhow!("Cannot open Excel file '{file_path}': {e}"))?;

    let sheet_names = workbook.sheet_names().to_vec();
    let sheet_name = sheet_names
        .first()
        .ok_or_else(|| anyhow::anyhow!("Excel file has no sheets"))?;

    let range = workbook
        .worksheet_range(sheet_name)
        .map_err(|e| anyhow::anyhow!("Cannot read sheet '{sheet_name}': {e}"))?;

    let mut rows = range.rows();

    // First row = header
    let header_row = rows
        .next()
        .ok_or_else(|| anyhow::anyhow!("Sheet '{sheet_name}' is empty"))?;
    let headers: Vec<String> = header_row.iter().map(|c| c.to_string()).collect();

    // Collect all remaining rows into column-oriented Vecs.
    let ncols = headers.len();
    let mut columns: Vec<Vec<String>> = vec![Vec::new(); ncols];
    for row in rows {
        for (col_idx, cell) in row.iter().enumerate() {
            if col_idx < ncols {
                columns[col_idx].push(cell.to_string());
            }
        }
    }

    let series: Vec<Column> = headers
        .iter()
        .zip(columns.into_iter())
        .map(|(name, vals)| Column::new(name.as_str().into(), vals))
        .collect();

    DataFrame::new_infer_height(series)
        .map_err(|e| anyhow::anyhow!("DataFrame construction failed: {e}"))
}

// ── Markdown formatter ─────────────────────────────────────────────────────────

/// Format a `DataFrame` as a GitHub-flavoured Markdown table.
fn df_to_markdown(df: &DataFrame) -> String {
    let cols: Vec<&str> = df.get_column_names().iter().map(|s| s.as_str()).collect();
    if cols.is_empty() {
        return "(empty result)".to_string();
    }

    let mut out = String::new();

    // Header row
    out.push('|');
    for col in &cols {
        out.push_str(&format!(" {col} |"));
    }
    out.push('\n');

    // Separator
    out.push('|');
    for _ in &cols {
        out.push_str(" --- |");
    }
    out.push('\n');

    // Data rows
    let height = df.height();
    for row_idx in 0..height {
        out.push('|');
        for col_name in &cols {
            let series = df.column(col_name).expect("column exists");
            let cell = series
                .get(row_idx)
                .map(|av| av.to_string())
                .unwrap_or_else(|_| "null".to_string());
            // Escape pipe characters inside cell values.
            let cell = cell.replace('|', "\\|");
            out.push_str(&format!(" {cell} |"));
        }
        out.push('\n');
    }

    out
}
