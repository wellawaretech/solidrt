//! `multipart/form-data`, engine-free: the HTML standard's encoding of a
//! form's entries (RFC 7578), and the parser the Fetch standard's
//! `formData()` reads such a body with.
//!
//! The encoder gives a `Blob`: the boundary lines and the text values are
//! memory parts, a file's own parts are shared, so the length is known
//! before a byte is sent and a file on disk is read only while it is sent.
//! The parser works on the whole body, already read under the reader's
//! byte cap, and hands each file out as a slice of it (no copy). It is
//! bounded: the number of parts (`FORM_DATA_MAX_PARTS`, or the caller's
//! bound), the header block of a part (`PART_HEADER_MAX_BYTES`) and the
//! length of the boundary (`BOUNDARY_MAX_LEN`). No input makes it panic:
//! every index is checked.

use bytes::Bytes;

use crate::blob::Blob;
use crate::header::is_tab_or_space;

/// The most parts `formData()` reads from a body, unless the read names
/// its own `maxParts`: a body of many tiny parts cannot make a list of
/// millions of entries.
pub const FORM_DATA_MAX_PARTS: usize = 1000;
/// The most bytes the header block of one part may have: names, file
/// names and types are short, so a longer block is no form.
const PART_HEADER_MAX_BYTES: usize = 16 * 1024;
/// The most characters of a boundary (RFC 2046).
const BOUNDARY_MAX_LEN: usize = 70;
/// What a generated boundary starts with; random characters follow.
const BOUNDARY_PREFIX: &str = "----FluxFormBoundary";
/// The random characters of a generated boundary: enough that no file's
/// bytes hold the boundary line by chance, and no one guesses it (about
/// 143 bits from the OS random source).
const BOUNDARY_RANDOM_CHARS: usize = 24;
/// The characters a boundary's random part is drawn from: letters and
/// digits, each as likely as the others.
const BOUNDARY_ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
/// The type a file part is sent with when its blob has none.
const FILE_DEFAULT_TYPE: &str = "application/octet-stream";
/// The type a parsed file part has when it names none (RFC 7578, 4.4).
const PARSED_FILE_DEFAULT_TYPE: &str = "text/plain";

/// The essence of a `multipart/form-data` type.
pub const MULTIPART_ESSENCE: &str = "multipart/form-data";
/// The essence of an `application/x-www-form-urlencoded` type.
pub const URLENCODED_ESSENCE: &str = "application/x-www-form-urlencoded";
/// The `Content-Type` of a `URLSearchParams` body.
pub const URLENCODED_TYPE: &str = "application/x-www-form-urlencoded;charset=UTF-8";

/// The `Content-Type` of a form encoded with `boundary` (`encode`).
pub fn content_type(boundary: &str) -> String {
  format!("{MULTIPART_ESSENCE}; boundary={boundary}")
}

const CRLF: &[u8] = b"\r\n";
const HEADER_END: &[u8] = b"\r\n\r\n";
const DASHES: &[u8] = b"--";

/// One entry of a form: a text value, or a file with its name and type.
#[derive(Clone)]
pub enum Entry {
  Text { name: String, value: String },
  File { name: String, filename: String, content_type: String, blob: Blob },
}

/// Why a body is no `multipart/form-data` this parser takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
  /// The body has more parts than the bound, which is named.
  TooManyParts(usize),
  /// A part's header block is longer than `PART_HEADER_MAX_BYTES`.
  HeaderTooLarge,
  /// The boundary is empty or longer than `BOUNDARY_MAX_LEN`.
  BadBoundary,
  /// The body is not well formed; the text says where.
  Malformed(&'static str),
  /// A `multipart/form-data` type without a `boundary` (`parse_form`).
  NoBoundary,
  /// A type that is neither form type (`parse_form`).
  NotAForm,
}

impl std::fmt::Display for ParseError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      ParseError::TooManyParts(max) => write!(f, "the form has more parts than maxParts ({max})"),
      ParseError::HeaderTooLarge => write!(f, "a part's headers are longer than {PART_HEADER_MAX_BYTES} bytes"),
      ParseError::BadBoundary => write!(f, "the boundary must have 1 to {BOUNDARY_MAX_LEN} characters"),
      ParseError::Malformed(what) => write!(f, "the multipart body is malformed: {what}"),
      ParseError::NoBoundary => write!(f, "the {MULTIPART_ESSENCE} type names no boundary"),
      ParseError::NotAForm => write!(f, "the body is neither {MULTIPART_ESSENCE} nor {URLENCODED_ESSENCE}"),
    }
  }
}

