use std::time::{Duration, Instant};

use crate::discovery::names::{DnsRecord, Names, Resolved};
use crate::discovery::table::Table;

const HOST: &str = "main.local";
/// Past the time a name is resolved again.
const LATER: Duration = Duration::from_secs(16);

fn pointer(gone: bool) -> DnsRecord {
  DnsRecord::Pointer { instance: "C".to_string(), gone }
}

fn service(host: &str, port: u16) -> DnsRecord {
  DnsRecord::Service { instance: "C".to_string(), host: host.to_string(), port }
}

fn text(value: &str) -> DnsRecord {
  DnsRecord::Text { instance: "C".to_string(), txt: vec![("a".to_string(), value.to_string())] }
}

fn address(host: &str, ip: &str) -> DnsRecord {
  DnsRecord::Address { host: host.to_string(), ip: ip.parse().expect("an address") }
}

fn resolved(host: &str, port: u16, value: &str, addresses: &[&str]) -> Resolved {
  Resolved {
    host: host.to_string(),
    port,
    txt: Some(vec![("a".to_string(), value.to_string())]),
    addresses: addresses.iter().map(|ip| ip.parse().expect("an address")).collect(),
    interface: Some(19),
  }
}

/// Every service as "host:port a [addresses]".
fn shown(table: &Table) -> Vec<String> {
  let line = |service: crate::discovery::Service| {
    let addresses: Vec<String> = service.addresses.iter().map(ToString::to_string).collect();
    format!("{}:{} {} {}", service.host.unwrap_or_default(), service.port, service.txt[0].1, addresses.join(","))
  };
  table.services().into_iter().map(line).collect()
}

fn start() -> (Names, Table, Instant) {
  (Names::default(), Table::new("_t._tcp".to_string(), 8), Instant::now())
}

// The sequence Windows 11 gave: the pointer alone, then the whole in pairs,
// the second of a pair without the IPv4 address.
#[test]
fn reports_in_parts_make_one_steady_service() {
  let (mut names, mut table, now) = start();
  names.report(&[pointer(false)], now, &mut table);
  assert!(shown(&table).is_empty());
  assert_eq!(names.due(now).as_deref(), Some("C"), "nothing is known: resolve");
  assert_eq!(names.due(now), None, "one at a time");
  let v6 = address(HOST, "2001:db8::2");
  let whole = [pointer(false), service(HOST, 1), text("1"), address(HOST, "192.0.2.2"), v6.clone()];
  let part = [pointer(false), service(HOST, 1), text("1"), v6];
  names.report(&whole, now, &mut table);
  let steady = shown(&table);
  assert_eq!(steady, ["main.local:1 1 192.0.2.2,2001:db8::2"]);
  names.report(&part, now, &mut table);
  assert_eq!(shown(&table), steady);
  names.resolved("C", Some(resolved(HOST, 1, "1", &["192.0.2.2"])), now, &mut table);
  assert_eq!(shown(&table), steady, "a resolve gives one address of more");
  // Goodbye, and back on another port.
  names.report(&[pointer(true), service(HOST, 1), text("1")], now, &mut table);
  assert!(shown(&table).is_empty());
  names.report(&[pointer(false), service(HOST, 2), text("3"), address(HOST, "192.0.2.2")], now, &mut table);
  assert_eq!(shown(&table), ["main.local:2 3 192.0.2.2"]);
}

// What Windows gives: the attributes come in a report of their own.
#[test]
fn a_service_is_shown_with_its_attributes_and_not_before() {
  let (mut names, mut table, now) = start();
  let place = [pointer(false), service(HOST, 1), address(HOST, "192.0.2.2")];
  names.report(&place, now, &mut table);
  assert!(shown(&table).is_empty());
  assert_eq!(names.due(now).as_deref(), Some("C"));
  names.report(&place, now, &mut table);
  let without = Resolved { txt: None, ..resolved(HOST, 1, "", &["192.0.2.2"]) };
  names.resolved("C", Some(without.clone()), now, &mut table);
  assert!(shown(&table).is_empty());
  assert_eq!(names.due(now).as_deref(), Some("C"), "they still lacked in a report meanwhile");
  names.report(&[text("1")], now, &mut table);
  assert_eq!(shown(&table), ["main.local:1 1 192.0.2.2"]);
  // Changed in place, and kept by a resolve that does not know them.
  names.report(&[text("2")], now, &mut table);
  assert_eq!(shown(&table), ["main.local:1 2 192.0.2.2"]);
  names.resolved("C", Some(without), now, &mut table);
  assert_eq!(shown(&table), ["main.local:1 2 192.0.2.2"]);
  names.report(&place, now, &mut table);
  assert_eq!(names.due(now), None, "all is known");
  // Of a name that is not there.
  names.report(&[pointer(true)], now, &mut table);
  names.report(&[text("3")], now, &mut table);
  assert!(shown(&table).is_empty() && !names.has("C"));
}

