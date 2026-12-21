//! The one rule for an HTTP header name, method and value, as text: what
//! the Fetch types check when a header is set (flux's `Headers`, a
//! `Request`'s method) and what the HTTP client and server check when one
//! goes on the wire (`forge::http`); HTTP's whitespace, which the MIME type
//! and multipart parsers strip too; the Fetch standard's method rules
//! (`normalize_method`, `forbids_body`); and its header list with the list
//! algorithms (`HeaderList`, `combined`, `sort_and_combine`). Engine-free and
//! in every build: the Fetch types exist without the `http` feature.

/// A token character of RFC 9110: what a header name and a method are made
/// of.
pub fn is_token_char(b: u8) -> bool {
  b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

/// Whether `text` is a token (RFC 9110): a header name, a method.
pub fn is_token(text: &str) -> bool {
  !text.is_empty() && text.bytes().all(is_token_char)
}

/// A header value's bytes: each code point one byte (the Fetch standard's
/// isomorphic encode, Latin-1). `Err` names a code point above U+00FF, or a
/// control character other than a tab (a NUL, CR or LF among them), which
/// no header on the wire may hold.
pub fn value_bytes(text: &str) -> Result<Vec<u8>, String> {
  /// DEL, the control character above the C0 range.
  const DELETE: u8 = 0x7f;
  let mut bytes = Vec::with_capacity(text.len());
  for c in text.chars() {
    let Ok(byte) = u8::try_from(u32::from(c)) else {
      return Err(format!("the header value {text:?} holds U+{:04X}, above U+00FF", u32::from(c)));
    };
    if (byte < b' ' && byte != b'\t') || byte == DELETE {
      return Err(format!("the header value {text:?} holds the control character U+{:04X}", u32::from(c)));
    }
    bytes.push(byte);
  }
  Ok(bytes)
}

/// A header value's text, the Fetch standard's way: each byte the code
/// point of its value (an isomorphic decode), so a value that is not ASCII
/// arrives whole.
pub fn value_text(bytes: &[u8]) -> String {
  bytes.iter().map(|&byte| char::from(byte)).collect()
}

/// HTTP whitespace (the Fetch standard's): tab, LF, CR and space.
pub fn is_whitespace(c: char) -> bool {
  matches!(c, '\t' | '\n' | '\r' | ' ')
}

/// HTTP's tab or space: the whitespace inside a header line.
pub fn is_tab_or_space(c: char) -> bool {
  matches!(c, '\t' | ' ')
}

/// A header name as a header list keeps it (lower case), or the error of a
/// name that is no token.
pub fn checked_name(name: &str) -> Result<String, String> {
  if !is_token(name) {
    return Err(format!("{name:?} is not a valid header name"));
  }
  Ok(name.to_ascii_lowercase())
}

/// A header value normalized (HTTP whitespace removed from both ends), or
/// the error of one the wire refuses (`value_bytes`): a code point above
/// U+00FF, a control character other than a tab (NUL, CR and LF among
/// them). The rule of the client and the server, so a value a header list
/// takes is one they send.
pub fn checked_value(value: &str) -> Result<String, String> {
  let value = value.trim_matches(is_whitespace);
  value_bytes(value).map_err(|_| format!("{value:?} is not a valid header value"))?;
  Ok(value.to_string())
}

/// The values of `name` (lower case) in `list`, joined by ", " (the Fetch
/// standard's "get"); `None` when the list has none.
pub fn combined(list: &[(String, String)], name: &str) -> Option<String> {
  let values: Vec<&str> = list.iter().filter(|(k, _)| k == name).map(|(_, v)| v.as_str()).collect();
  (!values.is_empty()).then(|| values.join(", "))
}

/// The Fetch standard's "sort and combine" of `list` (names in lower
/// case): names sorted, the values of a repeated name joined by ", ", each
/// `set-cookie` value its own pair.
pub fn sort_and_combine(list: &[(String, String)]) -> Vec<(String, String)> {
  let mut names: Vec<&str> = list.iter().map(|(name, _)| name.as_str()).collect();
  names.sort_unstable();
  names.dedup();
  let mut out = Vec::with_capacity(names.len());
  for name in names {
    let values = list.iter().filter(|(k, _)| k == name).map(|(_, v)| v.clone());
    if name == "set-cookie" {
      out.extend(values.map(|value| (name.to_string(), value)));
    } else {
      out.push((name.to_string(), values.collect::<Vec<_>>().join(", ")));
    }
  }
  out
}

/// A request method as the Fetch standard normalizes it: a token, not one
/// of the forbidden `CONNECT`, `TRACE` and `TRACK` (in any case), and the
/// six methods it knows upper-cased (`patch` stays as it is). `Err` is the
/// message.
pub fn normalize_method(method: &str) -> Result<String, String> {
  /// The methods the standard upper-cases, matched in any case.
  const NORMALIZED: [&str; 6] = ["DELETE", "GET", "HEAD", "OPTIONS", "POST", "PUT"];
  /// The methods a request may not have.
  const FORBIDDEN: [&str; 3] = ["CONNECT", "TRACE", "TRACK"];
  if !is_token(method) {
    return Err(format!("{method:?} is not a valid method"));
  }
  if FORBIDDEN.iter().any(|f| method.eq_ignore_ascii_case(f)) {
    return Err(format!("the method {method} is forbidden"));
  }
  Ok(match NORMALIZED.iter().find(|n| method.eq_ignore_ascii_case(n)) {
    Some(normalized) => normalized.to_string(),
    None => method.to_string(),
  })
}

/// Whether a request of `method` (normalized) can have no body: `GET` and
/// `HEAD`.
pub fn forbids_body(method: &str) -> bool {
  method == "GET" || method == "HEAD"
}

/// A header list, the Fetch standard's: (name, value) pairs in insertion
/// order, names lower case, values normalized. What a `Headers` holds; the
/// pairs a method takes are checked already (`checked_name`,
/// `checked_value`), so the list only keeps the standard's list rules.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeaderList {
  pairs: Vec<(String, String)>,
}

