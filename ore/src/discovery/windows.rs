//! The Windows arm: the DNS-SD calls of `dnsapi` (Windows 10 and later),
//! which ask the DNS Client service, the responder of the system.
//!
//! The answers come on threads of the system. Each callback turns what it
//! gets into owned data, frees it, and posts it to the thread of this arm
//! (`worker`), which does the rest. A callback carries an id and
//! never a pointer: one that comes late, after a cancel or a stop, names a
//! request that is no longer in the thread's tables, and is dropped. What a
//! request points to is kept until its last callback.
//!
//! What was seen of these calls on Windows 11, and what follows from it:
//! - A browse reports raw records, many times over, one report often
//!   without the IPv4 addresses, and says nothing of attributes that
//!   change. `DnsServiceResolve` cuts an attribute at the second `=`. So
//!   each name has a standing query for its attributes
//!   (`DnsStartMulticastQuery`), which reports them whole and each change
//!   at once; a resolve tells the host and the interface. `names::Names`
//!   makes one state of the three.
//! - A registration is withdrawn by the name it has. After a conflict that
//!   is not the name asked for, and `DnsServiceDeRegister` with the wrong
//!   one leaves the service announced after the process has ended. So the
//!   instance for it is made anew, with the name the callback gave.
//! - A name is cut into labels at its dots, with no way to write a dot, so
//!   an advertised one has `DOT` in its place. The dotted names of other
//!   hosts are reported and resolved well. With a letter past ASCII in it a
//!   name is announced in lower case, which the callback does not tell: such
//!   a name is asked for in lower case, so the owner knows what is there.
//! - A live service keeps its name, also when another host claims it: only
//!   the start of a registration gives another.
//! - A withdrawal takes a moment, and the packets of the service come back
//!   to this computer for a moment more. A registration of the same name in
//!   that time gets another name. So it waits for both (`SETTLE`): an app
//!   that reloads keeps its name.
//! - The system withdraws what a process announced when it ends, killed or
//!   not.

use std::collections::HashMap;
use std::ffi::c_void;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::ptr::null;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows_sys::core::{PCWSTR, PWSTR};
use windows_sys::Win32::Foundation::{DNS_REQUEST_PENDING, ERROR_ACCESS_DENIED, ERROR_SUCCESS};
use windows_sys::Win32::NetworkManagement::Dns::*;
use windows_sys::Win32::System::SystemInformation::{ComputerNameDnsHostname, GetComputerNameExW};

use super::names::{DnsRecord, Names, Resolved};
use super::table::{txt_entries, MAX_TXT_ENTRIES};
use super::worker::{next_id, Mailbox, Request, Worker};
use super::{AdvertisementFacts, BrowserFacts, DiscoveryError, Offer, Running};
use crate::availability::Availability;

/// The most records read of one report: a report is what one packet held,
/// and more than this is no honest one.
const MAX_RECORDS: usize = 1024;

/// How long the system may take over a withdrawal before the owner is told
/// it is done.
const WITHDRAW_LIMIT: Duration = Duration::from_secs(5);

/// How long the name of a withdrawn service is held. Windows hears its own
/// last announcements after it has answered; a registration of the same name
/// that starts before that takes them for another host's, and gets the name
/// with a number. The time between two probes of a name.
const SETTLE: Duration = Duration::from_millis(250);

/// How long one resolve may take. The system gives up by itself, and sooner;
/// this holds where it does not.
const RESOLVE_LIMIT: Duration = Duration::from_secs(10);

/// How long to wait before a browse the system ended starts again.
const RETRY: Duration = Duration::from_secs(10);

/// The domain of every name here: that of mDNS.
const DOMAIN: &str = ".local";

/// What stands for a dot in an advertised name. Windows cuts a name into
/// labels at each dot, knows no way to write one, and then announces a
/// service no other platform reads.
const DOT: &str = "-";

/// The type of a query for attributes.
const ATTRIBUTES: u16 = DNS_TYPE_TEXT;

/// The interface index that means every interface.
const EVERY_INTERFACE: u32 = 0;

