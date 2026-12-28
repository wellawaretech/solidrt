use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::Duration;

use crate::discovery::table::{next_event, txt_entries, Record, Scope, Table, MAX_ADDRESSES};
use crate::discovery::{
  validate, validate_type, Address, DiscoveryError, Event, Offer, Service, Session, DEFAULT_MAX_SERVICES,
};

const TYPE: &str = "_test._tcp";
const LAN: Scope = Scope { interface: 2, family: 4 };
const LAN_V6: Scope = Scope { interface: 2, family: 6 };
const LOOPBACK: Scope = Scope { interface: 1, family: 4 };
const TIMEOUT: Duration = Duration::from_secs(5);

fn ip(text: &str) -> IpAddr {
  text.parse().expect("an address")
}

fn record(host: &str, port: u16, addresses: &[&str]) -> Record {
  let addresses = addresses.iter().map(|text| Address { ip: ip(text), zone: None }).collect();
  Record { host: host.to_string(), port, addresses, txt: Vec::new() }
}

fn table() -> Table {
  Table::new(TYPE.to_string(), DEFAULT_MAX_SERVICES)
}

/// A reader of `table`: everything that happened since the last read, as
/// "+name:port", "~name:port" and "-name:port".
#[derive(Default)]
struct Reader(BTreeMap<String, Service>);

impl Reader {
  fn read(&mut self, table: &Table) -> Vec<String> {
    let now = table.services();
    let mut lines = Vec::new();
    while let Some(event) = next_event(&mut self.0, &now) {
      let (sign, service) = match &event {
        Event::Found(service) => ('+', service),
        Event::Changed(service) => ('~', service),
        Event::Lost(service) => ('-', service),
      };
      lines.push(format!("{sign}{}:{}", service.name, service.port));
    }
    lines
  }
}

#[test]
fn a_service_is_found_once_it_can_be_used_and_lost_once() {
  let (mut table, mut reader) = (table(), Reader::default());
  assert!(table.seen("a", LAN));
  assert_eq!(reader.read(&table), Vec::<String>::new(), "a name alone");
  table.record("a", LAN, record("h", 80, &[]));
  assert_eq!(reader.read(&table), Vec::<String>::new(), "no address yet");
  table.record("a", LAN, record("h", 80, &["192.0.2.1"]));
  assert_eq!(reader.read(&table), ["+a:80"]);
  table.gone("a", LAN);
  assert_eq!(reader.read(&table), ["-a:80"]);
  assert_eq!(reader.read(&table), Vec::<String>::new());
}

#[test]
fn several_scopes_and_repeats_make_one_service() {
  let (mut table, mut reader) = (table(), Reader::default());
  for scope in [LAN, LAN_V6, LAN] {
    table.seen("a", scope);
  }
  table.record("a", LAN_V6, record("h", 80, &["2001:db8::1"]));
  table.record("a", LAN, record("h", 80, &["192.0.2.1"]));
  assert_eq!(reader.read(&table), ["+a:80"]);
  let addresses: Vec<String> = table.services()[0].addresses.iter().map(ToString::to_string).collect();
  assert_eq!(addresses, ["192.0.2.1", "2001:db8::1"], "IPv4 first");
  table.record("a", LAN, record("h", 80, &["192.0.2.1"]));
  assert_eq!(reader.read(&table), Vec::<String>::new(), "the same record again");
  table.gone("a", LAN);
  assert_eq!(reader.read(&table), ["~a:80"], "one address less");
  table.gone("a", LAN_V6);
  assert_eq!(reader.read(&table), ["-a:80"]);
}

// The three-host conflict the probes recorded: this machine held the name
// on port 4243, another took it on 4245, and the loopback entry of the old
// owner was never withdrawn.
#[test]
fn a_name_taken_by_another_host_is_the_new_owners() {
  let (mut table, mut reader) = (table(), Reader::default());
  for scope in [LAN, LOOPBACK] {
    table.seen("Same", scope);
  }
  table.record("Same", LAN, record("one.local", 4243, &["192.0.2.1"]));
  table.record("Same", LOOPBACK, record("one.local", 4243, &["127.0.0.1"]));
  assert_eq!(reader.read(&table), ["+Same:4243"]);
  assert_eq!(table.services()[0].addresses.len(), 1, "no loopback address beside a real one");
  table.record("Same", LAN, record("two.local", 4245, &["192.0.2.2"]));
  assert_eq!(reader.read(&table), ["~Same:4245"]);
  let service = &table.services()[0];
  assert_eq!((service.host.as_deref(), service.addresses[0].ip), (Some("two.local"), ip("192.0.2.2")));
  // Its resolver fails, though its name never goes.
  table.record_gone("Same", LOOPBACK);
  table.gone("Same", LAN);
  assert_eq!(reader.read(&table), ["-Same:4245"]);
}

