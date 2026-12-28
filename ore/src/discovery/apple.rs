//! The Apple arm (macOS and iOS): the `dns_sd` calls of the system library,
//! which ask mDNSResponder.
//!
//! Every request shares one connection to it (each would take a socket of
//! its own else, and a browse with many services has two requests for each).
//! The library wants the use of a connection in one place at a time, and its
//! end on the queue its answers come on. So every call runs on that serial
//! queue (`Daemon::on_queue`), and a callback on it only posts what it got to
//! the thread of this arm (`worker`), with the id of its request: one whose
//! request is over finds nothing.
//!
//! What stays open for a name, on each interface it is seen on:
//! `DNSServiceResolve` for the host, the port and the attributes, and
//! `DNSServiceGetAddrInfo` for the addresses. Both report each change.
//!
//! When mDNSResponder ends, or iOS took the connection of an app in the
//! background, each request gets an error. Then all of them start again on a
//! new connection.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};

use super::table::{txt_entries, txt_strings, Address, Record, Scope, MAX_ADDRESSES};
use super::worker::{next_id, Mailbox, Request, Worker};
use super::{AdvertisementFacts, BrowserFacts, DiscoveryError, Offer, Running};
use crate::availability::Availability;

/// How long to wait before the requests start again after the connection
/// went: the system starts mDNSResponder again by itself.
const RETRY: Duration = Duration::from_secs(1);

// dns_sd.h.
type Flags = u32;
type Status = i32;
const ADD: Flags = 0x2;
const SHARE_CONNECTION: Flags = 0x4000;
const NO_ERROR: Status = 0;
const NO_AUTH: Status = -65555;
const SERVICE_NOT_RUNNING: Status = -65563;
const DEFUNCT_CONNECTION: Status = -65569;
const POLICY_DENIED: Status = -65570;
const EVERY_INTERFACE: u32 = 0;
const EVERY_PROTOCOL: u32 = 0;

/// A `DNSServiceRef`.
#[derive(Clone, Copy)]
#[repr(transparent)]
struct RawRef(*mut c_void);

// SAFETY: used on the queue only (`Daemon::on_queue`), wherever it is held.
unsafe impl Send for RawRef {}

type BrowseReply =
  unsafe extern "C" fn(RawRef, Flags, u32, Status, *const c_char, *const c_char, *const c_char, *mut c_void);
type RegisterReply =
  unsafe extern "C" fn(RawRef, Flags, Status, *const c_char, *const c_char, *const c_char, *mut c_void);
type ResolveReply =
  unsafe extern "C" fn(RawRef, Flags, u32, Status, *const c_char, *const c_char, u16, u16, *const u8, *mut c_void);
type AddressReply =
  unsafe extern "C" fn(RawRef, Flags, u32, Status, *const c_char, *const libc::sockaddr, u32, *mut c_void);

// In libSystem, which every program links.
unsafe extern "C" {
  fn DNSServiceCreateConnection(service: *mut RawRef) -> Status;
  fn DNSServiceSetDispatchQueue(service: RawRef, queue: *const DispatchQueue) -> Status;
  fn DNSServiceRefDeallocate(service: RawRef);
  fn DNSServiceBrowse(
    service: *mut RawRef,
    flags: Flags,
    interface: u32,
    service_type: *const c_char,
    domain: *const c_char,
    reply: BrowseReply,
    context: *mut c_void,
  ) -> Status;
  fn DNSServiceRegister(
    service: *mut RawRef,
    flags: Flags,
    interface: u32,
    name: *const c_char,
    service_type: *const c_char,
    domain: *const c_char,
    host: *const c_char,
    port: u16,
    txt_length: u16,
    txt: *const c_void,
    reply: RegisterReply,
    context: *mut c_void,
  ) -> Status;
  fn DNSServiceResolve(
    service: *mut RawRef,
    flags: Flags,
    interface: u32,
    name: *const c_char,
    service_type: *const c_char,
    domain: *const c_char,
    reply: ResolveReply,
    context: *mut c_void,
  ) -> Status;
  fn DNSServiceGetAddrInfo(
    service: *mut RawRef,
    flags: Flags,
    interface: u32,
    protocol: u32,
    host: *const c_char,
    reply: AddressReply,
    context: *mut c_void,
  ) -> Status;
}