/// What the thread is told, by a call of the app or a callback.
enum Message {
  Advertise(usize, Offer, Arc<AdvertisementFacts>),
  Browse(usize, String, Arc<BrowserFacts>),
  Stop(usize),
  /// Of a browse or of a query.
  Reported(usize, u32, Vec<DnsRecord>),
  Resolved(usize, u32, Option<Resolved>),
  /// Of a registration or its withdrawal, with the instance name.
  Registered(usize, u32, Option<String>),
}

static MAILBOX: Mailbox<Message> = Mailbox::new();

fn post(message: Message) -> Result<(), DiscoveryError> {
  MAILBOX.post::<Dnsapi>(message)
}

fn request(id: usize) -> Running {
  // No thread: nothing runs.
  Box::new(Request { id, stop: |id| drop(post(Message::Stop(id))) })
}

pub(super) fn probe() -> Availability {
  Availability::Available
}

pub(super) fn advertise(offer: Offer, facts: Arc<AdvertisementFacts>) -> Result<Running, DiscoveryError> {
  let id = next_id();
  post(Message::Advertise(id, offer, facts))?;
  Ok(request(id))
}

pub(super) fn browse(service_type: &str, facts: Arc<BrowserFacts>) -> Result<Running, DiscoveryError> {
  let id = next_id();
  post(Message::Browse(id, service_type.to_string(), facts))?;
  Ok(request(id))
}

// ---- the thread --------------------------------------------------------------

struct Browse {
  // None once stopped: the entry then waits for its last callback.
  facts: Option<Arc<BrowserFacts>>,
  names: Names,
  /// The query of each name.
  queries: HashMap<String, usize>,
  /// What follows the name in an instance name, as `._mygame._tcp.local`.
  suffix: String,
  query: Vec<u16>,
  cancel: Box<DNS_SERVICE_CANCEL>,
  // When to start it again after the system ended it.
  restart: Option<Instant>,
}

impl Browse {
  fn take_resolved(&mut self, name: &str, answer: Option<Resolved>) {
    if let Some(facts) = &self.facts {
      facts.report(|table| self.names.resolved(name, answer, Instant::now(), table));
    }
  }
}

/// The standing query for the attributes of one name.
struct Query {
  browse: usize,
  // Read by the system until the last callback.
  _query: Vec<u16>,
  handle: Box<MDNS_QUERY_HANDLE>,
  stopped: bool,
}

impl Query {
  fn stop(&mut self) {
    if !std::mem::replace(&mut self.stopped, true) {
      // SAFETY: the handle of a query that runs; its last callback comes
      // before this returns, and its message removes the entry.
      unsafe { DnsStopMulticastQuery(&mut *self.handle) };
    }
  }
}

struct Resolve {
  browse: usize,
  name: String,
  // Read by the system until the callback.
  _query: Vec<u16>,
  cancel: Box<DNS_SERVICE_CANCEL>,
  // When to give up; None once given up: the entry then waits for its
  // callback, and the answer is not taken.
  limit: Option<Instant>,
}

impl Resolve {
  fn give_up(&mut self) {
    if self.limit.take().is_some() {
      // SAFETY: the handle of a resolve that runs; its callback follows.
      unsafe { DnsServiceResolveCancel(&*self.cancel) };
    }
  }
}

/// Where a registration is.
enum Step {
  /// Asked, not answered.
  Registering,
  /// Given up before its answer, with the time as in `Withdrawing`. One that
  /// is answered with a name all the same is withdrawn.
  Cancelled(Option<Instant>),
  /// On the network.
  Live,
  /// Withdrawn, not answered. At the time the owner is told it is done; the
  /// entry then waits for its callback, as one of `Resolve` does.
  Withdrawing(Option<Instant>),
  /// Withdrawn and answered: the entry holds the name until this time (see
  /// `SETTLE`). No callback comes any more.
  Left(Instant),
}

struct Registration {
  // Dropped to tell the owner that it is withdrawn.
  facts: Option<Arc<AdvertisementFacts>>,
  offer: Offer,
  /// Its whole name: the one asked for, then the one it has.
  name: String,
  step: Step,
  // Read by the system until the callback.
  _instance: Instance,
  cancel: Box<DNS_SERVICE_CANCEL>,
}

#[derive(Default)]
struct Dnsapi {
  browses: HashMap<usize, Browse>,
  queries: HashMap<usize, Query>,
  resolves: HashMap<usize, Resolve>,
  registrations: HashMap<usize, Registration>,
  /// Those that wait for a name to be free, in order.
  waiting: Vec<Waiting>,
}

