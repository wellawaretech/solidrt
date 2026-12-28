//! What one browse knows of its names on a platform that must be asked for
//! their records: Windows, and Android before API 34. Such a platform
//! reports that a name is there, but its record in parts, or not at all, and
//! a change of it perhaps never. So each name is resolved when it is seen,
//! while something of it is not known, and again every `RESOLVE_AGAIN`. Pure:
//! the arm carries out what `due` asks, and passes on what came back.
//!
//! Every fact ends in the table, in one scope: these platforms do not say
//! on which interface they saw a name.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use super::table::{Address, Record, Scope, Table};

/// How often a name is resolved again, to see a change the platform does
/// not report: the time a change takes to show, against a query for each
/// service at that rate.
const RESOLVE_AGAIN: Duration = Duration::from_secs(15);

/// How often the wait of a silent service doubles, from `RESOLVE_AGAIN` to
/// about an hour; then it is not asked for again until it is seen again. A
/// device that sleeps can stay listed for that long, and Android spends
/// seconds and a connection on each try.
const MAX_DOUBLINGS: u32 = 8;

/// The resolves in a row that may fail before a service is no longer shown.
/// One lost packet is common on Wi-Fi.
const MAX_SILENT: u32 = 2;

const SCOPE: Scope = Scope { interface: 0, family: 0 };

/// The answer of one resolve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Resolved {
  /// "" where the platform does not tell it.
  pub host: String,
  pub port: u16,
  /// None where the platform gives them another way (`DnsRecord::Text`).
  pub txt: Option<Vec<(String, String)>>,
  /// The addresses given, which may be one of each family of more.
  pub addresses: Vec<IpAddr>,
  /// The index of the interface it was resolved on.
  pub interface: Option<u32>,
}

/// One DNS record of a report, the host names and instance names as the
/// platform writes them.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]
pub(crate) enum DnsRecord {
  /// The instance is there, or says goodbye (a TTL of 0).
  Pointer {
    instance: String,
    gone: bool,
  },
  Service {
    instance: String,
    host: String,
    port: u16,
  },
  Text {
    instance: String,
    txt: Vec<(String, String)>,
  },
  Address {
    host: String,
    ip: IpAddr,
  },
}

impl DnsRecord {
  #[cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]
  fn is_of(&self, name: &str) -> bool {
    match self {
      DnsRecord::Pointer { instance, gone } => !gone && instance == name,
      DnsRecord::Service { instance, .. } | DnsRecord::Text { instance, .. } => instance.eq_ignore_ascii_case(name),
      DnsRecord::Address { .. } => false,
    }
  }
}

#[derive(Default)]
struct Known {
  host: String,
  port: u16,
  // None until they are known: a service is not shown without.
  txt: Option<Vec<(String, String)>>,
  v4: Vec<IpAddr>,
  v6: Vec<IpAddr>,
  interface: Option<u32>,
  // When to resolve it; None while a resolve runs.
  due: Option<Instant>,
  running: bool,
  // A report lacked something while a resolve ran: resolve once more.
  again: bool,
  silent: u32,
}

impl Known {
  fn at_host(&mut self, host: &str, port: u16) {
    // With no name to go by, the addresses of before may be another host's.
    if host.is_empty() || !self.host.eq_ignore_ascii_case(host) {
      self.v4.clear();
      self.v6.clear();
      self.interface = None;
      self.host = host.to_string();
    }
    self.port = port;
  }

  /// Take the records of `instance` out of a report.
  #[cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]
  fn take(&mut self, instance: &str, records: &[DnsRecord]) {
    for record in records {
      match record {
        DnsRecord::Service { instance: owner, host, port } if owner.eq_ignore_ascii_case(instance) => {
          self.at_host(host, *port);
        }
        DnsRecord::Text { instance: owner, txt } if owner.eq_ignore_ascii_case(instance) => {
          self.txt = Some(txt.clone());
        }
        _ => {}
      }
    }
    let of_host = |record: &DnsRecord| match record {
      DnsRecord::Address { host, ip } if host.eq_ignore_ascii_case(&self.host) => Some(*ip),
      _ => None,
    };
    let (v4, v6): (Vec<IpAddr>, Vec<IpAddr>) = records.iter().filter_map(of_host).partition(IpAddr::is_ipv4);
    for (list, given) in [(&mut self.v4, v4), (&mut self.v6, v6)] {
      if !given.is_empty() {
        *list = given;
      }
    }
  }

  /// Whether a resolve could tell something that is not known.
  #[cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]
  fn lacks(&self) -> bool {
    let zone = self.interface.is_none() && self.v6.iter().any(|ip| Address::seen_on(*ip, None).is_none());
    self.txt.is_none() || self.host.is_empty() || (self.v4.is_empty() && self.v6.is_empty()) || zone
  }