#[test]
fn an_older_owner_in_another_scope_gives_nothing_and_its_repeat_does_not_take_the_name_back() {
  let mut table = table();
  table.seen("Same", LAN);
  table.seen("Same", LAN_V6);
  let old = record("one.local", 1, &["2001:db8::1"]);
  table.record("Same", LAN_V6, old.clone());
  table.record("Same", LAN, record("two.local", 2, &["192.0.2.2"]));
  table.record("Same", LAN_V6, old);
  let service = &table.services()[0];
  assert_eq!((service.port, service.addresses.len()), (2, 1));
}

#[test]
fn a_service_of_this_machine_only_is_reached_by_loopback() {
  let mut table = table();
  table.seen("a", LOOPBACK);
  table.record("a", LOOPBACK, record("h", 80, &["127.0.0.1"]));
  assert_eq!(table.services()[0].addresses[0].ip, ip("127.0.0.1"));
}

// What macOS gives for a service of its own.
#[test]
fn the_link_local_address_of_the_loopback_interface_goes_with_it() {
  let mut table = table();
  table.seen("a", LOOPBACK);
  let mut own = record("h", 80, &["127.0.0.1", "::1"]);
  own.addresses.extend(Address::seen_on(ip("fe80::1"), Some(1)));
  table.record("a", LOOPBACK, own);
  assert_eq!(table.services()[0].addresses.len(), 3);
  table.seen("a", LAN);
  table.record("a", LAN, record("h", 80, &["192.0.2.1"]));
  let addresses: Vec<String> = table.services()[0].addresses.iter().map(ToString::to_string).collect();
  assert_eq!(addresses, ["192.0.2.1"]);
}

#[test]
fn a_late_record_of_a_gone_name_is_dropped() {
  let mut table = table();
  table.seen("a", LAN);
  table.gone("a", LAN);
  table.record("a", LAN, record("h", 80, &["192.0.2.1"]));
  assert!(table.services().is_empty());
}

#[test]
fn a_full_table_takes_no_other_name_until_there_is_room() {
  let mut table = Table::new(TYPE.to_string(), 2);
  assert!(table.seen("a", LAN) && table.seen("b", LAN));
  assert!(!table.seen("c", LAN));
  assert!(table.seen("a", LAN_V6), "a name it holds");
  table.gone("b", LAN);
  assert!(table.seen("c", LAN));
}

#[test]
fn a_name_that_found_no_room_waits_for_it() {
  let mut table = Table::new(TYPE.to_string(), 1);
  table.seen("a", LAN);
  for (name, scope) in [("b", LAN), ("b", LAN_V6), ("c", LAN), ("d", LAN)] {
    assert!(!table.seen(name, scope));
  }
  assert!(table.admit().is_empty(), "no room");
  table.gone("c", LAN);
  table.gone("a", LAN);
  let b = |scope| ("b".to_string(), scope);
  assert_eq!(table.admit(), [b(LAN), b(LAN_V6)]);
  table.gone("b", LAN);
  table.gone("b", LAN_V6);
  assert_eq!(table.admit(), [("d".to_string(), LAN)], "c went while it waited");
}

#[test]
fn a_peer_with_any_number_of_addresses_gives_a_few() {
  let mut table = table();
  table.seen("a", LAN);
  let addresses: Vec<String> = (0..200).map(|last| format!("192.0.2.{last}")).collect();
  table.record("a", LAN, record("h", 1, &addresses.iter().map(String::as_str).collect::<Vec<_>>()));
  assert_eq!(table.services()[0].addresses.len(), MAX_ADDRESSES);
}

#[test]
fn a_reader_that_was_away_gets_the_latest_state_once() {
  let (mut table, mut reader) = (table(), Reader::default());
  table.seen("a", LAN);
  table.seen("b", LAN);
  table.record("a", LAN, record("h", 1, &["192.0.2.1"]));
  assert_eq!(reader.read(&table), ["+a:1"]);
  for port in 2..50 {
    table.record("a", LAN, record("h", port, &["192.0.2.1"]));
  }
  table.record("b", LAN, record("h", 7, &["192.0.2.1"]));
  assert_eq!(reader.read(&table), ["~a:49", "+b:7"]);
  table.gone("a", LAN);
  table.seen("a", LAN);
  table.record("a", LAN, record("h", 49, &["192.0.2.1"]));
  assert_eq!(reader.read(&table), Vec::<String>::new(), "gone and back unseen");
}