/// A registration to make once no other that leaves holds its name.
struct Waiting {
  id: usize,
  name: String,
  offer: Offer,
  facts: Arc<AdvertisementFacts>,
}

impl Worker for Dnsapi {
  type Message = Message;

  fn take(&mut self, message: Message) {
    match message {
      Message::Advertise(id, offer, facts) => self.register(id, offer, facts),
      Message::Browse(id, service_type, facts) => {
        let suffix = format!(".{service_type}{DOMAIN}");
        let browse = Browse {
          facts: Some(facts),
          names: Names::default(),
          queries: HashMap::new(),
          query: wide(&suffix[1..]),
          suffix,
          cancel: Box::new(no_cancel()),
          restart: None,
        };
        self.browses.insert(id, browse);
        self.start_browse(id);
      }
      Message::Stop(id) => self.stop(id),
      Message::Reported(id, status, records) => self.reported(id, status, records),
      Message::Resolved(id, status, answer) => self.resolved(id, status, answer),
      Message::Registered(id, status, instance) => self.registered(id, status, instance),
    }
    self.register_waiting();
  }

  fn next_time(&self) -> Option<Instant> {
    let browses =
      self.browses.values().filter(|browse| browse.facts.is_some()).flat_map(|b| [b.restart, b.names.next_due()]);
    let resolves = self.resolves.values().map(|resolve| resolve.limit);
    let registrations = self.registrations.values().map(|registration| match registration.step {
      Step::Withdrawing(limit) | Step::Cancelled(limit) => limit,
      Step::Left(until) => Some(until),
      Step::Registering | Step::Live => None,
    });
    browses.chain(resolves).chain(registrations).flatten().min()
  }

  fn tick(&mut self) {
    let now = Instant::now();
    self.registrations.retain(|_, registration| !matches!(registration.step, Step::Left(until) if until <= now));
    for registration in self.registrations.values_mut() {
      if let Step::Withdrawing(limit) | Step::Cancelled(limit) = &mut registration.step {
        if limit.is_some_and(|time| time <= now) {
          log::warn!("[ore] Windows did not confirm the end of a registration");
          *limit = None;
          registration.facts = None;
        }
      }
    }
    self.register_waiting();
    for resolve in self.resolves.values_mut().filter(|resolve| resolve.limit.is_some_and(|limit| limit <= now)) {
      resolve.give_up();
      if let Some(browse) = self.browses.get_mut(&resolve.browse) {
        browse.take_resolved(&resolve.name, None);
      }
    }
    let restart: Vec<usize> =
      self.browses.iter().filter(|(_, b)| b.restart.is_some_and(|time| time <= now)).map(|(id, _)| *id).collect();
    for id in restart {
      self.start_browse(id);
    }
    let ids: Vec<usize> = self.browses.keys().copied().collect();
    for id in ids {
      while let Some(name) = self.browses.get_mut(&id).filter(|b| b.facts.is_some()).and_then(|b| b.names.due(now)) {
        self.start_resolve(id, name);
      }
    }
  }
}

impl Dnsapi {
  fn stop(&mut self, id: usize) {
    if let Some(browse) = self.browses.get_mut(&id) {
      browse.facts = None;
      browse.queries.clear();
      self.queries.values_mut().filter(|query| query.browse == id).for_each(Query::stop);
      self.resolves.values_mut().filter(|resolve| resolve.browse == id).for_each(Resolve::give_up);
      if browse.restart.is_some() {
        // Not running: no callback comes.
        self.browses.remove(&id);
      } else {
        // SAFETY: the handle of a browse that runs; its last callback
        // follows, and the entry stays until then.
        unsafe { DnsServiceBrowseCancel(&*browse.cancel) };
      }
    }
    self.waiting.retain(|waiting| waiting.id != id);
    if let Some(registration) = self.registrations.get_mut(&id) {
      match registration.step {
        Step::Registering => {
          registration.step = Step::Cancelled(Some(Instant::now() + WITHDRAW_LIMIT));
          // SAFETY: the handle of a registration that runs; its callback
          // follows, and withdraws one that was on its way all the same.
          unsafe { DnsServiceRegisterCancel(&*registration.cancel) };
        }
        Step::Live => self.withdraw(id),
        Step::Cancelled(_) | Step::Withdrawing(_) | Step::Left(_) => {}
      }
    }
  }

