use crate::content::{parse_children, parse_stat, ContentChild, ContentKind, ContentStat};

#[test]
fn stat_record_parses() {
  assert_eq!(
    parse_stat("1234\t1700000000000\tfile"),
    Some(ContentStat { size: 1234, kind: ContentKind::File, mtime_ms: Some(1_700_000_000_000) })
  );
  assert_eq!(
    parse_stat("0\t0\tdirectory"),
    Some(ContentStat { size: 0, kind: ContentKind::Directory, mtime_ms: None })
  );
}

#[test]
fn empty_stat_record_is_no_document() {
  assert_eq!(parse_stat(""), None);
  assert_eq!(parse_stat("12\t3"), None);
}

#[test]
fn children_come_in_triples() {
  let triples: Vec<String> =
    ["content://a/1", "one.txt", "file", "content://a/2", "sub", "directory", "content://a/3", "dangling"]
      .iter()
      .map(|s| s.to_string())
      .collect();
  assert_eq!(
    parse_children(&triples),
    vec![
      ContentChild { uri: "content://a/1".to_string(), name: "one.txt".to_string(), kind: ContentKind::File },
      ContentChild { uri: "content://a/2".to_string(), name: "sub".to_string(), kind: ContentKind::Directory },
    ]
  );
}

#[cfg(not(target_os = "android"))]
#[test]
fn content_uris_are_unavailable_off_android() {
  // The reason alone: the caller names the call and the URI.
  let error = crate::content::stat("content://a/1").expect_err("no content providers here");
  assert_eq!(error, "content URIs are not available on this platform");
}
