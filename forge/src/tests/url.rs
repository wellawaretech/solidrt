// forge::url: the parser with and without a base, the setters (a refused one
// included), the component names, and the form-urlencoded query format.

use crate::url::{
  can_parse, parse, parse_query, parse_query_at_most, serialize_query, set, Component, SearchParams, UrlRecord,
};
use crate::value::Value;

fn record(input: &str) -> UrlRecord {
  parse(input, None).expect("a URL")
}

#[test]
fn parse_gives_every_component() {
  let r = record("http://token:secret@Host.example:1234/a/b?x=1#frag");
  assert_eq!(r.href, "http://token:secret@host.example:1234/a/b?x=1#frag");
  assert_eq!(r.origin, "http://host.example:1234");
  assert_eq!(r.protocol, "http:");
  assert_eq!(r.username, "token");
  assert_eq!(r.password, "secret");
  assert_eq!(r.host, "host.example:1234");
  assert_eq!(r.hostname, "host.example");
  assert_eq!(r.port, "1234");
  assert_eq!(r.pathname, "/a/b");
  assert_eq!(r.search, "?x=1");
  assert_eq!(r.hash, "#frag");
}

#[test]
fn a_default_port_and_empty_parts_are_empty_strings() {
  let r = record("https://example.com:443");
  assert_eq!(r.href, "https://example.com/");
  assert_eq!(r.port, "");
  assert_eq!(r.search, "");
  assert_eq!(r.hash, "");
  assert_eq!(r.username, "");
  assert_eq!(r.password, "");
}

#[test]
fn an_opaque_origin_is_null() {
  assert_eq!(record("data:text/plain,hi").origin, "null");
  assert_eq!(record("blob:https://example.com/id").origin, "https://example.com");
}

#[test]
fn parse_against_a_base() {
  let r = parse("../c?q#h", Some("http://example.com/a/b/")).expect("a relative URL");
  assert_eq!(r.href, "http://example.com/a/c?q#h");
  assert!(parse("/x", None).is_none(), "a relative URL without a base");
  assert!(parse("/x", Some("not a url")).is_none(), "a base that does not parse");
  assert!(parse("http://[::1", Some("http://example.com/")).is_none(), "an input that does not parse");
}

#[test]
fn can_parse_agrees_with_parse() {
  assert!(can_parse("http://example.com/", None));
  assert!(can_parse("x", Some("http://example.com/")));
  assert!(!can_parse("x", None));
  assert!(!can_parse("x", Some("y")));
}

#[test]
fn every_component_has_a_name() {
  let all = [
    ("href", Component::Href),
    ("protocol", Component::Protocol),
    ("username", Component::Username),
    ("password", Component::Password),
    ("host", Component::Host),
    ("hostname", Component::Hostname),
    ("port", Component::Port),
    ("pathname", Component::Pathname),
    ("search", Component::Search),
    ("hash", Component::Hash),
  ];
  for (name, component) in all {
    assert_eq!(Component::from_name(name), Some(component), "{name}");
  }
  assert_eq!(Component::from_name("origin"), None, "origin has no setter");
  assert_eq!(Component::from_name("Href"), None, "names are case-sensitive");
}

#[test]
fn each_setter_reparses() {
  let href = "http://example.com/a?x#y";
  let cases = [
    (Component::Protocol, "https", "https://example.com/a?x#y"),
    (Component::Username, "u", "http://u@example.com/a?x#y"),
    (Component::Password, "p", "http://:p@example.com/a?x#y"),
    (Component::Host, "other.example:8080", "http://other.example:8080/a?x#y"),
    (Component::Hostname, "other.example", "http://other.example/a?x#y"),
    (Component::Port, "81", "http://example.com:81/a?x#y"),
    (Component::Pathname, "b c", "http://example.com/b%20c?x#y"),
    (Component::Search, "?q=1", "http://example.com/a?q=1#y"),
    (Component::Search, "", "http://example.com/a#y"),
    (Component::Hash, "z", "http://example.com/a?x#z"),
    (Component::Hash, "", "http://example.com/a?x"),
    (Component::Href, "https://new.example/", "https://new.example/"),
  ];
  for (component, value, expected) in cases {
    let r = set(href, component, value).expect("a set on a URL");
    assert_eq!(r.href, expected, "{component:?} = {value:?}");
  }
}

#[test]
fn a_refused_setter_changes_nothing() {
  let file = "file:///tmp/x";
  assert_eq!(set(file, Component::Port, "80").expect("a record"), record(file));
  let opaque = "mailto:someone@example.com";
  assert_eq!(set(opaque, Component::Host, "example.org").expect("a record"), record(opaque));
  let http = "http://example.com/";
  assert_eq!(set(http, Component::Protocol, "mailto").expect("a record"), record(http));
  assert_eq!(set(http, Component::Port, "99999").expect("a record"), record(http));
}

#[test]
fn only_an_href_that_does_not_parse_is_none() {
  assert!(set("http://example.com/", Component::Href, "not a url").is_none());
  assert!(set("not a url", Component::Hash, "x").is_none(), "an href that is no URL");
}

