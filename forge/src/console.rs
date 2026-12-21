//! The Console Standard's rules that need no engine, engine-free: the
//! indentation of open groups (`group`, `groupEnd`), the counts and timers
//! by label (`count`, `time`), and `console.table`'s columns and box over
//! cells already printed. A host's console prints its values itself and
//! hands the text here.
//!
//! Lengths are in UTF-16 code units, as the standard's hosts measure a
//! string (`String.prototype.length`, `padEnd`), so a table lines up the
//! same as one a browser console draws.

use std::collections::HashMap;

/// What each open group indents its lines by.
const GROUP_INDENT: &str = "  ";

/// The header of a table's index column over an object or an array.
pub const INDEX_HEADER: &str = "(index)";
/// The header of a table's index column over a `Map` or a `Set`.
pub const ITERATION_HEADER: &str = "(iteration index)";
/// The column of a `Map` entry's key.
pub const KEY_HEADER: &str = "Key";
/// The column of a row that is one value (a primitive, a `Set` item) and
/// of a `Map` entry's value.
pub const VALUES_HEADER: &str = "Values";

/// The box-drawing characters of a table, as Node draws it.
const TOP_LEFT: char = '\u{250c}';
const TOP_MID: char = '\u{252c}';
const TOP_RIGHT: char = '\u{2510}';
const MID_LEFT: char = '\u{251c}';
const MID_MID: char = '\u{253c}';
const MID_RIGHT: char = '\u{2524}';
const BOTTOM_LEFT: char = '\u{2514}';
const BOTTOM_MID: char = '\u{2534}';
const BOTTOM_RIGHT: char = '\u{2518}';
const LINE: char = '\u{2500}';
const BAR: char = '\u{2502}';
/// The space on either side of a cell's text, which its rule spans.
const CELL_PADDING: &str = " ";

/// The open groups of a console: the indent every line it prints takes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Groups {
  indent: String,
}

impl Groups {
  /// A group opens: the lines after it indent one step more.
  pub fn open(&mut self) {
    self.indent.push_str(GROUP_INDENT);
  }

  /// The innermost group closes; none open is no change.
  pub fn close(&mut self) {
    let keep = self.indent.len().saturating_sub(GROUP_INDENT.len());
    self.indent.truncate(keep);
  }

  /// Every group closes (`console.clear`).
  pub fn clear(&mut self) {
    self.indent.clear();
  }

  /// `text` as the console prints it now: each of its lines indented.
  pub fn apply(&self, text: &str) -> String {
    if self.indent.is_empty() {
      return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + self.indent.len());
    out.push_str(&self.indent);
    out.push_str(&text.replace('\n', &format!("\n{}", self.indent)));
    out
  }
}

/// The counts and timers of a console, by label. A label is the host's
/// bytes for it (an engine's WTF-8), so labels that a Rust string could not
/// tell apart (each lone surrogate is U+FFFD there) stay apart.
#[derive(Debug, Clone, Default)]
pub struct Counters {
  counts: HashMap<Vec<u8>, u64>,
  /// When each running timer started, on the host's clock in ms.
  timers: HashMap<Vec<u8>, f64>,
}

impl Counters {
  /// `count(label)`: the label's count after this one.
  pub fn count(&mut self, label: &[u8]) -> u64 {
    let count = self.counts.entry(label.to_vec()).or_default();
    *count += 1;
    *count
  }

  /// `countReset(label)`: the count back to 0; false when the label has
  /// none.
  pub fn count_reset(&mut self, label: &[u8]) -> bool {
    match self.counts.get_mut(label) {
      Some(count) => {
        *count = 0;
        true
      }
      None => false,
    }
  }

  /// `time(label)` at `now`: false when the label's timer runs already
  /// (it keeps its start).
  pub fn time(&mut self, label: &[u8], now: f64) -> bool {
    if self.timers.contains_key(label) {
      return false;
    }
    self.timers.insert(label.to_vec(), now);
    true
  }

  /// `timeLog(label)` at `now`: the ms since the timer started, or none
  /// when it does not run.
  pub fn time_elapsed(&self, label: &[u8], now: f64) -> Option<f64> {
    self.timers.get(label).map(|start| now - start)
  }

