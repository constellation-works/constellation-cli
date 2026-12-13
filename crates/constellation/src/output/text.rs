//! Aligned plain text for detail views that hold more than one table, such
//! as `status`: columns padded with spaces, every line trimmed at the end;
//! and the cells and fields every view shares.

use cw_cli::{Cell, Role};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// `rows` as lines whose columns line up, two spaces apart. The last
/// column is never padded.
pub(crate) fn aligned(rows: &[Vec<String>]) -> String {
    let mut widths: Vec<usize> = Vec::new();
    for row in rows {
        for (index, cell) in row.iter().enumerate() {
            let width = cell.chars().count();
            match widths.get_mut(index) {
                Some(known) => *known = (*known).max(width),
                None => widths.push(width),
            }
        }
    }
    let mut text = String::new();
    for row in rows {
        let mut line = String::new();
        for (index, cell) in row.iter().enumerate() {
            line.push_str(cell);
            if index + 1 < row.len() {
                let width = widths.get(index).copied().unwrap_or_default();
                let pad = width.saturating_sub(cell.chars().count()) + 2;
                line.extend(std::iter::repeat_n(' ', pad));
            }
        }
        text.push_str(line.trim_end());
        text.push('\n');
    }
    text
}

/// `value`, or `-` when there is none (STD-01 R14).
pub(crate) fn or_dash(value: Option<&str>) -> String {
    value.unwrap_or("-").to_owned()
}

/// One `NAME  value` line of a detail view.
pub(crate) fn field(name: &str, value: &str) -> Vec<String> {
    vec![name.to_owned(), value.to_owned()]
}

/// A table cell holding `value`, or a muted `-`.
pub(crate) fn optional(value: Option<&str>) -> Cell {
    value.map_or_else(|| Cell::absent().role(Role::Muted), Cell::new)
}

/// A time as RFC 3339, the form every payload uses.
pub(crate) fn timestamp(time: OffsetDateTime) -> String {
    time.format(&Rfc3339)
        .unwrap_or_else(|_err| time.to_string())
}