  /// Pass on what is known, once the attributes are.
  fn show(&self, name: &str, table: &mut Table) {
    if let Some(txt) = &self.txt {
      table.record(name, SCOPE, self.record(txt));
    }
  }

  fn record(&self, txt: &[(String, String)]) -> Record {
    let addresses = self.v4.iter().chain(&self.v6).filter_map(|ip| Address::seen_on(*ip, self.interface)).collect();
    Record { host: self.host.clone(), port: self.port, addresses, txt: txt.to_vec() }
  }
}

/// See the module doc.
#[derive(Default)]
pub(crate) struct Names {
  known: BTreeMap<String, Known>,
}

impl Names {
  /// The platform reported `name`: resolve it now, also when it was known.
  #[cfg_attr(target_os = "windows", allow(dead_code))]
  pub fn seen(&mut self, name: &str, now: Instant, table: &mut Table) {
    if !table.seen(name, SCOPE) {
      return;
    }
    match self.known.get_mut(name) {
      Some(known) => Self::ask(known, now),
      None => {
        self.known.insert(name.to_string(), Known { due: Some(now), ..Known::default() });
      }
    }
  }

  pub fn gone(&mut self, name: &str, now: Instant, table: &mut Table) {
    self.known.remove(name);
    table.gone(name, SCOPE);
    for (admitted, _) in table.admit() {
      self.known.insert(admitted, Known { due: Some(now), ..Known::default() });
    }
  }

  /// Take the records the platform reported together. A report can be a
  /// part of what is known: without the IPv4 addresses, or with the
  /// attributes alone when they changed.
  #[cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]
  pub fn report(&mut self, records: &[DnsRecord], now: Instant, table: &mut Table) {
    for record in records {
      match record {
        DnsRecord::Pointer { instance, gone: true } => self.gone(instance, now, table),
        DnsRecord::Pointer { instance, gone: false } if table.seen(instance, SCOPE) => {
          self.known.entry(instance.clone()).or_default();
        }
        _ => {}
      }
    }
    for (name, known) in &mut self.known {
      if !records.iter().any(|record| record.is_of(name)) {
        continue;
      }
      known.take(name, records);
      known.show(name, table);
      if known.lacks() {
        Self::ask(known, now);
      } else if !known.running {
        known.due = Some(now + RESOLVE_AGAIN);
      }
    }
  }

  /// Every name that is there, shown or not yet.
  #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
  pub fn all(&self) -> impl Iterator<Item = &String> {
    self.known.keys()
  }

  #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
  pub fn has(&self, name: &str) -> bool {
    self.known.contains_key(name)
  }

  fn ask(known: &mut Known, now: Instant) {
    if known.running {
      known.again = true;
    } else {
      known.due = Some(now);
    }
  }

  /// The next name to resolve at `now`, which then runs until `resolved`.
  pub fn due(&mut self, now: Instant) -> Option<String> {
    let (name, known) =
      self.known.iter_mut().filter(|(_, known)| known.due.is_some_and(|due| due <= now)).min_by_key(|(_, k)| k.due)?;
    known.due = None;
    known.running = true;
    Some(name.clone())
  }

  /// When `due` has a name next.
  pub fn next_due(&self) -> Option<Instant> {
    self.known.values().filter_map(|known| known.due).min()
  }

  /// What the resolve of `name` gave; None when it failed.
  pub fn resolved(&mut self, name: &str, answer: Option<Resolved>, now: Instant, table: &mut Table) {
    // The name can be gone, and even back, since the resolve started.
    let Some(known) = self.known.get_mut(name).filter(|known| known.running) else {
      return;
    };
    known.running = false;
    match answer {
      Some(answer) => {
        known.silent = 0;
        known.at_host(&answer.host, answer.port);
        known.txt = answer.txt.or(known.txt.take());
        known.interface = answer.interface;
        let (v4, v6): (Vec<IpAddr>, Vec<IpAddr>) = answer.addresses.into_iter().partition(IpAddr::is_ipv4);
        // One address of each family says nothing of the others, unless it
        // is a new one: then the host has moved on.
        for (list, given) in [(&mut known.v4, v4), (&mut known.v6, v6)] {
          if given.iter().any(|ip| !list.contains(ip)) {
            *list = given;
          }
        }
        known.show(name, table);
      }
      None => {
        known.silent += 1;
        if known.silent >= MAX_SILENT {
          table.record_gone(name, SCOPE);
        }
      }
    }
    let doublings = known.silent.saturating_sub(1);
    known.due = if std::mem::take(&mut known.again) {
      Some(now)
    } else {
      (doublings <= MAX_DOUBLINGS).then(|| now + RESOLVE_AGAIN * 2u32.pow(doublings))
    };
  }
}
