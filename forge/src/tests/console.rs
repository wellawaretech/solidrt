// forge::console: group indentation, counts and timers, the table's columns
// and layout.

use crate::console::{table, Counters, Groups, TableData, TableRow, INDEX_HEADER, VALUES_HEADER};

fn cells(index: &str, cells: &[(&str, &str)]) -> TableRow {
  TableRow {
    index: index.to_string(),
    data: TableData::Cells(cells.iter().map(|(c, t)| (c.to_string(), t.to_string())).collect()),
  }
}

fn value(index: &str, value: &str) -> TableRow {
  TableRow { index: index.to_string(), data: TableData::Value(value.to_string()) }
}

/// The text lines of a table, without its four rules.
fn rows_of(text: &str) -> Vec<String> {
  text
    .lines()
    .enumerate()
    .filter(|(i, _)| *i != 0 && *i != 2)
    .map(|(_, l)| l.to_string())
    .filter(|l| l.starts_with('\u{2502}'))
    .collect()
}

#[test]
fn groups_indent_every_line() {
  let mut groups = Groups::default();
  assert_eq!(groups.apply("a\nb"), "a\nb");
  groups.open();
  groups.open();
  assert_eq!(groups.apply("a\nb"), "    a\n    b");
  groups.close();
  assert_eq!(groups.apply("a"), "  a");
  groups.close();
  groups.close();
  assert_eq!(groups.apply("a"), "a");
  groups.open();
  groups.clear();
  assert_eq!(groups.apply("a"), "a");
}

#[test]
fn counts_and_timers_by_label_bytes() {
  let mut counters = Counters::default();
  // Three labels that are three lone surrogates in an engine's WTF-8: each
  // its own count.
  let labels: [&[u8]; 3] = [b"\xED\xA0\x80", b"\xED\xA0\x81", b"\xED\xB0\x80"];
  for label in labels {
    assert_eq!(counters.count(label), 1);
  }
  assert_eq!(counters.count(labels[0]), 2);
  assert!(counters.count_reset(labels[0]));
  assert_eq!(counters.count(labels[0]), 1);
  assert!(!counters.count_reset(b"none"));
  assert!(counters.time(b"t", 10.0));
  assert!(!counters.time(b"t", 20.0), "a running timer keeps its start");
  assert_eq!(counters.time_elapsed(b"t", 25.0), Some(15.0));
  assert_eq!(counters.time_end(b"t", 30.0), Some(20.0));
  assert_eq!(counters.time_end(b"t", 30.0), None);
  assert_eq!(counters.time_elapsed(b"x", 1.0), None);
}

#[test]
fn a_table_is_boxed_and_padded() {
  let text = table(INDEX_HEADER, &[cells("0", &[("a", "1")]), cells("1", &[("a", "\"long\"")])], None);
  let expected = [
    "\u{250c}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{252c}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2510}",
    "\u{2502} (index) \u{2502} a      \u{2502}",
    "\u{251c}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{253c}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2524}",
    "\u{2502} 0       \u{2502} 1      \u{2502}",
    "\u{2502} 1       \u{2502} \"long\" \u{2502}",
    "\u{2514}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2534}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2518}",
  ]
  .join("\n");
  assert_eq!(text, expected);
}

#[test]
fn a_table_unites_columns_and_fills_what_a_row_lacks() {
  let rows = [cells("0", &[("a", "1"), ("constructor", "2")]), cells("1", &[("b", "3")]), value("2", "9")];
  let text = table(INDEX_HEADER, &rows, None);
  assert_eq!(
    rows_of(&text),
    [
      format!("\u{2502} (index) \u{2502} a \u{2502} constructor \u{2502} b \u{2502} {VALUES_HEADER} \u{2502}"),
      "\u{2502} 0       \u{2502} 1 \u{2502} 2           \u{2502}   \u{2502}        \u{2502}".to_string(),
      "\u{2502} 1       \u{2502}   \u{2502}             \u{2502} 3 \u{2502}        \u{2502}".to_string(),
      "\u{2502} 2       \u{2502}   \u{2502}             \u{2502}   \u{2502} 9      \u{2502}".to_string(),
    ]
  );
  // Named columns replace the union; a name no row has is an empty column.
  let named = table(INDEX_HEADER, &rows[..1], Some(&["toString".to_string(), "a".to_string()]));
  assert_eq!(
    rows_of(&named),
    [
      "\u{2502} (index) \u{2502} toString \u{2502} a \u{2502}",
      "\u{2502} 0       \u{2502}          \u{2502} 1 \u{2502}"
    ]
  );
}

#[test]
fn a_table_measures_in_utf16_units() {
  // An astral character is two UTF-16 units wide, as a JS string's length.
  let text = table("k", &[cells("\u{1F600}", &[])], None);
  let rows: Vec<&str> = text.lines().collect();
  assert_eq!(rows[1], "\u{2502} k  \u{2502}");
  assert_eq!(rows[3], "\u{2502} \u{1F600} \u{2502}");
}
