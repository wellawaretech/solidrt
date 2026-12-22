//! The parts of a formatted string, as ECMA-402's `formatToParts` gives
//! them: ICU4X writes nested, overlapping parts (a `second` around an
//! `integer`, a `decimal` and a `fraction`); this flattens them into one
//! run of typed pieces.

use writeable::{PartsWrite, Writeable};

/// One piece of a formatted string: its ECMA-402 type (`"hour"`,
/// `"literal"`, `"integer"`) and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
  pub kind: &'static str,
  pub value: String,
}

/// The type of text no part covers.
pub(super) const LITERAL: &str = "literal";

/// A sink that records the text and every part ICU4X writes, with its
/// byte span.
#[derive(Default)]
pub(super) struct Spans {
  pub(super) text: String,
  spans: Vec<(usize, usize, writeable::Part)>,
}

impl core::fmt::Write for Spans {
  fn write_str(&mut self, s: &str) -> core::fmt::Result {
    self.text.push_str(s);
    Ok(())
  }
}

impl PartsWrite for Spans {
  type SubPartsWrite = Spans;

  fn with_part(
    &mut self,
    part: writeable::Part,
    mut f: impl FnMut(&mut Self::SubPartsWrite) -> core::fmt::Result,
  ) -> core::fmt::Result {
    let start = self.text.len();
    f(self)?;
    self.spans.push((start, self.text.len(), part));
    Ok(())
  }
}

impl Spans {
  /// The text and parts `writeable` writes. Writing to a `String` cannot
  /// fail, so neither can this.
  pub(super) fn of(writeable: &impl Writeable) -> Spans {
    let mut spans = Spans::default();
    // Writing to a String never fails, and ICU4X's writeables report no
    // error of their own through the sink.
    let _ = writeable.write_to_parts(&mut spans);
    spans
  }

  /// The text cut at every span boundary, each piece with the parts that
  /// cover it, innermost first (ICU4X closes an inner part before the part
  /// around it, so it is pushed first).
  pub(super) fn segments(&self) -> Vec<(&str, Vec<writeable::Part>)> {
    let mut cuts: Vec<usize> = vec![0, self.text.len()];
    for (start, end, _) in &self.spans {
      cuts.push(*start);
      cuts.push(*end);
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut segments = Vec::new();
    for pair in cuts.windows(2) {
      let (start, end) = (pair[0], pair[1]);
      if start == end {
        continue;
      }
      let mut covering: Vec<(usize, writeable::Part)> =
        self.spans.iter().filter(|(s, e, _)| *s <= start && end <= *e).map(|(s, e, part)| (e - s, *part)).collect();
      // Innermost first: the shortest span; a tie keeps the write order.
      covering.sort_by_key(|(length, _)| *length);
      segments.push((&self.text[start..end], covering.into_iter().map(|(_, part)| part).collect()));
    }
    segments
  }
}

/// Append `value` as a piece of `kind`, joined to the piece before when
/// that has the same kind (two literals next to each other are one).
pub(super) fn push(parts: &mut Vec<Part>, kind: &'static str, value: &str) {
  if value.is_empty() {
    return;
  }
  match parts.last_mut() {
    Some(last) if last.kind == kind && kind == LITERAL => last.value.push_str(value),
    _ => parts.push(Part { kind, value: value.to_string() }),
  }
}

/// The text of a run of pieces.
pub(super) fn text_of(parts: &[Part]) -> String {
  parts.iter().map(|part| part.value.as_str()).collect()
}