impl std::error::Error for ParseError {}

/// A new boundary: a fixed prefix and `BOUNDARY_RANDOM_CHARS` letters and
/// digits from the OS random source (`forge::random`), so a peer that sees
/// boundaries cannot predict the next one and forge a part with field text
/// it supplies. Each character is drawn uniformly: a random byte at or past
/// the largest multiple of the alphabet's size is drawn again, so no
/// character is more likely than another. `Err` when the OS source fails.
pub fn boundary() -> Result<String, crate::random::RandomError> {
  let alphabet = BOUNDARY_ALPHABET.len();
  // The bytes below this bound map onto the alphabet evenly.
  let bound = u8::MAX as usize + 1 - (u8::MAX as usize + 1) % alphabet;
  let mut out = String::from(BOUNDARY_PREFIX);
  let mut drawn = 0;
  let mut bytes = [0u8; BOUNDARY_RANDOM_CHARS];
  while drawn < BOUNDARY_RANDOM_CHARS {
    crate::random::fill(&mut bytes)?;
    for byte in bytes.iter().map(|&b| b as usize).filter(|&b| b < bound).take(BOUNDARY_RANDOM_CHARS - drawn) {
      out.push(BOUNDARY_ALPHABET[byte % alphabet] as char);
      drawn += 1;
    }
  }
  Ok(out)
}

/// The HTML standard's line break rule for a name and a text value: a CR
/// or LF alone becomes CRLF.
fn crlf(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  let mut chars = text.chars().peekable();
  while let Some(c) = chars.next() {
    match c {
      '\r' => {
        out.push_str("\r\n");
        if chars.peek() == Some(&'\n') {
          chars.next();
        }
      }
      '\n' => out.push_str("\r\n"),
      c => out.push(c),
    }
  }
  out
}

/// The HTML standard's escape of a name or file name in a header: LF, CR
/// and `"` as `%0A`, `%0D` and `%22`.
fn escape(text: &str) -> String {
  text.replace('\n', "%0A").replace('\r', "%0D").replace('"', "%22")
}

/// The escapes of `escape` decoded, in one pass (any case of the hex
/// digits), as undici's parser does: a name or file name comes back as it
/// was sent. Any other `%` sequence stays as it is.
fn unescape(text: &str) -> String {
  /// What each escape stands for.
  const ESCAPES: [(&str, char); 3] = [("%0A", '\n'), ("%0D", '\r'), ("%22", '"')];
  let mut out = String::with_capacity(text.len());
  let mut rest = text;
  while let Some(at) = rest.find('%') {
    out.push_str(&rest[..at]);
    let tail = &rest[at..];
    match ESCAPES.iter().find(|(escape, _)| tail.get(..escape.len()).is_some_and(|t| t.eq_ignore_ascii_case(escape))) {
      Some((escape, c)) => {
        out.push(*c);
        rest = &tail[escape.len()..];
      }
      None => {
        out.push('%');
        rest = &tail[1..];
      }
    }
  }
  out.push_str(rest);
  out
}

/// The type a file part is sent with: its blob's, when it is one header
/// value can carry, else `FILE_DEFAULT_TYPE`.
fn file_type(content_type: &str) -> &str {
  match !content_type.is_empty() && content_type.chars().all(|c| ('\u{20}'..='\u{7E}').contains(&c)) {
    true => content_type,
    false => FILE_DEFAULT_TYPE,
  }
}