impl HeaderList {
  /// A list over pairs already checked and normalized.
  pub fn from_checked(pairs: Vec<(String, String)>) -> HeaderList {
    HeaderList { pairs }
  }

  /// A list over pairs from the wire: the names lower-cased.
  pub fn from_wire(pairs: Vec<(String, String)>) -> HeaderList {
    HeaderList { pairs: pairs.into_iter().map(|(name, value)| (name.to_ascii_lowercase(), value)).collect() }
  }

  /// The pairs, in list order.
  pub fn pairs(&self) -> &[(String, String)] {
    &self.pairs
  }

  /// Append a pair.
  pub fn append(&mut self, name: String, value: String) {
    self.pairs.push((name, value));
  }

  /// Remove every pair of `name` (lower case).
  pub fn delete(&mut self, name: &str) {
    self.pairs.retain(|(k, _)| k != name);
  }

  /// The values of `name` (lower case) joined by ", " (`combined`).
  pub fn get(&self, name: &str) -> Option<String> {
    combined(&self.pairs, name)
  }

  /// Every `set-cookie` value, in list order.
  pub fn get_set_cookie(&self) -> Vec<String> {
    self.pairs.iter().filter(|(k, _)| k == "set-cookie").map(|(_, v)| v.clone()).collect()
  }

  /// Whether the list holds `name` (lower case).
  pub fn contains(&self, name: &str) -> bool {
    self.pairs.iter().any(|(k, _)| k == name)
  }

  /// The standard's "set": the first pair of `name` takes `value` in place
  /// and the others of the name go, or the pair is appended.
  pub fn set(&mut self, name: String, value: String) {
    match self.pairs.iter().position(|(k, _)| *k == name) {
      Some(first) => {
        self.pairs[first].1 = value;
        let mut i = 0;
        self.pairs.retain(|(k, _)| {
          i += 1;
          i - 1 == first || *k != name
        });
      }
      None => self.pairs.push((name, value)),
    }
  }

  /// The standard's "sort and combine" (`sort_and_combine`).
  pub fn sort_and_combine(&self) -> Vec<(String, String)> {
    sort_and_combine(&self.pairs)
  }
}
