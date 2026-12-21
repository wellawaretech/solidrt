use crate::mime::{extract, normalize_blob_type, parse};

fn serialized(value: &str) -> Option<String> {
  parse(value).map(|mime| mime.serialize())
}

#[test]
fn parses_as_the_mime_sniffing_standard_says() {
  assert_eq!(serialized("text/html;charset=gbk").as_deref(), Some("text/html;charset=gbk"));
  assert_eq!(serialized(" TEXT/HTML ; Charset=GBK ").as_deref(), Some("text/html;charset=GBK"));
  // A quoted value loses its quotes and escapes; one that needs them gets
  // them back.
  assert_eq!(serialized("text/html;charset=\"gbk\"").as_deref(), Some("text/html;charset=gbk"));
  assert_eq!(serialized("text/html;x=\"a b\\\"c\"").as_deref(), Some("text/html;x=\"a b\\\"c\""));
  // The first of a repeated parameter wins; a parameter without a value
  // or with a bad name is dropped.
  assert_eq!(serialized("text/html;charset=a;charset=b").as_deref(), Some("text/html;charset=a"));
  assert_eq!(serialized("text/html;charset;x=1").as_deref(), Some("text/html;x=1"));
  assert_eq!(serialized("text/html;=x;y=2").as_deref(), Some("text/html;y=2"));
  assert_eq!(serialized("text/html;x=").as_deref(), Some("text/html"));
  // An empty quoted value stays, quoted.
  assert_eq!(serialized("text/html;x=\"\"").as_deref(), Some("text/html;x=\"\""));
  // No MIME type at all.
  for bad in ["", "text", "text/", "/html", "te xt/html", "text/ht ml", "text/html\u{100}"] {
    assert_eq!(parse(bad), None, "{bad:?}");
  }
  let mime = parse("multipart/form-data; boundary=----abc").expect("multipart");
  assert_eq!(mime.essence(), "multipart/form-data");
  assert_eq!(mime.param("boundary"), Some("----abc"));
}

#[test]
fn extracts_the_type_of_a_content_type_value() {
  assert_eq!(extract("text/plain").map(|m| m.serialize()).as_deref(), Some("text/plain"));
  // The last value that parses wins; */* and garbage are skipped.
  assert_eq!(extract("text/plain, text/html").map(|m| m.serialize()).as_deref(), Some("text/html"));
  assert_eq!(extract("text/html, */*").map(|m| m.serialize()).as_deref(), Some("text/html"));
  assert_eq!(extract("text/html, nonsense").map(|m| m.serialize()).as_deref(), Some("text/html"));
  // The charset of an earlier value of the same essence carries over.
  assert_eq!(
    extract("text/html;charset=gbk, text/html").map(|m| m.serialize()).as_deref(),
    Some("text/html;charset=gbk")
  );
  // A comma inside quotes does not split.
  assert_eq!(extract("text/html;x=\"a,b\"").map(|m| m.serialize()).as_deref(), Some("text/html;x=\"a,b\""));
  assert_eq!(extract(""), None);
  assert_eq!(extract("nonsense"), None);
}

#[test]
fn a_blob_type_is_lower_case_printable_ascii_or_empty() {
  assert_eq!(normalize_blob_type("Text/HTML;Charset=UTF-8"), "text/html;charset=utf-8");
  assert_eq!(normalize_blob_type("text/\u{e9}"), "");
  assert_eq!(normalize_blob_type("text/plain\n"), "");
  assert_eq!(normalize_blob_type(""), "");
}