#[test]
fn a_record_is_an_object_of_its_fields() {
  let Value::Map(pairs) = Value::from(record("http://example.com/")) else {
    panic!("a record is a map");
  };
  let keys: Vec<&str> = pairs.iter().map(|(k, _)| k.as_str()).collect();
  assert_eq!(
    keys,
    ["href", "origin", "protocol", "username", "password", "host", "hostname", "port", "pathname", "search", "hash"]
  );
  assert_eq!(pairs[0].1, Value::from("http://example.com/"));
}

#[test]
fn the_query_parser_decodes_plus_percent_and_bad_bytes() {
  let pairs = parse_query(b"a=1&b=x+y&c=%41%zz&&d&=e&f=%FF");
  let expected: Vec<(String, String)> =
    [("a", "1"), ("b", "x y"), ("c", "A%zz"), ("d", ""), ("", "e"), ("f", "\u{FFFD}")]
      .iter()
      .map(|(n, v)| (n.to_string(), v.to_string()))
      .collect();
  assert_eq!(pairs, expected);
}

#[test]
fn a_query_round_trips() {
  let pairs: Vec<(String, String)> = [("q", "a b&c=d"), ("emoji", "\u{1F600}"), ("safe", "*-._~"), ("", "")]
    .iter()
    .map(|(n, v)| (n.to_string(), v.to_string()))
    .collect();
  let text = serialize_query(&pairs);
  assert_eq!(text, "q=a+b%26c%3Dd&emoji=%F0%9F%98%80&safe=*-._%7E&=");
  assert_eq!(parse_query(text.as_bytes()), pairs);
}

#[test]
fn a_bounded_query_parse_stops_past_the_bound() {
  assert_eq!(parse_query_at_most(b"a=1&b=2", 2), Some(parse_query(b"a=1&b=2")));
  assert_eq!(parse_query_at_most(b"a=1&b=2&c=3", 2), None);
  assert_eq!(parse_query_at_most(b"", 0), Some(Vec::new()));
  // Many tiny pairs: the parse takes only one past the bound.
  let many = "a&".repeat(1_000_000);
  assert_eq!(parse_query_at_most(many.as_bytes(), 3), None);
  assert_eq!(parse_query_at_most(many.as_bytes(), usize::MAX).map(|pairs| pairs.len()), Some(1_000_000));
}

#[test]
fn credentials_are_a_username_or_a_password() {
  assert!(record("http://u@example.com/").has_credentials());
  assert!(record("http://:p@example.com/").has_credentials());
  assert!(!record("http://example.com/").has_credentials());
}

fn params(query: &str) -> SearchParams {
  SearchParams::from_query(query)
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
  list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
}

#[test]
fn search_params_read_and_change_as_the_standard_says() {
  let mut p = params("?a=1&b=2&a=3");
  assert_eq!(p.len(), 3);
  assert_eq!(p.get("a"), Some("1"));
  assert_eq!(p.get("x"), None);
  assert_eq!(p.get_all("a"), vec!["1".to_string(), "3".to_string()]);
  assert!(p.has("a", None) && p.has("a", Some("3")) && !p.has("a", Some("2")));
  assert_eq!(p.entry(1), Some(&("b".to_string(), "2".to_string())));
  assert_eq!(p.entry(3), None);
  p.append("c".to_string(), "x y".to_string());
  assert_eq!(p.serialize(), "a=1&b=2&a=3&c=x+y");
  p.delete("a", Some("3"));
  assert_eq!(p.pairs(), pairs(&[("a", "1"), ("b", "2"), ("c", "x y")]).as_slice());
  p.delete("a", None);
  assert_eq!(p.pairs(), pairs(&[("b", "2"), ("c", "x y")]).as_slice());
  // Only one leading `?` is the query's mark.
  assert_eq!(params("??a=1").pairs(), pairs(&[("?a", "1")]).as_slice());
  p.replace_with_query("?z=9");
  assert_eq!(p.pairs(), pairs(&[("z", "9")]).as_slice());
  assert!(params("").is_empty());
}

#[test]
fn search_params_set_keeps_the_first_place() {
  let mut p = params("a=1&b=2&a=3&a=4");
  p.set("a".to_string(), "x".to_string());
  assert_eq!(p.pairs(), pairs(&[("a", "x"), ("b", "2")]).as_slice());
  p.set("c".to_string(), "y".to_string());
  assert_eq!(p.pairs(), pairs(&[("a", "x"), ("b", "2"), ("c", "y")]).as_slice());
}

#[test]
fn search_params_sort_is_stable_in_utf16_order() {
  // U+FFFD sorts after U+1F600 in UTF-16 units (0xFFFD > 0xD83D), before it
  // in UTF-8 bytes.
  let mut p =
    SearchParams::from_pairs(pairs(&[("b", "1"), ("\u{FFFD}", "2"), ("a", "3"), ("\u{1F600}", "4"), ("b", "5")]));
  p.sort();
  assert_eq!(p.pairs(), pairs(&[("a", "3"), ("b", "1"), ("b", "5"), ("\u{1F600}", "4"), ("\u{FFFD}", "2")]).as_slice());
}