  // ---- browse ------------------------------------------------------------------

  fn start_browse(&mut self, id: usize) {
    let Some(browse) = self.browses.get_mut(&id) else {
      return;
    };
    let Some(facts) = &browse.facts else {
      return;
    };
    browse.restart = None;
    *browse.cancel = no_cancel();
    let request = DNS_SERVICE_BROWSE_REQUEST {
      Version: DNS_QUERY_REQUEST_VERSION1,
      InterfaceIndex: EVERY_INTERFACE,
      QueryName: browse.query.as_ptr(),
      Anonymous: DNS_SERVICE_BROWSE_REQUEST_0 { pBrowseCallback: Some(on_reported) },
      pQueryContext: id as *mut c_void,
    };
    // SAFETY: the request is well-formed; the query and the handle live in
    // the entry until the last callback.
    let status = unsafe { DnsServiceBrowse(&request, &mut *browse.cancel) };
    if status == DNS_REQUEST_PENDING {
      facts.listening();
    } else {
      facts.failed(error_of("browse", status as u32));
      self.browses.remove(&id);
    }
  }

  fn reported(&mut self, id: usize, status: u32, records: Vec<DnsRecord>) {
    let of_query = self.queries.get(&id).map(|query| query.browse);
    if status != ERROR_SUCCESS {
      match of_query {
        Some(browse) => self.query_ended(browse, id, status),
        None => self.browse_ended(id, status),
      }
      return;
    }
    let id = of_query.unwrap_or(id);
    let Some(browse) = self.browses.get_mut(&id) else {
      return;
    };
    let Some(facts) = &browse.facts else {
      return;
    };
    let records: Vec<DnsRecord> = records.into_iter().filter_map(|record| with_names(record, &browse.suffix)).collect();
    let names = &mut browse.names;
    facts.report(|table| names.report(&records, Instant::now(), table));
    self.follow_names(id);
  }

  fn browse_ended(&mut self, id: usize, status: u32) {
    let Some(browse) = self.browses.get_mut(&id) else {
      return;
    };
    let Some(facts) = &browse.facts else {
      // The last callback of one that was stopped.
      self.browses.remove(&id);
      return;
    };
    log::warn!("[ore] Windows ended the browse for {} (status {status}); trying again", &browse.suffix[1..]);
    browse.names = Names::default();
    facts.report(|table| table.clear());
    browse.restart = Some(Instant::now() + RETRY);
    self.follow_names(id);
  }

  fn query_ended(&mut self, browse: usize, id: usize, status: u32) {
    self.queries.remove(&id);
    let Some(browse) = self.browses.get_mut(&browse) else {
      return;
    };
    if browse.queries.values().any(|query| *query == id) {
      // Not stopped by us. Its attributes stand until the name is seen anew.
      log::warn!("[ore] Windows ended a query for {} (status {status})", &browse.suffix[1..]);
    }
  }

  /// Give each name of a browse its query, and stop those of names that
  /// went.
  fn follow_names(&mut self, id: usize) {
    let Some(browse) = self.browses.get_mut(&id) else {
      return;
    };
    let names = &browse.names;
    browse.queries.retain(|name, query| {
      let there = names.has(name);
      if let Some(query) = self.queries.get_mut(query).filter(|_| !there) {
        query.stop();
      }
      there
    });
    let new: Vec<String> = names.all().filter(|name| !browse.queries.contains_key(*name)).cloned().collect();
    for name in new {
      let query_id = next_id();
      let query = wide(&format!("{name}{}", browse.suffix));
      let request = MDNS_QUERY_REQUEST {
        Version: DNS_QUERY_REQUEST_VERSION1,
        Query: query.as_ptr(),
        QueryType: ATTRIBUTES,
        InterfaceIndex: EVERY_INTERFACE,
        pQueryCallback: Some(on_queried),
        pQueryContext: query_id as *mut c_void,
        ..MDNS_QUERY_REQUEST::default()
      };
      let mut handle = Box::new(MDNS_QUERY_HANDLE::default());
      // SAFETY: the request is well-formed; the query and the handle live in
      // the entry until the last callback.
      let status = unsafe { DnsStartMulticastQuery(&request, &mut *handle) };
      if status == ERROR_SUCCESS as i32 {
        self.queries.insert(query_id, Query { browse: id, _query: query, handle, stopped: false });
      } else {
        log::warn!("[ore] Windows did not start a query for {} (status {status})", &browse.suffix[1..]);
      }
      // Kept when it failed too: not asked for again with each report.
      browse.queries.insert(name, query_id);
    }
  }

