//! The state table: what each platform's facts make of the services on the
//! network. Pure, and the same for every arm, so "found", "changed" and
//! "lost" mean one thing on every platform.
//!
//! An arm reports four facts, each for a name in a `Scope` (one interface
//! and one address family, as the OS reports them): the name was seen, its
//! record resolved, the record is gone, the name is gone. What is shown for
//! a name follows from its records:
//!
//! - The newest record decides the host and the port. A record with another
//!   host or port belongs to an older owner of the name (another host took
//!   it, and the OS did not withdraw the old record in every scope), and
//!   gives nothing.
//! - A loopback record counts only when the name has no other record.
//! - A name with no usable record (a port and an address) is not shown.
//!
//! The table never queues an event. A reader keeps what it has reported and
//! takes the difference (`next_event`), so its memory is bound by the
//! services there are, and a slow reader gets the latest state once.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::net::IpAddr;

/// The most scopes one name keeps: room for every interface of a machine
/// with virtual ones, in both families, while a faulty source cannot grow a
/// name without end.
const MAX_SCOPES: usize = 64;

/// The most names (each in one scope) that wait for room in a full table.
const MAX_WAITING: usize = 1024;

/// The most addresses kept of one record: a host has a few of each family,
/// and a peer can claim any number.
pub(crate) const MAX_ADDRESSES: usize = 16;

/// The most TXT entries kept of one received service, and the most bytes of
/// them (keys and values): what comes from a peer is bounded. The size is
/// far over the 1300 bytes RFC 6763 6.2 advises as the most.
pub(super) const MAX_TXT_ENTRIES: usize = 64;
pub(super) const MAX_TXT_BYTES: usize = 8 * 1024;

/// Where the OS saw a name: an interface's index and an address family (or
/// whatever else tells its reports of one name apart).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Scope {
  pub interface: u64,
  pub family: u8,
}

/// An address a service answers at. A link-local IPv6 address reaches its
/// host through one interface only, so it carries that one as its zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Address {
  pub ip: IpAddr,
  pub zone: Option<u32>,
}

impl Address {
  /// `ip` as seen on `interface`: the zone is kept for a link-local IPv6
  /// address. None for one with no interface known, which nothing can dial.
  pub(crate) fn seen_on(ip: IpAddr, interface: Option<u32>) -> Option<Address> {
    if !is_link_local_v6(&ip) {
      return Some(Address { ip, zone: None });
    }
    interface.map(|zone| Address { ip, zone: Some(zone) })
  }

  // The order a caller tries them in: IPv4, then routed IPv6, then
  // link-local IPv6.
  fn rank(&self) -> u8 {
    match (self.ip.is_ipv4(), self.zone.is_some()) {
      (true, _) => 0,
      (false, false) => 1,
      (false, true) => 2,
    }
  }
}

impl fmt::Display for Address {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self.zone {
      Some(zone) => write!(f, "{}%{zone}", self.ip),
      None => write!(f, "{}", self.ip),
    }
  }
}

fn is_link_local_v6(ip: &IpAddr) -> bool {
  matches!(ip, IpAddr::V6(v6) if v6.is_unicast_link_local())
}

/// What resolving a name in one scope gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Record {
  pub host: String,
  pub port: u16,
  pub addresses: Vec<Address>,
  pub txt: Vec<(String, String)>,
}

impl Record {
  fn usable(&self) -> bool {
    self.port != 0 && !self.addresses.is_empty()
  }

  /// Of the loopback interface. macOS has a link-local address on it too, so
  /// one loopback address tells.
  fn loopback(&self) -> bool {
    self.addresses.iter().any(|address| address.ip.is_loopback())
  }
}

/// A service an app can use now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
  /// The name a person reads, unique for its type on the network.
  pub name: String,
  /// The service type, as `_mygame._tcp`.
  pub service_type: String,
  /// The host's name, as `printer.local`; None where the platform does not
  /// tell it (Android before 16).
  pub host: Option<String>,
  pub port: u16,
  /// At least one, in the order to try them.
  pub addresses: Vec<Address>,
  /// The attributes, in the order received.
  pub txt: Vec<(String, String)>,
}