/// The HTML standard's `multipart/form-data` encoding of `entries` with
/// `boundary`, as a blob whose file parts are the entries' own.
pub fn encode(boundary: &str, entries: &[Entry]) -> Blob {
  let mut blobs = Vec::new();
  let mut head = String::new();
  for entry in entries {
    head.push_str(&format!("--{boundary}\r\n"));
    match entry {
      Entry::Text { name, value } => {
        let name = escape(&crlf(name));
        head.push_str(&format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n{}\r\n", crlf(value)));
      }
      Entry::File { name, filename, content_type, blob } => {
        let (name, filename) = (escape(&crlf(name)), escape(filename));
        head.push_str(&format!("Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\n"));
        head.push_str(&format!("Content-Type: {}\r\n\r\n", file_type(content_type)));
        blobs.push(Blob::from_bytes(std::mem::take(&mut head).into_bytes()));
        blobs.push(blob.clone());
        head.push_str("\r\n");
      }
    }
  }
  head.push_str(&format!("--{boundary}--\r\n"));
  blobs.push(Blob::from_bytes(head.into_bytes()));
  Blob::concat(blobs)
}

/// Where `needle` first is in `haystack` from `from` on.
fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
  let rest = haystack.get(from..)?;
  rest.windows(needle.len()).position(|window| window == needle).map(|at| at + from)
}

/// Parse a `multipart/form-data` body with `boundary` into its entries, in
/// order: a part whose `Content-Disposition` has a `filename` is a file (a
/// slice of `body`, its type the part's `Content-Type` or `text/plain`),
/// any other is text, decoded as UTF-8 without BOM. A preamble before the
/// first boundary and an epilogue after the last are ignored. At most
/// `max_parts` parts (`None`: no bound).
pub fn parse(body: Bytes, boundary: &str, max_parts: Option<usize>) -> Result<Vec<Entry>, ParseError> {
  if boundary.is_empty() || boundary.chars().count() > BOUNDARY_MAX_LEN {
    return Err(ParseError::BadBoundary);
  }
  let delimiter = [DASHES, boundary.as_bytes()].concat();
  let line_delimiter = [CRLF, delimiter.as_slice()].concat();
  let mut at = match body.starts_with(&delimiter) {
    true => delimiter.len(),
    false => match find(&body, &line_delimiter, 0) {
      Some(found) => found + line_delimiter.len(),
      None => return Err(ParseError::Malformed("no boundary")),
    },
  };
  let mut entries = Vec::new();
  loop {
    // After a delimiter: `--` closes the body, else padding and a line end.
    let rest = &body[at..];
    if rest.starts_with(DASHES) {
      return Ok(entries);
    }
    let padding = rest.iter().take_while(|&&b| is_tab_or_space(char::from(b))).count();
    if !rest[padding..].starts_with(CRLF) {
      return Err(ParseError::Malformed("a boundary line does not end"));
    }
    at += padding + CRLF.len();
    if let Some(max) = max_parts.filter(|&max| entries.len() >= max) {
      return Err(ParseError::TooManyParts(max));
    }
    // The header block, up to an empty line.
    let headers_end = match body[at..].starts_with(CRLF) {
      true => at,
      false => match find(&body[..body.len().min(at + PART_HEADER_MAX_BYTES + HEADER_END.len())], HEADER_END, at) {
        Some(end) => end,
        None if body.len() - at >= PART_HEADER_MAX_BYTES => return Err(ParseError::HeaderTooLarge),
        None => return Err(ParseError::Malformed("a part's headers do not end")),
      },
    };
    let headers = crate::encoding::utf8_decode_without_bom(&body[at..headers_end]);
    let content_start = match headers_end == at {
      true => at + CRLF.len(),
      false => headers_end + HEADER_END.len(),
    };
    let Some(content_end) = find(&body, &line_delimiter, content_start) else {
      return Err(ParseError::Malformed("no closing boundary"));
    };
    entries.push(entry_of(&headers, body.slice(content_start..content_end))?);
    at = content_end + line_delimiter.len();
  }
}

/// The entries of a form body by its `Content-Type` value (the Fetch
/// standard's `formData()`): `multipart/form-data` with a `boundary` (files
/// as slices of the body), or `application/x-www-form-urlencoded`
/// (`url::parse_query`); any other type, or none, is `NotAForm`. At most
/// `max_parts` entries.
pub fn parse_form(body: Bytes, content_type: Option<&str>, max_parts: Option<usize>) -> Result<Vec<Entry>, ParseError> {
  match content_type.and_then(crate::mime::extract) {
    Some(mime) if mime.essence() == MULTIPART_ESSENCE => {
      let Some(boundary) = mime.param("boundary") else {
        return Err(ParseError::NoBoundary);
      };
      parse(body, boundary, max_parts)
    }
    Some(mime) if mime.essence() == URLENCODED_ESSENCE => {
      let pairs = match max_parts {
        Some(max) => crate::url::parse_query_at_most(&body, max).ok_or(ParseError::TooManyParts(max))?,
        None => crate::url::parse_query(&body),
      };
      Ok(pairs.into_iter().map(|(name, value)| Entry::Text { name, value }).collect())
    }
    _ => Err(ParseError::NotAForm),
  }
}