  fn start_resolve(&mut self, browse: usize, name: String) {
    let Some(entry) = self.browses.get(&browse) else {
      return;
    };
    let id = next_id();
    let mut query = wide(&format!("{name}{}", entry.suffix));
    let request = DNS_SERVICE_RESOLVE_REQUEST {
      Version: DNS_QUERY_REQUEST_VERSION1,
      InterfaceIndex: EVERY_INTERFACE,
      QueryName: query.as_mut_ptr(),
      pResolveCompletionCallback: Some(on_resolved),
      pQueryContext: id as *mut c_void,
    };
    let mut cancel = Box::new(no_cancel());
    // SAFETY: the request is well-formed; the query and the handle live in
    // the entry until the callback.
    let status = unsafe { DnsServiceResolve(&request, &mut *cancel) };
    let limit = Some(Instant::now() + RESOLVE_LIMIT);
    self.resolves.insert(id, Resolve { browse, name, _query: query, cancel, limit });
    if status != DNS_REQUEST_PENDING {
      self.resolved(id, status as u32, None);
    }
  }

  fn resolved(&mut self, id: usize, status: u32, answer: Option<Resolved>) {
    let Some(resolve) = self.resolves.remove(&id).filter(|resolve| resolve.limit.is_some()) else {
      return;
    };
    if answer.is_none() {
      log::debug!("[ore] \"{}\" did not resolve (status {status})", resolve.name);
    }
    if let Some(browse) = self.browses.get_mut(&resolve.browse) {
      browse.take_resolved(&resolve.name, answer);
    }
  }

  // ---- advertise -----------------------------------------------------------------

  fn register(&mut self, id: usize, offer: Offer, facts: Arc<AdvertisementFacts>) {
    let Some(computer) = computer_name() else {
      return facts.failed(DiscoveryError::Failed("Windows gave no computer name".to_string()));
    };
    let name = announced(&offer.name.clone().unwrap_or(computer));
    let name = format!("{name}.{}{DOMAIN}", offer.service_type);
    self.waiting.push(Waiting { id, name, offer, facts });
  }

  /// Make the registrations that need not wait (any more).
  fn register_waiting(&mut self) {
    let leaving = |registration: &Registration| {
      matches!(registration.step, Step::Cancelled(Some(_)) | Step::Withdrawing(Some(_)) | Step::Left(_))
    };
    for waiting in std::mem::take(&mut self.waiting) {
      let taken = |one: &Registration| leaving(one) && one.name.eq_ignore_ascii_case(&waiting.name);
      if self.registrations.values().any(taken) {
        self.waiting.push(waiting);
      } else {
        self.start_registration(waiting);
      }
    }
  }

  fn start_registration(&mut self, waiting: Waiting) {
    let Waiting { id, name, offer, facts } = waiting;
    let Some(instance) = Instance::new(&name, &offer) else {
      return facts.failed(DiscoveryError::Failed("Windows did not take the service".to_string()));
    };
    let mut cancel = Box::new(no_cancel());
    let request = register_request(id, &instance);
    // SAFETY: the request is well-formed; the instance and the handle live
    // in the entry until the callback.
    let status = unsafe { DnsServiceRegister(&request, &mut *cancel) };
    if status != DNS_REQUEST_PENDING as u32 {
      return facts.failed(error_of("registration", status));
    }
    let step = Step::Registering;
    self.registrations.insert(id, Registration { facts: Some(facts), offer, name, step, _instance: instance, cancel });
  }