/// The domain of mDNS.
const LOCAL: &CStr = c"local.";

/// What the thread is told, by a call of the app or a callback.
enum Message {
  Advertise(usize, Offer, Arc<AdvertisementFacts>),
  Browse(usize, String, Arc<BrowserFacts>),
  Stop(usize),
  Registered(usize, Status, String),
  /// Whether it is there, its interface and its name.
  Browsed(usize, Status, bool, u32, String),
  Resolved(usize, Status, Target),
  /// Whether the host has it.
  Address(usize, Status, bool, Option<Address>),
}

static MAILBOX: Mailbox<Message> = Mailbox::new();

fn post(message: Message) -> Result<(), DiscoveryError> {
  MAILBOX.post::<Discovery>(message)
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

// ---- the connection ------------------------------------------------------------

type Queue = DispatchRetained<DispatchQueue>;

/// The connection to mDNSResponder, when there is one.
struct Daemon {
  queue: Queue,
  connection: Option<Open>,
}

/// An open request, or the connection; ended when dropped.
struct Open {
  service: RawRef,
  queue: Queue,
}

impl Drop for Open {
  fn drop(&mut self) {
    let service = self.service;
    // SAFETY: opened once and ended once, on the queue of its answers.
    self.queue.exec_sync(move || unsafe { DNSServiceRefDeallocate(service) });
  }
}

impl Daemon {
  /// Run `call` where the library allows it, and give its answer.
  fn on_queue<T: Send>(&self, call: impl FnOnce() -> T + Send) -> Option<T> {
    let mut answer = None;
    self.queue.exec_sync(|| answer = Some(call()));
    answer
  }

  /// Open a request with `call`, which gets the connection and gives the
  /// request in its place.
  fn open(&mut self, call: impl FnOnce(*mut RawRef) -> Status + Send) -> Result<Open, Status> {
    if self.connection.is_none() {
      let queue = self.queue.clone();
      let made = self.on_queue(move || {
        let mut service = RawRef(null_mut());
        // SAFETY: gives the connection in `service`, which goes on the queue
        // this runs on; one that cannot is ended, unused.
        let status = unsafe {
          match DNSServiceCreateConnection(&mut service) {
            NO_ERROR => {
              let status = DNSServiceSetDispatchQueue(service, &*queue);
              if status != NO_ERROR {
                DNSServiceRefDeallocate(service);
              }
              status
            }
            status => status,
          }
        };
        if status == NO_ERROR {
          Ok(service)
        } else {
          Err(status)
        }
      });
      let service = made.unwrap_or(Err(SERVICE_NOT_RUNNING))?;
      self.connection = Some(Open { service, queue: self.queue.clone() });
    }
    let shared = self.connection.as_ref().map(|connection| connection.service);
    let opened = self.on_queue(move || {
      let mut service = shared?;
      Some(match call(&mut service) {
        NO_ERROR => Ok(service),
        status => Err(status),
      })
    });
    let service = opened.flatten().unwrap_or(Err(SERVICE_NOT_RUNNING))?;
    Ok(Open { service, queue: self.queue.clone() })
  }
}

// ---- the thread --------------------------------------------------------------

struct Browse {
  facts: Arc<BrowserFacts>,
  service_type: CString,
  // None until it starts, and while the connection is gone.
  open: Option<Open>,
  /// By name and interface.
  names: HashMap<(String, u32), Name>,
}

/// What stays open for one name on one interface.
struct Name {
  _resolve: Option<Open>,
  target: Target,
  // The id and the request, for the host in `target`.
  addresses_from: Option<(usize, Open)>,
  addresses: Vec<Address>,
}

/// Where a service is, and its attributes.
#[derive(Default)]
struct Target {
  host: CString,
  port: u16,
  txt: Vec<(String, String)>,
}

struct Registration {
  facts: Arc<AdvertisementFacts>,
  offer: Offer,
  // None while the connection is gone.
  open: Option<Open>,
}

/// The name a resolve or an address request is for.
struct Asked {
  browse: usize,
  key: (String, u32),
}

// In the order they are dropped: the requests before their connection.
struct Discovery {
  browses: HashMap<usize, Browse>,
  registrations: HashMap<usize, Registration>,
  asked: HashMap<usize, Asked>,
  daemon: Daemon,
  // When to start all again after the connection went.
  restart: Option<Instant>,
  // Whether the loss is in the log: once, until an answer comes again.
  gone: bool,
}

impl Default for Discovery {
  fn default() -> Self {
    let queue = DispatchQueue::new("solidrt.discovery", DispatchQueueAttr::SERIAL);
    Discovery {
      browses: HashMap::new(),
      registrations: HashMap::new(),
      asked: HashMap::new(),
      daemon: Daemon { queue, connection: None },
      restart: None,
      gone: false,
    }
  }
}

impl Worker for Discovery {
  type Message = Message;

  fn take(&mut self, message: Message) {
    match message {
      Message::Advertise(id, offer, facts) => {
        self.registrations.insert(id, Registration { facts, offer, open: None });
        self.register(id);
      }
      Message::Browse(id, service_type, facts) => {
        let service_type = CString::new(service_type).unwrap_or_default();
        self.browses.insert(id, Browse { facts, service_type, open: None, names: HashMap::new() });
        self.start_browse(id);
      }
      Message::Stop(id) => {
        self.browses.remove(&id);
        self.asked.retain(|_, asked| asked.browse != id);
        // Ends the request, then drops the facts, which tells the owner.
        if let Some(registration) = self.registrations.remove(&id) {
          drop(registration.open);
        }
      }
      Message::Registered(_, status, _)
      | Message::Browsed(_, status, ..)
      | Message::Resolved(_, status, _)
      | Message::Address(_, status, ..)
        if is_gone(status) =>
      {
        self.connection_gone(status);
      }
      Message::Registered(id, status, name) => self.registered(id, status, &name),
      Message::Browsed(id, status, there, interface, name) => self.browsed(id, status, there, interface, name),
      Message::Resolved(id, status, target) => self.resolved(id, status, target),
      Message::Address(id, status, there, address) => self.address(id, status, there, address),
    }
  }

  fn next_time(&self) -> Option<Instant> {
    self.restart
  }

  fn tick(&mut self) {
    if self.restart.is_some_and(|time| time <= Instant::now()) {
      self.restart = None;
      let browses: Vec<usize> = self.browses.keys().copied().collect();
      let registrations: Vec<usize> = self.registrations.keys().copied().collect();
      browses.into_iter().for_each(|id| self.start_browse(id));
      registrations.into_iter().for_each(|id| self.register(id));
    }
  }
}

impl Discovery {
  /// End every request and the connection, and start all again in a while.
  /// Each request reports the error; the first does the work.
  fn connection_gone(&mut self, status: Status) {
    if self.restart.is_some() {
      return;
    }
    if !std::mem::replace(&mut self.gone, true) {
      log::warn!("[ore] The connection to mDNSResponder ended (error {status}); trying again");
    }
    self.asked.clear();
    for browse in self.browses.values_mut() {
      browse.names.clear();
      browse.open = None;
      browse.facts.report(|table| table.clear());
    }
    for registration in self.registrations.values_mut() {
      registration.open = None;
    }
    self.daemon.connection = None;
    self.restart = Some(Instant::now() + RETRY);
  }

  // ---- browse ------------------------------------------------------------------

  fn start_browse(&mut self, id: usize) {
    if self.restart.is_some() {
      return;
    }
    let Some(browse) = self.browses.get_mut(&id) else {
      return;
    };
    let service_type = &browse.service_type;
    // SAFETY: the strings have an end and live over the call, which copies
    // them; the context is an id.
    let opened = self.daemon.open(|service| unsafe {
      DNSServiceBrowse(
        service,
        SHARE_CONNECTION,
        EVERY_INTERFACE,
        service_type.as_ptr(),
        LOCAL.as_ptr(),
        on_browsed,
        id as *mut c_void,
      )
    });
    match opened {
      Ok(open) => {
        browse.open = Some(open);
        self.gone = false;
        // The library tells no start; a refusal comes with the first answer.
        browse.facts.listening();
      }
      Err(status) if is_gone(status) => self.connection_gone(status),
      Err(status) => {
        browse.facts.failed(error_of("browse", status));
        self.browses.remove(&id);
      }
    }
  }

  fn browsed(&mut self, id: usize, status: Status, there: bool, interface: u32, name: String) {
    let Some(browse) = self.browses.get_mut(&id) else {
      return;
    };
    if status != NO_ERROR {
      browse.facts.failed(error_of("browse", status));
      self.browses.remove(&id);
      self.asked.retain(|_, asked| asked.browse != id);
      return;
    }
    let scope = scope_of(interface);
    let key = (name, interface);
    if !there {
      let admitted = browse.facts.report(|table| {
        table.gone(&key.0, scope);
        table.admit()
      });
      browse.names.remove(&key);
      self.asked.retain(|_, asked| asked.browse != id || asked.key != key);
      for (name, scope) in admitted {
        self.browsed(id, NO_ERROR, true, scope.interface as u32, name);
      }
      return;
    }
    let mut taken = false;
    browse.facts.report(|table| taken = table.seen(&key.0, scope));
    if !taken || browse.names.contains_key(&key) {
      return;
    }
    let resolve = next_id();
    let (service_type, name) = (&browse.service_type, CString::new(key.0.as_str()).unwrap_or_default());
    // SAFETY: as in `start_browse`.
    let opened = self.daemon.open(|service| unsafe {
      DNSServiceResolve(
        service,
        SHARE_CONNECTION,
        interface,
        name.as_ptr(),
        service_type.as_ptr(),
        LOCAL.as_ptr(),
        on_resolved,
        resolve as *mut c_void,
      )
    });
    let open = match opened {
      Ok(open) => Some(open),
      Err(status) if is_gone(status) => return self.connection_gone(status),
      Err(status) => {
        log::warn!("[ore] A service cannot be resolved (error {status})");
        None
      }
    };
    self.asked.insert(resolve, Asked { browse: id, key: key.clone() });
    let name = Name { _resolve: open, target: Target::default(), addresses_from: None, addresses: Vec::new() };
    browse.names.insert(key, name);
  }

  fn resolved(&mut self, id: usize, status: Status, target: Target) {
    let Some(asked) = self.asked.get(&id) else {
      return;
    };
    let (browse_id, key) = (asked.browse, asked.key.clone());
    let Some(browse) = self.browses.get_mut(&browse_id) else {
      return;
    };
    let Some(name) = browse.names.get_mut(&key) else {
      return;
    };
    if status != NO_ERROR {
      log::warn!("[ore] A service did not resolve (error {status})");
      return;
    }
    let moved = name.target.host != target.host;
    name.target = target;
    if !moved && name.addresses_from.is_some() {
      return show(&browse.facts, &key, name);
    }
    if let Some((before, _)) = name.addresses_from.take() {
      self.asked.remove(&before);
    }
    name.addresses.clear();
    let request = next_id();
    let host = &name.target.host;
    // SAFETY: as in `start_browse`.
    let opened = self.daemon.open(|service| unsafe {
      DNSServiceGetAddrInfo(
        service,
        SHARE_CONNECTION,
        key.1,
        EVERY_PROTOCOL,
        host.as_ptr(),
        on_address,
        request as *mut c_void,
      )
    });
    match opened {
      Ok(open) => {
        name.addresses_from = Some((request, open));
        show(&browse.facts, &key, name);
        self.asked.insert(request, Asked { browse: browse_id, key });
      }
      Err(status) if is_gone(status) => self.connection_gone(status),
      Err(status) => log::warn!("[ore] The addresses of a service cannot be asked for (error {status})"),
    }
  }

  fn address(&mut self, id: usize, status: Status, there: bool, address: Option<Address>) {
    let Some(asked) = self.asked.get(&id) else {
      return;
    };
    let Some(browse) = self.browses.get_mut(&asked.browse) else {
      return;
    };
    let (Some(name), Some(address)) = (browse.names.get_mut(&asked.key), address) else {
      return;
    };
    // An error here is that the host has none of a family.
    name.addresses.retain(|before| *before != address);
    if there && status == NO_ERROR && name.addresses.len() < MAX_ADDRESSES {
      name.addresses.push(address);
    }
    show(&browse.facts, &asked.key, name);
  }

  // ---- advertise -----------------------------------------------------------------

  fn register(&mut self, id: usize) {
    if self.restart.is_some() {
      return;
    }
    let Some(registration) = self.registrations.get_mut(&id) else {
      return;
    };
    let offer = &registration.offer;
    let service_type = CString::new(offer.service_type.as_str()).unwrap_or_default();
    let name = offer.name.as_deref().map(|name| CString::new(name).unwrap_or_default());
    let txt = txt_record(&offer.txt);
    let port = offer.port.to_be();
    // SAFETY: the strings have an end and live over the call, as the record
    // of the length given, which copies them; the context is an id. Null: the
    // name of the device, and its host.
    let opened = self.daemon.open(|service| unsafe {
      DNSServiceRegister(
        service,
        SHARE_CONNECTION,
        EVERY_INTERFACE,
        name.as_ref().map_or(null(), |name| name.as_ptr()),
        service_type.as_ptr(),
        LOCAL.as_ptr(),
        null(),
        port,
        txt.len() as u16,
        txt.as_ptr().cast(),
        on_registered,
        id as *mut c_void,
      )
    });
    match opened {
      Ok(open) => {
        registration.open = Some(open);
        self.gone = false;
      }
      Err(status) if is_gone(status) => self.connection_gone(status),
      Err(status) => {
        registration.facts.failed(error_of("registration", status));
        self.registrations.remove(&id);
      }
    }
  }

  fn registered(&mut self, id: usize, status: Status, name: &str) {
    let Some(registration) = self.registrations.get(&id) else {
      return;
    };
    if status == NO_ERROR {
      registration.facts.registered(name);
    } else {
      registration.facts.failed(error_of("registration", status));
      self.registrations.remove(&id);
    }
  }
}

/// Pass on what is known of `name`; the table shows it once it has an
/// address.
fn show(facts: &BrowserFacts, key: &(String, u32), name: &Name) {
  let host = name.target.host.to_string_lossy();
  let record = Record {
    host: host.strip_suffix('.').unwrap_or(&host).to_string(),
    port: name.target.port,
    addresses: name.addresses.clone(),
    txt: name.target.txt.clone(),
  };
  facts.report(|table| table.record(&key.0, scope_of(key.1), record));
}

fn scope_of(interface: u32) -> Scope {
  Scope { interface: u64::from(interface), family: 0 }
}

/// Whether the connection is of no use after `status`.
fn is_gone(status: Status) -> bool {
  matches!(status, SERVICE_NOT_RUNNING | DEFUNCT_CONNECTION)
}

/// `NO_AUTH` is for a type that `NSBonjourServices` does not name, and
/// `POLICY_DENIED` for the person's "no" to the local network.
fn error_of(what: &str, status: Status) -> DiscoveryError {
  match status {
    NO_AUTH | POLICY_DENIED => DiscoveryError::NotAllowed,
    _ => DiscoveryError::Failed(format!("the {what} failed: dns_sd error {status}")),
  }
}

/// A TXT record as on the wire; `validate` has checked the lengths. One
/// without a string is not allowed, so nothing is one empty string.
fn txt_record(txt: &[(String, String)]) -> Vec<u8> {
  let mut record = Vec::new();
  for (key, value) in txt {
    record.push((key.len() + 1 + value.len()) as u8);
    record.extend_from_slice(key.as_bytes());
    record.push(b'=');
    record.extend_from_slice(value.as_bytes());
  }
  if record.is_empty() {
    record.push(0);
  }
  record
}

// ---- the callbacks ---------------------------------------------------------------

/// The text at `text`, "" for none.
///
/// # Safety
/// `text` is null or a string with an end.
unsafe fn text_at(text: *const c_char) -> String {
  if text.is_null() {
    return String::new();
  }
  // SAFETY: as asked of the caller.
  unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned()
}

unsafe extern "C" fn on_registered(
  _: RawRef,
  _: Flags,
  status: Status,
  name: *const c_char,
  _: *const c_char,
  _: *const c_char,
  id: *mut c_void,
) {
  // SAFETY: the library's strings, over the callback.
  let name = unsafe { text_at(name) };
  let _ = post(Message::Registered(id as usize, status, name));
}

unsafe extern "C" fn on_browsed(
  _: RawRef,
  flags: Flags,
  interface: u32,
  status: Status,
  name: *const c_char,
  _: *const c_char,
  _: *const c_char,
  id: *mut c_void,
) {
  // SAFETY: as in `on_registered`.
  let name = unsafe { text_at(name) };
  let _ = post(Message::Browsed(id as usize, status, flags & ADD != 0, interface, name));
}

unsafe extern "C" fn on_resolved(
  _: RawRef,
  _: Flags,
  _: u32,
  status: Status,
  _: *const c_char,
  host: *const c_char,
  port: u16,
  txt_length: u16,
  txt: *const u8,
  id: *mut c_void,
) {
  let mut target = Target { port: u16::from_be(port), ..Target::default() };
  // SAFETY: the library's string, and a record of the length given, over the
  // callback.
  unsafe {
    if !host.is_null() {
      target.host = CStr::from_ptr(host).to_owned();
    }
    if !txt.is_null() {
      target.txt = txt_entries(txt_strings(std::slice::from_raw_parts(txt, usize::from(txt_length))));
    }
  }
  let _ = post(Message::Resolved(id as usize, status, target));
}

unsafe extern "C" fn on_address(
  _: RawRef,
  flags: Flags,
  interface: u32,
  status: Status,
  _: *const c_char,
  address: *const libc::sockaddr,
  _: u32,
  id: *mut c_void,
) {
  // SAFETY: null or an address of the family it names.
  let ip = unsafe {
    address.as_ref().and_then(|any| match c_int::from(any.sa_family) {
      libc::AF_INET => {
        let v4 = &*address.cast::<libc::sockaddr_in>();
        Some(IpAddr::V4(Ipv4Addr::from(v4.sin_addr.s_addr.to_ne_bytes())))
      }
      libc::AF_INET6 => {
        let v6 = &*address.cast::<libc::sockaddr_in6>();
        Some(IpAddr::V6(Ipv6Addr::from(v6.sin6_addr.s6_addr)))
      }
      _ => None,
    })
  };
  let address = ip.and_then(|ip| Address::seen_on(ip, Some(interface)));
  let _ = post(Message::Address(id as usize, status, flags & ADD != 0, address));
}