#[test]
fn a_change_nobody_reports_shows_at_the_next_resolve() {
  let (mut names, mut table, now) = start();
  names.seen("C", now, &mut table);
  assert_eq!(names.due(now).as_deref(), Some("C"));
  names.resolved("C", Some(resolved(HOST, 1, "1", &["192.0.2.2", "fe80::1"])), now, &mut table);
  assert_eq!(shown(&table), ["main.local:1 1 192.0.2.2,fe80::1%19"]);
  assert_eq!(names.due(now), None);
  let later = names.next_due().expect("asked again");
  assert!(later > now && later <= now + LATER);
  assert_eq!(names.due(later).as_deref(), Some("C"));
  // Another host took the name: nothing of the old one stays.
  names.resolved("C", Some(resolved("two.local", 5, "2", &["192.0.2.5"])), later, &mut table);
  assert_eq!(shown(&table), ["two.local:5 2 192.0.2.5"]);
  // The host has another address.
  names.seen("C", later, &mut table);
  names.due(later);
  names.resolved("C", Some(resolved("two.local", 5, "2", &["192.0.2.6"])), later, &mut table);
  assert_eq!(shown(&table), ["two.local:5 2 192.0.2.6"]);
}

#[test]
fn a_service_that_stays_silent_goes_and_comes_back() {
  let (mut names, mut table, mut now) = start();
  names.seen("C", now, &mut table);
  let mut answer = |answer: Option<Resolved>, names: &mut Names, table: &mut Table| {
    now = names.next_due().expect("asked again");
    assert_eq!(names.due(now).as_deref(), Some("C"));
    names.resolved("C", answer, now, table);
    shown(table).len()
  };
  let good = || Some(resolved(HOST, 1, "1", &["192.0.2.2"]));
  assert_eq!(answer(good(), &mut names, &mut table), 1);
  assert_eq!(answer(None, &mut names, &mut table), 1, "one lost answer");
  assert_eq!(answer(good(), &mut names, &mut table), 1);
  assert_eq!(answer(None, &mut names, &mut table), 1);
  assert_eq!(answer(None, &mut names, &mut table), 0, "two in a row");
  assert_eq!(answer(good(), &mut names, &mut table), 1);
}

#[test]
fn a_service_that_stays_silent_is_asked_ever_less_until_it_is_seen_again() {
  let (mut names, mut table, start) = start();
  let mut now = start;
  names.seen("C", now, &mut table);
  let expected = [15, 30, 60, 120, 240, 480, 960, 1920, 3840];
  for wait in expected {
    names.due(now);
    names.resolved("C", None, now, &mut table);
    let next = names.next_due().expect("asked again");
    assert_eq!((next - now).as_secs(), wait);
    now = next;
  }
  names.due(now);
  names.resolved("C", None, now, &mut table);
  assert_eq!(names.next_due(), None);
  names.seen("C", now, &mut table);
  assert_eq!(names.next_due(), Some(now));
}

#[test]
fn a_name_that_waited_for_room_is_resolved_when_there_is() {
  let (mut names, _, now) = start();
  let mut table = Table::new("_test._tcp".to_string(), 1);
  names.seen("A", now, &mut table);
  names.seen("B", now, &mut table);
  assert_eq!((names.due(now).as_deref(), names.due(now)), (Some("A"), None));
  names.gone("A", now, &mut table);
  assert_eq!(names.due(now).as_deref(), Some("B"));
}

#[test]
fn an_answer_for_a_name_that_went_and_came_back_is_not_taken() {
  let (mut names, mut table, now) = start();
  names.seen("C", now, &mut table);
  names.due(now);
  names.gone("C", now, &mut table);
  names.seen("C", now, &mut table);
  names.resolved("C", Some(resolved(HOST, 1, "old", &["192.0.2.2"])), now, &mut table);
  assert!(shown(&table).is_empty());
  assert_eq!(names.due(now).as_deref(), Some("C"));
}

#[test]
fn a_full_table_resolves_no_more() {
  let (mut names, _, now) = start();
  let mut table = Table::new("_t._tcp".to_string(), 1);
  names.seen("A", now, &mut table);
  names.seen("B", now, &mut table);
  assert_eq!(names.due(now).as_deref(), Some("A"));
  assert_eq!(names.due(now), None);
}