#[test]
fn a_link_local_address_carries_its_zone_or_is_left_out() {
  let link_local = ip("fe80::1");
  assert_eq!(Address::seen_on(link_local, Some(3)).map(|address| address.to_string()).as_deref(), Some("fe80::1%3"));
  assert_eq!(Address::seen_on(link_local, None), None);
  assert_eq!(Address::seen_on(ip("192.0.2.1"), Some(3)).map(|a| a.to_string()).as_deref(), Some("192.0.2.1"));
}

#[test]
fn txt_follows_rfc_6763() {
  let strings: [&[u8]; 6] = [b"k=first", b"K=second", b"=no key", b"flag", b"empty=", b"eq=a=b"];
  let pair = |key: &str, value: &str| (key.to_string(), value.to_string());
  assert_eq!(txt_entries(strings), [pair("k", "first"), pair("flag", ""), pair("empty", ""), pair("eq", "a=b")]);
  let many: Vec<Vec<u8>> = (0..1000).map(|index| format!("k{index}=v").into_bytes()).collect();
  assert_eq!(txt_entries(many.iter().map(Vec::as_slice)).len(), 64);
}

fn offer(name: Option<&str>) -> Offer {
  let txt = vec![("k".to_string(), "v".to_string())];
  Offer { service_type: TYPE.to_string(), port: 80, name: name.map(str::to_string), txt }
}

#[test]
fn validate_holds_the_contract() {
  for good in ["_a._tcp", "_my-game2._udp", "_abcdefghijklmno._tcp"] {
    assert_eq!(validate_type(good), Ok(()), "{good}");
  }
  for bad in ["", "a._tcp", "_a", "_a._sctp", "_._tcp", "_-a._tcp", "_a-._tcp", "_a--b._tcp", "_12._tcp", "_a_b._tcp"] {
    assert!(matches!(validate_type(bad), Err(DiscoveryError::Invalid(_))), "{bad}");
  }
  assert!(validate_type("_abcdefghijklmnop._tcp").is_err(), "16 letters");
  assert!(validate_type("_a._tcp.local").is_err());

  let is_invalid = |offer: &Offer| matches!(validate(offer), Err(DiscoveryError::Invalid(_)));
  assert_eq!(validate(&offer(None)), Ok(()));
  assert_eq!(validate(&offer(Some(&"n".repeat(63)))), Ok(()));
  assert!(is_invalid(&Offer { port: 0, ..offer(None) }));
  assert!(is_invalid(&offer(Some(""))));
  assert!(is_invalid(&offer(Some(&"n".repeat(64)))));
  assert!(is_invalid(&offer(Some("a\nb"))));
  let with = |entries: &[(&str, &str)]| {
    let txt = entries.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect();
    Offer { txt, ..offer(None) }
  };
  assert_eq!(validate(&with(&[("k", &"v".repeat(253))])), Ok(()));
  assert!(is_invalid(&with(&[("k", &"v".repeat(254))])));
  assert!(is_invalid(&with(&[("", "v")])));
  assert!(is_invalid(&with(&[("a=b", "v")])));
  assert!(is_invalid(&with(&[("k", "1"), ("K", "2")])));
  let long = "v".repeat(250);
  assert!(is_invalid(&with(&[("a", &long), ("b", &long), ("c", &long), ("d", &long), ("e", &long), ("f", &long)])));
}

fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
  let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().expect("a runtime");
  runtime.block_on(async { tokio::time::timeout(TIMEOUT, future).await.expect("an answer in time") })
}

#[test]
fn a_local_session_sees_its_own_and_withdraws_it() {
  block_on(async {
    let session = Session::new();
    session.set_local();
    let first = session.advertise(offer(Some("Game")), TIMEOUT).await.expect("advertise");
    let browser = session.browse(TYPE, DEFAULT_MAX_SERVICES, TIMEOUT).await.expect("browse");
    let other = session.browse("_other._tcp", DEFAULT_MAX_SERVICES, TIMEOUT).await.expect("browse");
    let mut events = browser.events();
    assert!(matches!(events.next().await, Ok(Some(Event::Found(service))) if service.name == "Game"));
    let second = session.advertise(offer(Some("Game")), TIMEOUT).await.expect("advertise");
    assert_eq!((first.name(), second.name()), ("Game".to_string(), "Game (2)".to_string()));
    assert!(matches!(events.next().await, Ok(Some(Event::Found(service))) if service.name == "Game (2)"));
    first.close().await;
    first.close().await;
    assert!(matches!(events.next().await, Ok(Some(Event::Lost(service))) if service.name == "Game"));
    assert_eq!((first.closed().await, first.renamed(String::new()).await), (Ok(()), None));
    assert_eq!((browser.services().len(), other.services().len()), (1, 0));
    // A second reader starts with what is there, and takes nothing from
    // the first.
    assert!(matches!(browser.events().next().await, Ok(Some(Event::Found(service))) if service.name == "Game (2)"));
    drop((second, first, session.advertise(offer(Some("Last")), TIMEOUT).await));
    assert!(matches!(events.next().await, Ok(Some(Event::Found(service))) if service.name == "Last"));
    assert_eq!(browser.services().len(), 2, "announced until closed, whoever holds it");
    browser.close();
    assert_eq!(events.next().await, Ok(None));
    assert!(browser.services().is_empty());
  });
}

