use crate::blob::Blob;
use crate::multipart::{boundary, content_type, encode, parse, Entry, ParseError};
use bytes::Bytes;

fn text(name: &str, value: &str) -> Entry {
  Entry::Text { name: name.to_string(), value: value.to_string() }
}

fn file(name: &str, filename: &str, content_type: &str, bytes: &'static [u8]) -> Entry {
  Entry::File {
    name: name.to_string(),
    filename: filename.to_string(),
    content_type: content_type.to_string(),
    blob: Blob::from_bytes(bytes),
  }
}

async fn encoded(boundary: &str, entries: &[Entry]) -> Bytes {
  Bytes::from(encode(boundary, entries).read().await.expect("read the encoded form"))
}

/// An entry as comparable text: `name=value`, or `name=filename;type;bytes`.
async fn shown(entry: &Entry) -> String {
  match entry {
    Entry::Text { name, value } => format!("{name}={value}"),
    Entry::File { name, filename, content_type, blob } => {
      let bytes = blob.read().await.expect("read the file part");
      format!("{name}={filename};{content_type};{}", String::from_utf8_lossy(&bytes))
    }
  }
}

async fn all_shown(entries: &[Entry]) -> Vec<String> {
  let mut out = Vec::new();
  for entry in entries {
    out.push(shown(entry).await);
  }
  out
}