  fn registered(&mut self, id: usize, status: u32, instance: Option<String>) {
    let Some(registration) = self.registrations.get_mut(&id) else {
      return;
    };
    let stop = match registration.step {
      Step::Withdrawing(_) => {
        if status != ERROR_SUCCESS {
          log::warn!("[ore] Windows did not withdraw a service (status {status})");
        }
        // Tells the owner.
        registration.facts = None;
        registration.step = Step::Left(Instant::now() + SETTLE);
        return;
      }
      Step::Left(_) => return,
      Step::Cancelled(_) => true,
      Step::Registering | Step::Live => false,
    };
    match instance.filter(|_| status == ERROR_SUCCESS) {
      Some(instance) => {
        let suffix = format!(".{}{DOMAIN}", registration.offer.service_type);
        if let Some(facts) = &registration.facts {
          facts.registered(label(&instance, &suffix).unwrap_or(&instance));
        }
        registration.name = instance;
        registration.step = Step::Live;
        if stop {
          self.withdraw(id);
        }
      }
      None => {
        if let Some(facts) = &registration.facts {
          facts.failed(error_of("registration", status));
        }
        self.registrations.remove(&id);
      }
    }
  }

  /// Withdraw a live registration by the name it has.
  fn withdraw(&mut self, id: usize) {
    let Some(registration) = self.registrations.get_mut(&id) else {
      return;
    };
    if !matches!(registration.step, Step::Live) {
      return;
    }
    let Some(instance) = Instance::new(&registration.name, &registration.offer) else {
      log::warn!("[ore] Windows could not be told to withdraw \"{}\"", registration.name);
      self.registrations.remove(&id);
      return;
    };
    let request = register_request(id, &instance);
    *registration.cancel = no_cancel();
    // SAFETY: as in `register`.
    let status = unsafe { DnsServiceDeRegister(&request, &mut *registration.cancel) };
    registration._instance = instance;
    registration.step = Step::Withdrawing(Some(Instant::now() + WITHDRAW_LIMIT));
    if status != DNS_REQUEST_PENDING as u32 {
      self.registered(id, status, None);
    }
  }
}

/// `name` as Windows can announce it (see the module doc). One letter gives
/// one letter: a mapping to more is not made by Windows either.
fn announced(name: &str) -> String {
  let name = name.replace('.', DOT);
  if name.is_ascii() {
    return name;
  }
  let lower = |letter: char| {
    let mut lower = letter.to_lowercase();
    lower.next().filter(|_| lower.next().is_none()).unwrap_or(letter)
  };
  name.chars().map(lower).collect()
}

/// The records of a report with the names of instances in place of the
/// whole instance names; None for one of another type.
fn with_names(record: DnsRecord, suffix: &str) -> Option<DnsRecord> {
  let name = |instance: String| label(&instance, suffix).map(str::to_string);
  Some(match record {
    DnsRecord::Pointer { instance, gone } => DnsRecord::Pointer { instance: name(instance)?, gone },
    DnsRecord::Service { instance, host, port } => DnsRecord::Service { instance: name(instance)?, host, port },
    DnsRecord::Text { instance, txt } => DnsRecord::Text { instance: name(instance)?, txt },
    DnsRecord::Address { .. } => record,
  })
}

/// The name of a service in `instance`, its whole name with `suffix`.
fn label<'a>(instance: &'a str, suffix: &str) -> Option<&'a str> {
  let instance = instance.strip_suffix('.').unwrap_or(instance);
  let at = instance.len().checked_sub(suffix.len()).filter(|at| *at > 0 && instance.is_char_boundary(*at))?;
  let (name, rest) = instance.split_at(at);
  rest.eq_ignore_ascii_case(suffix).then_some(name)
}

fn error_of(what: &str, status: u32) -> DiscoveryError {
  match status {
    ERROR_ACCESS_DENIED => DiscoveryError::NotAllowed,
    _ => DiscoveryError::Failed(format!("the {what} failed: {}", std::io::Error::from_raw_os_error(status as i32))),
  }
}

// ---- the calls -------------------------------------------------------------------

fn no_cancel() -> DNS_SERVICE_CANCEL {
  DNS_SERVICE_CANCEL { reserved: std::ptr::null_mut() }
}

fn wide(text: &str) -> Vec<u16> {
  text.encode_utf16().chain([0]).collect()
}

