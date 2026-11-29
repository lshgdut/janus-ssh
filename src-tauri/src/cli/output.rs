//! Output helpers — human-readable tables and `--json` payloads.

use serde_json::Value;

/// Render a simple column-aligned table.
///
/// Columns are separated by two spaces; column width is the widest cell.
pub fn render_table(headers: &[&str], rows: &[Vec<String>]) -> String {
    let cols = headers
        .len()
        .max(rows.iter().map(|r| r.len()).max().unwrap_or(0));
    let mut widths: Vec<usize> = vec![0; cols];
    for (i, header) in headers.iter().enumerate() {
        widths[i] = header.chars().count();
    }

    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            widths[i] = widths[i].max(cell.chars().count());
        }
    }

    let mut out = String::new();
    push_row(
        &mut out,
        &widths,
        headers.iter().map(|h| h.to_string()).collect::<Vec<_>>(),
    );
    for row in rows {
        push_row(&mut out, &widths, row.clone());
    }
    out
}

fn push_row(out: &mut String, widths: &[usize], cells: Vec<String>) {
    let mut line = String::new();
    for (i, cell) in cells.iter().enumerate() {
        if i > 0 {
            line.push_str("  ");
        }
        if i + 1 == cells.len() {
            line.push_str(cell);
        } else {
            let pad = widths[i].saturating_sub(cell.chars().count());
            line.push_str(cell);
            line.push_str(&" ".repeat(pad));
        }
    }
    out.push_str(line.trim_end());
    out.push('\n');
}

/// Serialize a value as a single JSON line (no trailing newline).
pub fn json_line(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_string())
}