#[test]
fn a_boundary_is_new_each_time_and_fits_the_limit() {
  let (a, b) = (boundary().expect("a boundary"), boundary().expect("a boundary"));
  assert_ne!(a, b);
  assert!(a.len() <= 70);
  assert!(a.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
}

#[test]
fn a_boundarys_random_part_uses_the_whole_alphabet() {
  // Over this many boundaries every one of the letters and digits shows up
  // (one is missed with odds below 1e-30), and nothing else does.
  const BOUNDARIES: usize = 200;
  // The random characters at the end of a boundary.
  const RANDOM_CHARS: usize = 24;
  // A to Z, a to z and 0 to 9.
  const ALPHANUMERICS: usize = 62;
  let mut seen = std::collections::BTreeSet::new();
  for _ in 0..BOUNDARIES {
    let b = boundary().expect("a boundary");
    let random = &b[b.len() - RANDOM_CHARS..];
    assert!(random.chars().all(|c| c.is_ascii_alphanumeric()), "{b}");
    seen.extend(random.chars());
  }
  assert_eq!(seen.len(), ALPHANUMERICS);
}

#[tokio::test]
async fn encode_then_parse_gives_the_entries_back() {
  let b = boundary().expect("a boundary");
  let entries =
    [text("a", "one"), file("f", "notes.txt", "text/plain", b"file bytes"), text("a", "two"), text("empty", "")];
  let body = encoded(&b, &entries).await;
  let parsed = parse(body, &b, None).expect("parse");
  assert_eq!(all_shown(&parsed).await, ["a=one", "f=notes.txt;text/plain;file bytes", "a=two", "empty="]);
  // A file without a type is sent as octet-stream, and read back so.
  let body = encoded(&b, &[file("f", "x.bin", "", b"\x00\x01")]).await;
  let parsed = parse(body, &b, None).expect("parse");
  assert_eq!(all_shown(&parsed).await, ["f=x.bin;application/octet-stream;\u{0}\u{1}"]);
}

#[tokio::test]
async fn names_are_escaped_and_line_breaks_normalized() {
  let b = "XyZ";
  let body = encoded(b, &[text("a\"b\nc", "x\ny\rz\r\nw"), file("n", "q\"\r\n.txt", "text/plain", b"")]).await;
  let text = String::from_utf8_lossy(&body);
  assert!(text.contains("name=\"a%22b%0D%0Ac\"\r\n\r\nx\r\ny\r\nz\r\nw\r\n"), "{text}");
  assert!(text.contains("filename=\"q%22%0D%0A.txt\""), "{text}");
  // The parser decodes the escapes: names come back as they were given,
  // a name's line break as CRLF (the encoder's rule).
  let parsed = parse(body, b, None).expect("parse");
  assert_eq!(all_shown(&parsed).await, ["a\"b\r\nc=x\r\ny\r\nz\r\nw", "n=q\"\r\n.txt;text/plain;"]);
}

#[test]
fn only_the_html_escapes_are_decoded() {
  let body = b"--b\r\nContent-Disposition: form-data; name=\"%0a%41%22%\"\r\n\r\nv\r\n--b--";
  let parsed = parse(Bytes::from_static(body), "b", None).expect("parse");
  assert!(matches!(&parsed[..], [Entry::Text { name, .. }] if name == "\n%41\"%"));
}

#[test]
fn a_backslash_in_a_quoted_value_is_no_escape() {
  let body = b"--b\r\nContent-Disposition: form-data; name=\"f\"; filename=\"C:\\dir\\file.txt\"\r\n\r\nx\r\n--b--";
  let parsed = parse(Bytes::from_static(body), "b", None).expect("parse");
  assert!(matches!(&parsed[..], [Entry::File { filename, .. }] if filename == "C:\\dir\\file.txt"));
}

#[test]
fn every_truncation_is_an_error_and_never_a_panic() {
  let b = "bound";
  let body = b"--bound\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nvalue\r\n--bound\r\nContent-Disposition: form-data; name=\"f\"; filename=\"f.txt\"\r\nContent-Type: text/plain\r\n\r\nbytes\r\n--bound--\r\n";
  assert!(parse(Bytes::from_static(body), b, None).is_ok());
  // Every cut before the end of the closing delimiter fails; the line end
  // after it is optional (RFC 2046's epilogue).
  let close_end = body.len() - "\r\n".len();
  for cut in 0..close_end {
    let result = parse(Bytes::copy_from_slice(&body[..cut]), b, None);
    assert!(result.is_err(), "a cut at {cut} parsed");
  }
  assert!(parse(Bytes::copy_from_slice(&body[..close_end]), b, None).is_ok());
  // Garbage of every shape: errors, never a panic.
  for garbage in [&b""[..], b"--", b"--bound", b"--bound\r", b"--bound \t\r\n\r\n", b"\r\n--bound\r\nX\r\n\r\n"] {
    assert!(parse(Bytes::copy_from_slice(garbage), b, None).is_err(), "{garbage:?}");
  }
}

#[test]
fn a_preamble_and_an_epilogue_are_ignored() {
  let body = b"preamble\r\n--b\r\nContent-Disposition: form-data; name=x\r\n\r\n1\r\n--b--\r\nepilogue";
  let parsed = parse(Bytes::from_static(body), "b", None).expect("parse");
  assert!(matches!(&parsed[..], [Entry::Text { name, value }] if name == "x" && value == "1"));
}

#[test]
fn a_part_header_block_over_the_ceiling_is_refused() {
  let long = "x".repeat(20 * 1024);
  let body = format!("--b\r\nContent-Disposition: form-data; name=\"a\"\r\nX-Long: {long}\r\n\r\nv\r\n--b--\r\n");
  assert_eq!(parse(Bytes::from(body), "b", None).err(), Some(ParseError::HeaderTooLarge));
}

#[test]
fn the_part_count_is_bounded() {
  let mut body = String::new();
  for i in 0..5 {
    body.push_str(&format!("--b\r\nContent-Disposition: form-data; name=\"n{i}\"\r\n\r\n{i}\r\n"));
  }
  body.push_str("--b--\r\n");
  let body = Bytes::from(body);
  assert_eq!(parse(body.clone(), "b", Some(5)).map(|e| e.len()), Ok(5));
  assert_eq!(parse(body.clone(), "b", Some(4)).err(), Some(ParseError::TooManyParts(4)));
  assert_eq!(parse(body.clone(), "b", None).map(|e| e.len()), Ok(5));
}

#[test]
fn a_missing_closing_boundary_is_an_error() {
  let body = b"--b\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nno end here";
  assert_eq!(parse(Bytes::from_static(body), "b", None).err(), Some(ParseError::Malformed("no closing boundary")));
}

#[test]
fn a_boundary_must_fit_the_limit() {
  let body = Bytes::from_static(b"--b--");
  assert_eq!(parse(body.clone(), "", None).err(), Some(ParseError::BadBoundary));
  assert_eq!(parse(body, &"b".repeat(71), None).err(), Some(ParseError::BadBoundary));
}

#[test]
fn a_part_needs_a_form_data_disposition_with_a_name() {
  for headers in
    ["Content-Type: text/plain", "Content-Disposition: attachment; name=a", "Content-Disposition: form-data"]
  {
    let body = format!("--b\r\n{headers}\r\n\r\nv\r\n--b--\r\n");
    assert!(parse(Bytes::from(body), "b", None).is_err(), "{headers}");
  }
}

#[tokio::test]
async fn a_file_part_is_a_slice_of_the_body() {
  let body =
    Bytes::from_static(b"--b\r\nContent-Disposition: form-data; name=f; filename=\"a%22b.txt\"\r\n\r\nxyz\r\n--b--");
  let parsed = parse(body.clone(), "b", None).expect("parse");
  let Entry::File { filename, content_type, blob, .. } = &parsed[0] else { panic!("not a file") };
  assert_eq!(filename, "a\"b.txt");
  // No Content-Type: text/plain (RFC 7578).
  assert_eq!(content_type, "text/plain");
  let bytes = blob.as_single_bytes().expect("one part");
  assert_eq!(&bytes[..], b"xyz");
  assert!(body.as_ptr_range().contains(&bytes.as_ptr()));
}

#[test]
fn a_text_value_is_utf8_without_bom_handling() {
  let body = Bytes::from_static(b"--b\r\nContent-Disposition: form-data; name=t\r\n\r\n\xEF\xBB\xBFok\xFF\r\n--b--");
  let parsed = parse(body, "b", None).expect("parse");
  assert!(matches!(&parsed[..], [Entry::Text { value, .. }] if value == "\u{FEFF}ok\u{FFFD}"));
}

#[test]
fn a_form_content_type_names_its_boundary() {
  assert_eq!(content_type("XyZ"), "multipart/form-data; boundary=XyZ");
}
