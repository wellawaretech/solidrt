// forge::header: the Fetch standard's method rules and its header list.

use crate::header::{forbids_body, normalize_method, HeaderList};

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
  list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
}

#[test]
fn a_method_is_normalized_as_the_standard_says() {
  assert_eq!(normalize_method("get").as_deref(), Ok("GET"));
  assert_eq!(normalize_method("Delete").as_deref(), Ok("DELETE"));
  // Only the six known methods are upper-cased.
  assert_eq!(normalize_method("patch").as_deref(), Ok("patch"));
  assert_eq!(normalize_method("x-custom").as_deref(), Ok("x-custom"));
  assert_eq!(normalize_method("trace"), Err("the method trace is forbidden".to_string()));
  assert_eq!(normalize_method("CONNECT"), Err("the method CONNECT is forbidden".to_string()));
  assert_eq!(normalize_method("TrAcK"), Err("the method TrAcK is forbidden".to_string()));
  assert_eq!(normalize_method("a b"), Err("\"a b\" is not a valid method".to_string()));
  assert_eq!(normalize_method(""), Err("\"\" is not a valid method".to_string()));
}

#[test]
fn get_and_head_forbid_a_body() {
  assert!(forbids_body("GET"));
  assert!(forbids_body("HEAD"));
  assert!(!forbids_body("POST"));
  // The rule takes a normalized method.
  assert!(!forbids_body("patch"));
}

#[test]
fn set_replaces_the_first_and_drops_the_rest() {
  let mut list = HeaderList::from_checked(pairs(&[("a", "1"), ("b", "2"), ("a", "3"), ("c", "4"), ("a", "5")]));
  list.set("a".to_string(), "x".to_string());
  assert_eq!(list.pairs(), pairs(&[("a", "x"), ("b", "2"), ("c", "4")]).as_slice());
  list.set("d".to_string(), "y".to_string());
  assert_eq!(list.pairs().last(), Some(&("d".to_string(), "y".to_string())));
}

#[test]
fn the_list_reads_and_deletes_by_name() {
  let mut list =
    HeaderList::from_checked(pairs(&[("a", "1"), ("set-cookie", "x=1"), ("a", "2"), ("set-cookie", "y=2")]));
  assert_eq!(list.get("a").as_deref(), Some("1, 2"));
  assert_eq!(list.get("set-cookie").as_deref(), Some("x=1, y=2"));
  assert_eq!(list.get("none"), None);
  assert_eq!(list.get_set_cookie(), vec!["x=1".to_string(), "y=2".to_string()]);
  assert!(list.contains("a"));
  list.delete("a");
  assert!(!list.contains("a"));
  list.append("b".to_string(), "3".to_string());
  assert_eq!(list.pairs(), pairs(&[("set-cookie", "x=1"), ("set-cookie", "y=2"), ("b", "3")]).as_slice());
  assert_eq!(list.sort_and_combine(), pairs(&[("b", "3"), ("set-cookie", "x=1"), ("set-cookie", "y=2")]));
}

#[test]
fn a_wire_list_has_lower_case_names() {
  let list = HeaderList::from_wire(pairs(&[("Content-Type", "text/plain"), ("X-A", "B")]));
  assert_eq!(list.pairs(), pairs(&[("content-type", "text/plain"), ("x-a", "B")]).as_slice());
}