#[test]
fn a_session_that_ends_withdraws_what_the_app_still_holds() {
  block_on(async {
    let session = Session::new();
    session.set_local();
    let advertisement = session.advertise(offer(None), TIMEOUT).await.expect("advertise");
    let browser = session.browse(TYPE, DEFAULT_MAX_SERVICES, TIMEOUT).await.expect("browse");
    let mut events = browser.events();
    drop(session);
    assert_eq!(advertisement.closed().await, Ok(()));
    assert_eq!(events.next().await, Ok(None));
  });
}

#[test]
fn a_session_answers_invalid_arguments_and_no_service() {
  block_on(async {
    let session = Session::new();
    assert!(matches!(session.browse("nope", 1, TIMEOUT).await, Err(DiscoveryError::Invalid(_))));
    // The unit tests have no arm.
    assert!(matches!(session.browse(TYPE, 1, TIMEOUT).await, Err(DiscoveryError::Unavailable)));
    assert!(matches!(session.advertise(offer(None), TIMEOUT).await, Err(DiscoveryError::Unavailable)));
  });
}

#[test]
fn a_rename_reaches_the_app_and_the_browsers() {
  block_on(async {
    let session = Session::new();
    session.set_local();
    let browser = session.browse(TYPE, DEFAULT_MAX_SERVICES, TIMEOUT).await.expect("browse");
    let advertisement = session.advertise(offer(Some("Desk")), TIMEOUT).await.expect("advertise");
    let renamed = advertisement.renamed("Desk".to_string());
    session.rename_local("Desk", "Desk (2)");
    assert_eq!(renamed.await.as_deref(), Some("Desk (2)"));
    assert_eq!(advertisement.name(), "Desk (2)");
    let names: Vec<String> = browser.services().into_iter().map(|service| service.name).collect();
    assert_eq!(names, ["Desk (2)"]);
    advertisement.close().await;
    assert!(browser.services().is_empty());
    assert_eq!(advertisement.renamed("Desk (2)".to_string()).await, None);
  });
}

#[test]
fn what_the_os_ends_tells_why_whenever_it_is_asked() {
  block_on(async {
    let session = Session::new();
    session.set_local();
    let browser = session.browse(TYPE, DEFAULT_MAX_SERVICES, TIMEOUT).await.expect("browse");
    let mut events = browser.events();
    let ended = session.advertise(offer(Some("A")), TIMEOUT).await.expect("advertise");
    let left = session.advertise(offer(Some("B")), TIMEOUT).await.expect("advertise");
    let (before, closed) = (ended.closed(), left.closed());
    left.close().await;
    session.fail_local(DiscoveryError::NotAllowed);
    assert_eq!(before.await, Err(DiscoveryError::NotAllowed));
    ended.close().await;
    assert_eq!(ended.closed().await, Err(DiscoveryError::NotAllowed), "also after a close");
    assert_eq!((closed.await, left.closed().await), (Ok(()), Ok(())), "closed before");
    assert_eq!(events.next().await, Err(DiscoveryError::NotAllowed));
    assert!(browser.services().is_empty());
  });
}

#[test]
fn a_session_takes_the_declared_types_only() {
  block_on(async {
    let session = Session::new();
    session.set_local();
    session.set_declared(vec!["_other._tcp".to_string()]);
    let undeclared = DiscoveryError::Undeclared(TYPE.to_string());
    assert_eq!(session.advertise(offer(None), TIMEOUT).await.err(), Some(undeclared.clone()));
    assert_eq!(session.browse(TYPE, DEFAULT_MAX_SERVICES, TIMEOUT).await.err(), Some(undeclared));
    assert!(session.browse("_OTHER._tcp", DEFAULT_MAX_SERVICES, TIMEOUT).await.is_ok());
  });
}