/// The text at `text`, "" for none.
///
/// # Safety
/// `text` is null or a string with an end, of the system.
unsafe fn text_at(text: PCWSTR) -> String {
  if text.is_null() {
    return String::new();
  }
  let mut length = 0;
  // SAFETY: the string has an end.
  while unsafe { *text.add(length) } != 0 {
    length += 1;
  }
  // SAFETY: `length` units were just read.
  String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) })
}

/// The name of this computer, as other hosts see it.
fn computer_name() -> Option<String> {
  let mut length = 0;
  // SAFETY: a null buffer asks for the length, with the end.
  unsafe { GetComputerNameExW(ComputerNameDnsHostname, std::ptr::null_mut(), &mut length) };
  let mut name = vec![0; length as usize];
  // SAFETY: the buffer has `length` units.
  let done = unsafe { GetComputerNameExW(ComputerNameDnsHostname, name.as_mut_ptr(), &mut length) };
  name.truncate(length as usize);
  (done != 0 && !name.is_empty()).then(|| String::from_utf16_lossy(&name))
}

/// A service as the calls take it, freed when dropped.
struct Instance(*mut DNS_SERVICE_INSTANCE);

impl Instance {
  /// `offer` under the whole name `name`; the system fills in the
  /// addresses.
  fn new(name: &str, offer: &Offer) -> Option<Instance> {
    let host = wide(&format!("{}{DOMAIN}", computer_name()?));
    let name = wide(name);
    let texts: Vec<(Vec<u16>, Vec<u16>)> = offer.txt.iter().map(|(key, value)| (wide(key), wide(value))).collect();
    let keys: Vec<PCWSTR> = texts.iter().map(|(key, _)| key.as_ptr()).collect();
    let values: Vec<PCWSTR> = texts.iter().map(|(_, value)| value.as_ptr()).collect();
    // No priority and no weight: there is one host.
    let (priority, weight) = (0, 0);
    // SAFETY: every string has an end and lives over the call, which copies
    // them; both lists have the count given.
    let instance = unsafe {
      DnsServiceConstructInstance(
        name.as_ptr(),
        host.as_ptr(),
        null(),
        null(),
        offer.port,
        priority,
        weight,
        texts.len() as u32,
        keys.as_ptr(),
        values.as_ptr(),
      )
    };
    (!instance.is_null()).then_some(Instance(instance))
  }
}

impl Drop for Instance {
  fn drop(&mut self) {
    // SAFETY: made by the system, and freed once.
    unsafe { DnsServiceFreeInstance(self.0) };
  }
}

fn register_request(id: usize, instance: &Instance) -> DNS_SERVICE_REGISTER_REQUEST {
  DNS_SERVICE_REGISTER_REQUEST {
    Version: DNS_QUERY_REQUEST_VERSION1,
    InterfaceIndex: EVERY_INTERFACE,
    pServiceInstance: instance.0,
    pRegisterCompletionCallback: Some(on_registered),
    pQueryContext: id as *mut c_void,
    hCredentials: std::ptr::null_mut(),
    unicastEnabled: 0,
  }
}

// ---- the callbacks ---------------------------------------------------------------

unsafe extern "system" fn on_reported(status: u32, id: *const c_void, records: *const DNS_RECORDW) {
  // SAFETY: the list is the system's to give and ours to free.
  let records = unsafe { take_records(records) };
  let _ = post(Message::Reported(id as usize, status, records));
}

unsafe extern "system" fn on_queried(id: *const c_void, _: *mut MDNS_QUERY_HANDLE, result: *mut DNS_QUERY_RESULT) {
  // SAFETY: null or the system's, whole over the callback; the records in it
  // are ours to free.
  let (status, records) = match unsafe { result.as_ref() } {
    Some(result) => (result.QueryStatus as u32, unsafe { take_records(result.pQueryRecords.cast()) }),
    None => (ERROR_SUCCESS, Vec::new()),
  };
  let _ = post(Message::Reported(id as usize, status, records));
}

unsafe extern "system" fn on_resolved(status: u32, id: *const c_void, instance: *const DNS_SERVICE_INSTANCE) {
  let mut answer = None;
  if !instance.is_null() {
    // SAFETY: the instance is the system's to give and ours to free, once.
    unsafe {
      answer = (status == ERROR_SUCCESS).then(|| resolved_at(&*instance));
      DnsServiceFreeInstance(instance);
    }
  }
  let _ = post(Message::Resolved(id as usize, status, answer));
}