/// The entry of one part, from its header block and its content.
fn entry_of(headers: &str, content: Bytes) -> Result<Entry, ParseError> {
  let mut disposition = None;
  let mut content_type = None;
  for line in headers.split("\r\n").filter(|line| !line.is_empty()) {
    let Some((name, value)) = line.split_once(':') else {
      return Err(ParseError::Malformed("a header line has no colon"));
    };
    let value = value.trim_matches(is_tab_or_space);
    match name.trim().to_ascii_lowercase().as_str() {
      "content-disposition" => disposition = Some(value.to_string()),
      "content-type" => content_type = Some(value.to_string()),
      _ => {}
    }
  }
  let Some(disposition) = disposition else {
    return Err(ParseError::Malformed("a part has no Content-Disposition"));
  };
  let params = disposition_params(&disposition)?;
  let param = |key: &str| params.iter().find(|(name, _)| name == key).map(|(_, value)| value.clone());
  let Some(name) = param("name") else {
    return Err(ParseError::Malformed("a part's Content-Disposition has no name"));
  };
  Ok(match param("filename") {
    Some(filename) => {
      let content_type = crate::mime::normalize_blob_type(content_type.as_deref().unwrap_or(PARSED_FILE_DEFAULT_TYPE));
      Entry::File { name, filename, content_type, blob: Blob::from_bytes(content) }
    }
    None => Entry::Text { name, value: crate::encoding::utf8_decode_without_bom(&content) },
  })
}

/// The parameters of a `form-data` disposition (`form-data; name="a";
/// filename="b"`), names in lower case, the first of a repeated name kept.
/// A value is a token, or a quoted string that ends at the next `"`: a
/// backslash is no escape (browsers send a Windows path as it is), and the
/// HTML standard's escapes are decoded (`unescape`). `filename*` is a
/// parameter like any other, so it is not read as the file name.
fn disposition_params(value: &str) -> Result<Vec<(String, String)>, ParseError> {
  let chars: Vec<char> = value.chars().collect();
  let kind_end = chars.iter().position(|&c| c == ';').unwrap_or(chars.len());
  let kind: String = chars[..kind_end].iter().collect();
  if !kind.trim().eq_ignore_ascii_case("form-data") {
    return Err(ParseError::Malformed("a part's Content-Disposition is not form-data"));
  }
  let mut params: Vec<(String, String)> = Vec::new();
  let mut at = kind_end;
  while at < chars.len() {
    // At a `;`.
    at += 1;
    while at < chars.len() && is_tab_or_space(chars[at]) {
      at += 1;
    }
    let name_start = at;
    while at < chars.len() && chars[at] != '=' && chars[at] != ';' {
      at += 1;
    }
    let name: String = chars[name_start..at].iter().collect::<String>().trim().to_ascii_lowercase();
    if at >= chars.len() || chars[at] == ';' {
      continue;
    }
    // At the `=`.
    at += 1;
    let raw = if at < chars.len() && chars[at] == '"' {
      at += 1;
      let Some(end) = chars[at..].iter().position(|&c| c == '"').map(|end| at + end) else {
        return Err(ParseError::Malformed("a quoted parameter does not end"));
      };
      let raw: String = chars[at..end].iter().collect();
      at = end + 1;
      while at < chars.len() && chars[at] != ';' {
        at += 1;
      }
      raw
    } else {
      let start = at;
      while at < chars.len() && chars[at] != ';' {
        at += 1;
      }
      chars[start..at].iter().collect::<String>().trim().to_string()
    };
    let param = unescape(&raw);
    if !name.is_empty() && !params.iter().any(|(held, _)| *held == name) {
      params.push((name, param));
    }
  }
  Ok(params)
}