/// What happened to a service since a reader last looked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
  Found(Service),
  Changed(Service),
  /// The service as it was last reported.
  Lost(Service),
}

/// Every name an arm reported for one browse (see the module doc).
pub(crate) struct Table {
  service_type: String,
  max: usize,
  names: BTreeMap<String, HashMap<Scope, Option<Entry>>>,
  // Counts the records, so the newest one of a name is known.
  order: u64,
  refused: bool,
  // Seen while the table was full. Most platforms report a name once, so it
  // is kept here until there is room (`admit`).
  waiting: BTreeSet<(String, Scope)>,
}

struct Entry {
  order: u64,
  record: Record,
}

impl Table {
  /// The table of a browse for `service_type` that holds at most `max`
  /// names.
  pub fn new(service_type: String, max: usize) -> Table {
    Table { service_type, max, names: BTreeMap::new(), order: 0, refused: false, waiting: BTreeSet::new() }
  }

  /// The name was seen in `scope`. False when the table is full and the
  /// name waits: the arm does not resolve it until `admit` gives it. The
  /// first refusal is logged.
  pub fn seen(&mut self, name: &str, scope: Scope) -> bool {
    if !self.names.contains_key(name) && self.names.len() >= self.max {
      if !self.refused {
        self.refused = true;
        log::warn!("[ore] More than {} services of type {}; the rest wait", self.max, self.service_type);
      }
      if self.waiting.len() < MAX_WAITING {
        self.waiting.insert((name.to_string(), scope));
      }
      return false;
    }
    let scopes = self.names.entry(name.to_string()).or_default();
    if scopes.len() >= MAX_SCOPES && !scopes.contains_key(&scope) {
      return false;
    }
    scopes.entry(scope).or_insert(None);
    true
  }

  /// The name's record in `scope`, in place of the one before. Ignored for
  /// a name that is not (or no longer) seen there: a late answer.
  pub fn record(&mut self, name: &str, scope: Scope, mut record: Record) {
    record.addresses.truncate(MAX_ADDRESSES);
    let Some(entry) = self.names.get_mut(name).and_then(|scopes| scopes.get_mut(&scope)) else {
      return;
    };
    // The same record again is not newer: a periodic repeat of an old
    // owner's record must not take the name back.
    if entry.as_ref().is_some_and(|entry| entry.record == record) {
      return;
    }
    self.order += 1;
    *entry = Some(Entry { order: self.order, record });
  }

  /// The name no longer resolves in `scope`; it is still seen there.
  pub fn record_gone(&mut self, name: &str, scope: Scope) {
    if let Some(entry) = self.names.get_mut(name).and_then(|scopes| scopes.get_mut(&scope)) {
      *entry = None;
    }
  }

  /// The name is gone from `scope`. It can make room: ask `admit` after it.
  pub fn gone(&mut self, name: &str, scope: Scope) {
    self.waiting.remove(&(name.to_string(), scope));
    let Some(scopes) = self.names.get_mut(name) else {
      return;
    };
    scopes.remove(&scope);
    if scopes.is_empty() {
      self.names.remove(name);
    }
  }

  /// Take in waiting names for as long as there is room, and give them: each
  /// is seen now, and the arm resolves it.
  pub fn admit(&mut self) -> Vec<(String, Scope)> {
    let mut admitted = Vec::new();
    while let Some((name, scope)) = self.waiting.first().cloned() {
      if self.names.len() >= self.max && !self.names.contains_key(&name) {
        break;
      }
      self.waiting.pop_first();
      if self.seen(&name, scope) {
        admitted.push((name, scope));
      }
    }
    admitted
  }

  /// Forget every name (the service of the OS went away).
  pub fn clear(&mut self) {
    self.names.clear();
    self.waiting.clear();
  }