unsafe extern "system" fn on_registered(status: u32, id: *const c_void, instance: *const DNS_SERVICE_INSTANCE) {
  let mut name = None;
  if !instance.is_null() {
    // SAFETY: as in `on_resolved`.
    unsafe {
      name = Some(text_at((*instance).pszInstanceName));
      DnsServiceFreeInstance(instance);
    }
  }
  let _ = post(Message::Registered(id as usize, status, name));
}

/// Read the list at `records`, and free it.
///
/// # Safety
/// `records` is null or a record list of the system that nothing reads after.
unsafe fn take_records(records: *const DNS_RECORDW) -> Vec<DnsRecord> {
  // SAFETY: as asked of the caller.
  let owned = unsafe { records_at(records) };
  if !records.is_null() {
    // SAFETY: as above, once.
    unsafe { DnsFree(records.cast(), DnsFreeRecordList) };
  }
  owned
}

/// The records of the list at `record` this arm knows.
///
/// # Safety
/// `record` is null or a record list of the system.
unsafe fn records_at(mut record: *const DNS_RECORDW) -> Vec<DnsRecord> {
  let mut records = Vec::new();
  for _ in 0..MAX_RECORDS {
    // SAFETY: null or the next record of the list.
    let Some(now) = (unsafe { record.as_ref() }) else {
      break;
    };
    record = now.pNext;
    // SAFETY: the type names the member of the data that is set, and the
    // strings have an end.
    unsafe {
      let owner = || text_at(now.pName);
      match now.wType {
        DNS_TYPE_PTR => {
          records.push(DnsRecord::Pointer { instance: text_at(now.Data.PTR.pNameHost), gone: now.dwTtl == 0 });
        }
        DNS_TYPE_SRV if now.dwTtl > 0 => {
          let data = &now.Data.SRV;
          records.push(DnsRecord::Service { instance: owner(), host: text_at(data.pNameTarget), port: data.wPort });
        }
        DNS_TYPE_TEXT if now.dwTtl > 0 => {
          let data = &now.Data.TXT;
          // A list of `dwStringCount` strings, declared with one.
          let first: *const PWSTR = std::ptr::addr_of!(data.pStringArray).cast();
          let count = (data.dwStringCount as usize).min(MAX_TXT_ENTRIES);
          let strings: Vec<String> = (0..count).map(|index| text_at(*first.add(index))).collect();
          records.push(DnsRecord::Text { instance: owner(), txt: txt_entries(strings.iter().map(String::as_bytes)) });
        }
        DNS_TYPE_A if now.dwTtl > 0 => {
          let ip = IpAddr::V4(Ipv4Addr::from(now.Data.A.IpAddress.to_ne_bytes()));
          records.push(DnsRecord::Address { host: owner(), ip });
        }
        DNS_TYPE_AAAA if now.dwTtl > 0 => {
          let ip = IpAddr::V6(Ipv6Addr::from(now.Data.AAAA.Ip6Address.IP6Byte));
          records.push(DnsRecord::Address { host: owner(), ip });
        }
        _ => {}
      }
    }
  }
  records
}

/// # Safety
/// `instance` is one of the system, whole.
unsafe fn resolved_at(instance: &DNS_SERVICE_INSTANCE) -> Resolved {
  let mut addresses = Vec::new();
  // SAFETY: each pointer is null or good.
  unsafe {
    if let Some(ip) = instance.ip4Address.as_ref() {
      addresses.push(IpAddr::V4(Ipv4Addr::from(ip.to_ne_bytes())));
    }
    if let Some(ip) = instance.ip6Address.as_ref() {
      addresses.push(IpAddr::V6(Ipv6Addr::from(ip.IP6Byte)));
    }
    Resolved {
      host: text_at(instance.pszHostName),
      port: instance.wPort,
      // Those it gives are cut; that there are none is certain.
      txt: (instance.dwPropertyCount == 0).then(Vec::new),
      addresses,
      interface: (instance.dwInterfaceIndex != EVERY_INTERFACE).then_some(instance.dwInterfaceIndex),
    }
  }
}