  /// `timeEnd(label)` at `now`: as `time_elapsed`, and the timer stops.
  pub fn time_end(&mut self, label: &[u8], now: f64) -> Option<f64> {
    self.timers.remove(label).map(|start| now - start)
  }
}

/// One row of `console.table`: its index, and its cells by column, or the
/// one value it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableRow {
  pub index: String,
  pub data: TableData,
}

/// What a row of `console.table` holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TableData {
  /// The row's cells as (column, printed value), in the row's order.
  Cells(Vec<(String, String)>),
  /// One printed value, under `VALUES_HEADER`.
  Value(String),
}

/// `console.table` over `rows`, with `index_header` over the index column:
/// the columns are `columns` when the call named them, else every column a
/// row has, in the order they first appear; a `VALUES_HEADER` column at the
/// end when a row is one value; a cell a row lacks is empty.
pub fn table(index_header: &str, rows: &[TableRow], columns: Option<&[String]>) -> String {
  let columns: Vec<&str> = match columns {
    Some(columns) => columns.iter().map(String::as_str).collect(),
    None => {
      let mut seen: Vec<&str> = Vec::new();
      for row in rows {
        if let TableData::Cells(cells) = &row.data {
          for (column, _) in cells {
            if !seen.contains(&column.as_str()) {
              seen.push(column);
            }
          }
        }
      }
      seen
    }
  };
  let has_values = rows.iter().any(|row| matches!(row.data, TableData::Value(_)));
  let mut header = vec![index_header.to_string()];
  header.extend(columns.iter().map(|column| column.to_string()));
  if has_values {
    header.push(VALUES_HEADER.to_string());
  }
  let mut lines = vec![header];
  for row in rows {
    let mut line = vec![row.index.clone()];
    let cell = |column: &str| match &row.data {
      TableData::Cells(cells) => cells.iter().find(|(name, _)| name == column).map_or("", |(_, text)| text.as_str()),
      TableData::Value(_) => "",
    };
    line.extend(columns.iter().map(|column| cell(column).to_string()));
    if has_values {
      line.push(match &row.data {
        TableData::Value(value) => value.clone(),
        TableData::Cells(_) => String::new(),
      });
    }
    lines.push(line);
  }
  draw(&lines)
}

/// The length of `text` in UTF-16 code units.
fn width(text: &str) -> usize {
  text.encode_utf16().count()
}

/// The box over `lines`, the header line first, each line one cell per
/// column (a missing cell is empty): every column as wide as its widest
/// cell, a rule above, below the header and at the bottom.
fn draw(lines: &[Vec<String>]) -> String {
  let columns = lines.iter().map(Vec::len).max().unwrap_or(0);
  let mut widths = vec![0; columns];
  for line in lines {
    for (i, cell) in line.iter().enumerate() {
      widths[i] = widths[i].max(width(cell));
    }
  }
  let rule = |left: char, mid: char, right: char| {
    let segments: Vec<String> = widths.iter().map(|w| LINE.to_string().repeat(w + 2 * width(CELL_PADDING))).collect();
    format!("{left}{}{right}", segments.join(&mid.to_string()))
  };
  let row = |line: &Vec<String>| {
    let cells: Vec<String> = widths
      .iter()
      .enumerate()
      .map(|(i, w)| {
        let cell = line.get(i).map_or("", String::as_str);
        format!("{CELL_PADDING}{cell}{}{CELL_PADDING}", " ".repeat(w - width(cell)))
      })
      .collect();
    format!("{BAR}{}{BAR}", cells.join(&BAR.to_string()))
  };
  let mut out = vec![rule(TOP_LEFT, TOP_MID, TOP_RIGHT)];
  if let Some((header, rows)) = lines.split_first() {
    out.push(row(header));
    out.push(rule(MID_LEFT, MID_MID, MID_RIGHT));
    out.extend(rows.iter().map(row));
  }
  out.push(rule(BOTTOM_LEFT, BOTTOM_MID, BOTTOM_RIGHT));
  out.join("\n")
}