  /// The services that can be used now, by name.
  pub fn services(&self) -> Vec<Service> {
    self.names.iter().filter_map(|(name, scopes)| self.shown(name, scopes)).collect()
  }

  fn shown(&self, name: &str, scopes: &HashMap<Scope, Option<Entry>>) -> Option<Service> {
    let mut entries: Vec<&Entry> = scopes.values().flatten().filter(|entry| entry.record.usable()).collect();
    if entries.iter().any(|entry| !entry.record.loopback()) {
      entries.retain(|entry| !entry.record.loopback());
    }
    let newest = &entries.iter().max_by_key(|entry| entry.order)?.record;
    entries.retain(|entry| entry.record.host == newest.host && entry.record.port == newest.port);
    entries.sort_by_key(|entry| entry.order);
    let mut addresses: Vec<Address> = Vec::new();
    for address in entries.iter().flat_map(|entry| &entry.record.addresses) {
      if !addresses.contains(address) {
        addresses.push(*address);
      }
    }
    // By value inside a rank, so the order the scopes answered in is no
    // change of the service.
    addresses.sort_by_key(|address| (address.rank(), address.ip, address.zone));
    Some(Service {
      name: name.to_string(),
      service_type: self.service_type.clone(),
      host: Some(newest.host.clone()).filter(|host| !host.is_empty()),
      port: newest.port,
      addresses,
      txt: newest.txt.clone(),
    })
  }
}

/// The next difference between what a reader has `reported` and the
/// services there are `now`, which it then counts as reported; None when
/// there is none. The lost ones come first, so a reader that keeps a list
/// never holds more than there are.
pub(crate) fn next_event(reported: &mut BTreeMap<String, Service>, now: &[Service]) -> Option<Event> {
  let lost = reported.keys().find(|name| !now.iter().any(|service| service.name == **name)).cloned();
  if let Some(service) = lost.and_then(|name| reported.remove(&name)) {
    return Some(Event::Lost(service));
  }
  for service in now {
    match reported.get(&service.name) {
      Some(before) if before == service => continue,
      before => {
        let event = if before.is_some() { Event::Changed(service.clone()) } else { Event::Found(service.clone()) };
        reported.insert(service.name.clone(), service.clone());
        return Some(event);
      }
    }
  }
  None
}

/// The strings of a TXT record as on the wire, each after a byte with its
/// length; what does not fit is left out.
#[cfg_attr(not(any(target_os = "android", target_os = "macos", target_os = "ios")), allow(dead_code))]
pub(crate) fn txt_strings(mut record: &[u8]) -> Vec<&[u8]> {
  let mut strings = Vec::new();
  while let Some((length, rest)) = record.split_first() {
    let Some((string, rest)) = rest.split_at_checked(usize::from(*length)) else {
      break;
    };
    strings.push(string);
    record = rest;
  }
  strings
}

/// The attributes in the TXT strings of a received service: a key without
/// a value reads as "", a string without a key is ignored, of two equal
/// keys (whatever their case) the first wins (RFC 6763, 6.4), and bytes
/// that are no UTF-8 are replaced.
pub(crate) fn txt_entries<'a>(strings: impl IntoIterator<Item = &'a [u8]>) -> Vec<(String, String)> {
  let mut entries: Vec<(String, String)> = Vec::new();
  let mut bytes = 0;
  for string in strings {
    bytes += string.len();
    if entries.len() == MAX_TXT_ENTRIES || bytes > MAX_TXT_BYTES {
      break;
    }
    let split = string.iter().position(|byte| *byte == b'=');
    let (key, value) = split.map_or((string, &[][..]), |at| (&string[..at], &string[at + 1..]));
    let key = String::from_utf8_lossy(key);
    if key.is_empty() || entries.iter().any(|(before, _)| before.eq_ignore_ascii_case(&key)) {
      continue;
    }
    entries.push((key.into_owned(), String::from_utf8_lossy(value).into_owned()));
  }
  entries
}
