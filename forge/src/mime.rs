//! MIME types, engine-free: the MIME Sniffing standard's "parse a MIME type"
//! and its serializer, the Fetch standard's "extract a MIME type" from a
//! `Content-Type` value, and the File API's rule for a `Blob`'s `type`.
//! What the body readers (`blob()`, `formData()`) and the multipart code
//! read a type with.

use crate::header::{is_tab_or_space, is_token, is_whitespace};

/// The `Content-Type` of a string body (the Fetch standard's "extract a
/// body" of a `USVString`).
pub const TEXT_PLAIN_UTF8: &str = "text/plain;charset=UTF-8";
/// The `Content-Type` of a JSON body (`Response.json`).
pub const APPLICATION_JSON: &str = "application/json";

/// A parsed MIME type: its essence (`type/subtype`, lower case) and its
/// parameters, names in lower case, in order, the first of a repeated name
/// kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mime {
  essence: String,
  params: Vec<(String, String)>,
}

/// A code point an HTTP quoted string may hold.
fn is_quoted_string_token(c: char) -> bool {
  c == '\t' || ('\u{20}'..='\u{7E}').contains(&c) || ('\u{80}'..='\u{FF}').contains(&c)
}

/// The characters of `chars` from `*at` on while `keep` holds; `*at` ends
/// at the first one it does not.
fn collect(chars: &[char], at: &mut usize, keep: impl Fn(char) -> bool) -> String {
  let start = *at;
  while *at < chars.len() && keep(chars[*at]) {
    *at += 1;
  }
  chars[start..*at].iter().collect()
}

/// The Fetch standard's "collect an HTTP quoted string" at `*at` (a `"`):
/// the value with its escapes resolved (`extract`), or the raw text with
/// its quotes.
fn collect_quoted(chars: &[char], at: &mut usize, extract: bool) -> String {
  let start = *at;
  let mut value = String::new();
  *at += 1;
  loop {
    value.push_str(&collect(chars, at, |c| c != '"' && c != '\\'));
    if *at >= chars.len() {
      break;
    }
    let quote_or_backslash = chars[*at];
    *at += 1;
    if quote_or_backslash == '\\' {
      if *at >= chars.len() {
        value.push('\\');
        break;
      }
      value.push(chars[*at]);
      *at += 1;
    } else {
      break;
    }
  }
  match extract {
    true => value,
    false => chars[start..*at].iter().collect(),
  }
}

/// The MIME Sniffing standard's "parse a MIME type"; `None` for a value
/// that is no MIME type.
pub fn parse(value: &str) -> Option<Mime> {
  let chars: Vec<char> = value.trim_matches(is_whitespace).chars().collect();
  let mut at = 0;
  let kind = collect(&chars, &mut at, |c| c != '/');
  if !is_token(&kind) || at >= chars.len() {
    return None;
  }
  at += 1;
  let subtype = collect(&chars, &mut at, |c| c != ';');
  let subtype = subtype.trim_end_matches(is_whitespace);
  if !is_token(subtype) {
    return None;
  }
  let mut mime = Mime { essence: format!("{kind}/{subtype}").to_ascii_lowercase(), params: Vec::new() };
  while at < chars.len() {
    at += 1;
    collect(&chars, &mut at, is_whitespace);
    let name = collect(&chars, &mut at, |c| c != ';' && c != '=').to_ascii_lowercase();
    if at >= chars.len() {
      break;
    }
    if chars[at] == ';' {
      continue;
    }
    at += 1;
    if at >= chars.len() {
      break;
    }
    let value = if chars[at] == '"' {
      let value = collect_quoted(&chars, &mut at, true);
      collect(&chars, &mut at, |c| c != ';');
      value
    } else {
      let value = collect(&chars, &mut at, |c| c != ';');
      let value = value.trim_end_matches(is_whitespace).to_string();
      if value.is_empty() {
        continue;
      }
      value
    };
    let fits = is_token(&name) && value.chars().all(is_quoted_string_token);
    if fits && mime.param(&name).is_none() {
      mime.params.push((name, value));
    }
  }
  Some(mime)
}

/// The Fetch standard's "extract a MIME type" from a `Content-Type` value
/// (the values of a repeated header joined by ", "): the last value that
/// parses and is not `*/*`, keeping the `charset` of an earlier value of
/// the same essence. `None` when no value parses.
pub fn extract(header: &str) -> Option<Mime> {
  let mut charset: Option<String> = None;
  let mut essence: Option<String> = None;
  let mut found: Option<Mime> = None;
  for value in split_header_value(header) {
    let Some(mut mime) = parse(&value).filter(|mime| mime.essence != "*/*") else {
      continue;
    };
    if essence.as_deref() != Some(mime.essence.as_str()) {
      charset = mime.param("charset").map(str::to_string);
      essence = Some(mime.essence.clone());
    } else if let Some(charset) = charset.as_ref().filter(|_| mime.param("charset").is_none()) {
      mime.params.push(("charset".to_string(), charset.clone()));
    }
    found = Some(mime);
  }
  found
}

/// The Fetch standard's "get, decode, and split" of a header value: the
/// values between the commas outside a quoted string, tabs and spaces
/// around each stripped.
fn split_header_value(value: &str) -> Vec<String> {
  let chars: Vec<char> = value.chars().collect();
  let mut at = 0;
  let mut values = Vec::new();
  let mut current = String::new();
  loop {
    current.push_str(&collect(&chars, &mut at, |c| c != '"' && c != ','));
    if at < chars.len() && chars[at] == '"' {
      current.push_str(&collect_quoted(&chars, &mut at, false));
      if at < chars.len() {
        continue;
      }
    }
    values.push(current.trim_matches(is_tab_or_space).to_string());
    current.clear();
    if at >= chars.len() {
      return values;
    }
    // The code point at `at` is a comma.
    at += 1;
  }
}

impl Mime {
  /// The essence, `type/subtype` in lower case.
  pub fn essence(&self) -> &str {
    &self.essence
  }

  /// The value of the parameter `name` (lower case), when it has one.
  pub fn param(&self, name: &str) -> Option<&str> {
    self.params.iter().find(|(held, _)| held == name).map(|(_, value)| value.as_str())
  }

  /// The MIME Sniffing standard's serialization: the essence, then each
  /// parameter as `;name=value`, the value quoted (`"` and `\` escaped)
  /// when it is empty or holds more than token code points.
  pub fn serialize(&self) -> String {
    let mut out = self.essence.clone();
    for (name, value) in &self.params {
      out.push(';');
      out.push_str(name);
      out.push('=');
      if is_token(value) {
        out.push_str(value);
      } else {
        out.push('"');
        for c in value.chars() {
          if c == '"' || c == '\\' {
            out.push('\\');
          }
          out.push(c);
        }
        out.push('"');
      }
    }
    out
  }
}

/// The File API's rule for a `Blob`'s `type`: the value in lower case, or
/// "" when a character is outside U+0020 to U+007E.
pub fn normalize_blob_type(value: &str) -> String {
  match value.chars().all(|c| ('\u{20}'..='\u{7E}').contains(&c)) {
    true => value.to_ascii_lowercase(),
    false => String::new(),
  }
}
