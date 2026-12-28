//! The Android arm: `NsdManager` (`SolidRTDiscovery.java`), with the
//! application context, so a windowless process has it too.
//!
//! The answers come on a thread of `NsdManager`. The native methods below
//! post them to the thread of this arm (`worker`); each carries the id of
//! its request, and one whose request is over finds nothing.
//!
//! A name's record comes in one of two ways:
//! - From Android 14 `registerServiceInfoCallback` reports it, and each
//!   change of it, for as long as the name is there.
//! - Before, `resolveService` gives it once, and nothing tells of a change:
//!   `names::Names` says when to ask again. It takes one resolve at a time,
//!   and a resolve of a service that does not answer never ends and holds
//!   up the next. So a resolve has a time limit (`RESOLVE_LIMIT`), after
//!   which the next ones go through a new connection to the system.
//!
//! A name that is taken by a service of this device is not always changed at
//! the registration: Android 12 gives the older one another name some seconds
//! later, and tells that with the same callback as the first name.

use std::collections::{BTreeMap, HashMap};
use std::ffi::c_void;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use jni::objects::{JByteArray, JObjectArray, JString, JValue};

use super::names::{Names, Resolved};
use super::table::{txt_entries, Address, Record, Scope};
use super::worker::{next_id, Mailbox, Request, Worker};
use super::{AdvertisementFacts, BrowserFacts, DiscoveryError, Offer, Running};
use crate::availability::Availability;

/// How long a resolve may take before the next one gets its turn: past the
/// retries of a query on a busy Wi-Fi network.
const RESOLVE_LIMIT: Duration = Duration::from_secs(5);

/// How long the system may take over a withdrawal before the owner is told
/// it is done.
const WITHDRAW_LIMIT: Duration = Duration::from_secs(5);

/// How long to wait before a browse the system ended, or a watch it did not
/// take, starts again.
const RETRY: Duration = Duration::from_secs(10);

// What SolidRTDiscovery's calls answer (STARTED, NOT_ALLOWED there; any
// other is a failure, which it has logged).
const STARTED: i32 = 0;
const NOT_ALLOWED: i32 = 1;

// The events of SolidRTDiscovery (the constants of the same names there).
const REGISTERED: i32 = 0;
const REGISTER_FAILED: i32 = 1;
const UNREGISTERED: i32 = 2;
const BROWSING: i32 = 3;
const BROWSE_ENDED: i32 = 4;
const FOUND: i32 = 5;
const LOST: i32 = 6;
const NO_RECORD: i32 = 7;
const NOT_WATCHED: i32 = 8;

/// `code` of an event that is no failure.
const NO_ERROR: i32 = 0;

/// What the thread is told, by a call of the app or a callback.
enum Message {
  Advertise(usize, Offer, Arc<AdvertisementFacts>),
  Browse(usize, String, Arc<BrowserFacts>),
  Stop(usize),
  /// Event, error code, name, network.
  Event(usize, i32, i32, String, u64),
  Record(usize, Resolved),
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

// ---- the thread --------------------------------------------------------------

struct Browse {
  facts: Arc<BrowserFacts>,
  service_type: String,
  names: Names,
  /// The watch of each name on each network, from Android 14.
  watches: BTreeMap<(String, u64), usize>,
  // The names whose watch the system did not take, and when to ask again.
  unwatched: BTreeMap<(String, u64), Instant>,
  // Whether it ever ran: only then an end is not a failure to start.
  live: bool,
  // When to start it again after the system ended it.
  restart: Option<Instant>,
}

/// Where a registration is.
enum Step {
  /// Asked for, or on the network.
  Running,
  /// Withdrawn, not answered; given up at the time.
  Withdrawing(Instant),
}

struct Registration {
  facts: Arc<AdvertisementFacts>,
  step: Step,
}

/// The one resolve that runs, before Android 14.
struct Resolving {
  id: usize,
  browse: usize,
  name: String,
  limit: Instant,
}

/// The record of one name on one network, from Android 14.
struct Watch {
  browse: usize,
  name: String,
  network: u64,
}

struct Discovery {
  /// Whether the system reports the changes of a record (Android 14).
  watches_records: bool,
  browses: HashMap<usize, Browse>,
  watches: HashMap<usize, Watch>,
  registrations: HashMap<usize, Registration>,
  resolving: Option<Resolving>,
}

impl Default for Discovery {
  fn default() -> Self {
    let watches_records = crate::android::with_context("discovery version", |env, _, helpers| {
      env.call_static_method(helpers, jni::jni_str!("discoveryWatches"), jni::jni_sig!("()Z"), &[])?.z()
    });
    Discovery {
      watches_records: watches_records.unwrap_or(false),
      browses: HashMap::new(),
      watches: HashMap::new(),
      registrations: HashMap::new(),
      resolving: None,
    }
  }
}

impl Worker for Discovery {
  type Message = Message;

  fn take(&mut self, message: Message) {
    match message {
      Message::Advertise(id, offer, facts) => self.register(id, &offer, facts),
      Message::Browse(id, service_type, facts) => {
        let browse = Browse {
          facts,
          service_type,
          names: Names::default(),
          watches: BTreeMap::new(),
          unwatched: BTreeMap::new(),
          live: false,
          restart: None,
        };
        self.browses.insert(id, browse);
        self.start_browse(id);
      }
      Message::Stop(id) => self.stop(id),
      Message::Event(id, event, code, name, network) => match event {
        REGISTERED | REGISTER_FAILED | UNREGISTERED => self.registered(id, event, code, &name),
        NO_RECORD => self.no_record(id),
        NOT_WATCHED => self.not_watched(id),
        _ => self.browsed(id, event, code, &name, network),
      },
      Message::Record(id, record) => self.record(id, record),
    }
  }

  fn next_time(&self) -> Option<Instant> {
    let restarts =
      self.browses.values().flat_map(|browse| browse.restart.into_iter().chain(browse.unwatched.values().copied()));
    let resolves = match &self.resolving {
      Some(resolving) => Some(resolving.limit),
      None => self.browses.values().filter_map(|browse| browse.names.next_due()).min(),
    };
    let withdrawals = self.registrations.values().filter_map(|registration| match registration.step {
      Step::Withdrawing(limit) => Some(limit),
      _ => None,
    });
    restarts.chain(resolves).chain(withdrawals).min()
  }

  fn tick(&mut self) {
    let now = Instant::now();
    self.registrations.retain(|_, registration| {
      let over = matches!(registration.step, Step::Withdrawing(limit) if limit <= now);
      if over {
        log::warn!("[ore] Android did not confirm the withdrawal of a service");
      }
      !over
    });
    let restart: Vec<usize> =
      self.browses.iter().filter(|(_, b)| b.restart.is_some_and(|time| time <= now)).map(|(id, _)| *id).collect();
    for id in restart {
      self.start_browse(id);
    }
    let mut watch = Vec::new();
    for (id, browse) in &mut self.browses {
      let due: Vec<(String, u64)> =
        browse.unwatched.iter().filter(|(_, time)| **time <= now).map(|(key, _)| key.clone()).collect();
      for key in due {
        browse.unwatched.remove(&key);
        watch.push((*id, key));
      }
    }
    for (id, key) in watch {
      self.watch(id, key);
    }
    if self.resolving.as_ref().is_some_and(|resolving| resolving.limit <= now) {
      self.resolved(None);
      let _ = call("discoveryResetResolver", "resolver", |env, _, helpers| {
        env.call_static_method(helpers, jni::jni_str!("discoveryResetResolver"), jni::jni_sig!("()V"), &[])?;
        Ok(STARTED)
      });
    }
    while self.resolving.is_none() && self.start_resolve(now) {}
  }
}

impl Discovery {
  fn stop(&mut self, id: usize) {
    if let Some(browse) = self.browses.remove(&id) {
      for watch in browse.watches.into_values() {
        self.watches.remove(&watch);
        stop_request(watch);
      }
      stop_request(id);
    }
    if let Some(registration) = self.registrations.get_mut(&id) {
      registration.step = Step::Withdrawing(Instant::now() + WITHDRAW_LIMIT);
      stop_request(id);
    }
  }

  // ---- browse ------------------------------------------------------------------

  fn start_browse(&mut self, id: usize) {
    let Some(browse) = self.browses.get_mut(&id) else {
      return;
    };
    browse.restart = None;
    let service_type = &browse.service_type;
    let answer = call("discoveryBrowse", "browse", |env, context, helpers| {
      let service_type = env.new_string(service_type)?;
      env
        .call_static_method(
          helpers,
          jni::jni_str!("discoveryBrowse"),
          jni::jni_sig!("(Landroid/content/Context;JLjava/lang/String;)I"),
          &[JValue::Object(context), JValue::Long(id as i64), JValue::Object(&service_type)],
        )?
        .i()
    });
    if let Err(error) = answer_of("browse", answer) {
      browse.facts.failed(error);
      self.browses.remove(&id);
    }
  }

  fn browsed(&mut self, id: usize, event: i32, code: i32, name: &str, network: u64) {
    let Some(browse) = self.browses.get_mut(&id) else {
      return;
    };
    let scope = Scope { interface: network, family: 0 };
    match event {
      BROWSING => {
        browse.live = true;
        browse.facts.listening();
      }
      BROWSE_ENDED if browse.live => {
        log::warn!("[ore] Android ended the browse for {} (error {code}); trying again", browse.service_type);
        browse.names = Names::default();
        browse.facts.report(|table| table.clear());
        browse.unwatched.clear();
        browse.restart = Some(Instant::now() + RETRY);
        for watch in std::mem::take(&mut browse.watches).into_values() {
          self.watches.remove(&watch);
          stop_request(watch);
        }
      }
      BROWSE_ENDED => {
        browse.facts.failed(failure("browse", code));
        self.browses.remove(&id);
      }
      FOUND if self.watches_records => {
        if browse.facts.report(|table| table.seen(name, scope)) {
          self.watch(id, (name.to_string(), network));
        }
      }
      FOUND => {
        let names = &mut browse.names;
        browse.facts.report(|table| names.seen(name, Instant::now(), table));
      }
      LOST if self.watches_records => {
        let admitted = browse.facts.report(|table| {
          table.gone(name, scope);
          table.admit()
        });
        let key = (name.to_string(), network);
        browse.unwatched.remove(&key);
        if let Some(watch) = browse.watches.remove(&key) {
          self.watches.remove(&watch);
          stop_request(watch);
        }
        for (name, scope) in admitted {
          self.watch(id, (name, scope.interface));
        }
      }
      LOST => {
        let names = &mut browse.names;
        browse.facts.report(|table| names.gone(name, Instant::now(), table));
      }
      _ => log::warn!("[ore] Unknown discovery event {event}"),
    }
  }

  /// Have the record of a name on a network reported, unless it is.
  fn watch(&mut self, id: usize, key: (String, u64)) {
    let Some(browse) = self.browses.get_mut(&id).filter(|browse| !browse.watches.contains_key(&key)) else {
      return;
    };
    let watch = next_id();
    let answer = ask("discoveryWatch", watch, &key.0, &browse.service_type, key.1);
    match answer_of("watch", answer) {
      Ok(()) => {
        self.watches.insert(watch, Watch { browse: id, name: key.0.clone(), network: key.1 });
        browse.watches.insert(key, watch);
      }
      // No name will be readable: what the browse is for.
      Err(DiscoveryError::NotAllowed) => {
        browse.facts.failed(DiscoveryError::NotAllowed);
        self.stop(id);
      }
      Err(_) => {
        browse.unwatched.insert(key, Instant::now() + RETRY);
      }
    }
  }

  /// The record of a watched name, or the answer of the resolve.
  fn record(&mut self, id: usize, resolved: Resolved) {
    if self.resolving.as_ref().is_some_and(|resolving| resolving.id == id) {
      return self.resolved(Some(resolved));
    }
    let Some(watch) = self.watches.get(&id) else {
      return;
    };
    let Some(browse) = self.browses.get(&watch.browse) else {
      return;
    };
    let record = Record {
      host: resolved.host,
      port: resolved.port,
      addresses: resolved.addresses.iter().filter_map(|ip| Address::seen_on(*ip, resolved.interface)).collect(),
      txt: resolved.txt.unwrap_or_default(),
    };
    let scope = Scope { interface: watch.network, family: 0 };
    browse.facts.report(|table| table.record(&watch.name, scope, record));
  }

  /// The resolve failed, or the record of a watched name is gone.
  fn no_record(&mut self, id: usize) {
    if self.resolving.as_ref().is_some_and(|resolving| resolving.id == id) {
      return self.resolved(None);
    }
    let Some(watch) = self.watches.get(&id) else {
      return;
    };
    if let Some(browse) = self.browses.get(&watch.browse) {
      let scope = Scope { interface: watch.network, family: 0 };
      browse.facts.report(|table| table.record_gone(&watch.name, scope));
    }
  }

  /// The watch did not start: there is no record yet, and it is tried again.
  fn not_watched(&mut self, id: usize) {
    let Some(Watch { browse, name, network }) = self.watches.remove(&id) else {
      return;
    };
    if let Some(browse) = self.browses.get_mut(&browse) {
      let key = (name, network);
      browse.watches.remove(&key);
      browse.unwatched.insert(key, Instant::now() + RETRY);
    }
  }

  /// Start the resolve that is due longest; false when none is.
  fn start_resolve(&mut self, now: Instant) -> bool {
    let first = self.browses.iter_mut().filter(|(_, browse)| browse.names.next_due().is_some_and(|due| due <= now));
    let Some((id, browse)) = first.min_by_key(|(_, browse)| browse.names.next_due()) else {
      return false;
    };
    let Some(name) = browse.names.due(now) else {
      return false;
    };
    let resolve = next_id();
    let answer = ask("discoveryResolve", resolve, &name, &browse.service_type, 0);
    self.resolving = Some(Resolving { id: resolve, browse: *id, name, limit: now + RESOLVE_LIMIT });
    if answer_of("resolve", answer).is_err() {
      self.resolved(None);
    }
    true
  }

  fn resolved(&mut self, answer: Option<Resolved>) {
    let Some(Resolving { browse, name, .. }) = self.resolving.take() else {
      return;
    };
    if let Some(browse) = self.browses.get_mut(&browse) {
      let names = &mut browse.names;
      browse.facts.report(|table| names.resolved(&name, answer, Instant::now(), table));
    }
  }

  // ---- advertise -----------------------------------------------------------------

  fn register(&mut self, id: usize, offer: &Offer, facts: Arc<AdvertisementFacts>) {
    let answer = call("discoveryAdvertise", "registration", |env, context, helpers| {
      let service_type = env.new_string(&offer.service_type)?;
      // "": the name of the device.
      let name = env.new_string(offer.name.as_deref().unwrap_or_default())?;
      let keys = crate::android::java_string_array(env, offer.txt.iter().map(|(key, _)| key.as_str()))?;
      let values = crate::android::java_string_array(env, offer.txt.iter().map(|(_, value)| value.as_str()))?;
      env
        .call_static_method(
          helpers,
          jni::jni_str!("discoveryAdvertise"),
          jni::jni_sig!(
            "(Landroid/content/Context;JLjava/lang/String;Ljava/lang/String;I[Ljava/lang/String;[Ljava/lang/String;)I"
          ),
          &[
            JValue::Object(context),
            JValue::Long(id as i64),
            JValue::Object(&service_type),
            JValue::Object(&name),
            JValue::Int(i32::from(offer.port)),
            JValue::Object(&keys),
            JValue::Object(&values),
          ],
        )?
        .i()
    });
    match answer_of("registration", answer) {
      Ok(()) => {
        self.registrations.insert(id, Registration { facts, step: Step::Running });
      }
      Err(error) => facts.failed(error),
    }
  }

  fn registered(&mut self, id: usize, event: i32, code: i32, name: &str) {
    let Some(registration) = self.registrations.get_mut(&id) else {
      return;
    };
    match (event, &registration.step) {
      (REGISTERED, Step::Running) => registration.facts.registered(name),
      // Its answer crossed the withdrawal, which is asked for again.
      (REGISTERED, Step::Withdrawing(_)) => stop_request(id),
      (REGISTER_FAILED, _) => {
        registration.facts.failed(failure("registration", code));
        self.registrations.remove(&id);
      }
      _ => {
        if code != NO_ERROR {
          log::warn!("[ore] Android did not withdraw a service (error {code})");
        }
        // Drops the facts, which tells the owner.
        self.registrations.remove(&id);
      }
    }
  }
}

// ---- the calls -------------------------------------------------------------------

fn failure(what: &str, code: i32) -> DiscoveryError {
  DiscoveryError::Failed(format!("the {what} failed: NsdManager error {code}"))
}

fn answer_of(what: &str, answer: Result<i32, String>) -> Result<(), DiscoveryError> {
  match answer {
    Ok(STARTED) => Ok(()),
    Ok(NOT_ALLOWED) => Err(DiscoveryError::NotAllowed),
    Ok(_) => Err(DiscoveryError::Failed(format!("Android refused the {what}"))),
    Err(e) => Err(DiscoveryError::Failed(e)),
  }
}

fn call(
  method: &str,
  what: &str,
  f: impl FnOnce(
    &mut jni::Env<'_>,
    &jni::objects::JObject<'_>,
    &jni::objects::JClass<'_>,
  ) -> Result<i32, jni::errors::Error>,
) -> Result<i32, String> {
  let answer = crate::android::with_context(&format!("discovery {what}"), f);
  if let Err(e) = &answer {
    log::warn!("[ore] {method}: {e}");
  }
  answer
}

/// Ask for the record of `name`, once or for good.
fn ask(method: &'static str, id: usize, name: &str, service_type: &str, network: u64) -> Result<i32, String> {
  call(method, "record", |env, context, helpers| {
    let name = env.new_string(name)?;
    let service_type = env.new_string(service_type)?;
    env
      .call_static_method(
        helpers,
        jni::strings::JNIString::from(method),
        jni::jni_sig!("(Landroid/content/Context;JLjava/lang/String;Ljava/lang/String;J)I"),
        &[
          JValue::Object(context),
          JValue::Long(id as i64),
          JValue::Object(&service_type),
          JValue::Object(&name),
          JValue::Long(network as i64),
        ],
      )?
      .i()
  })
}

/// End a browse, a watch or a registration.
fn stop_request(id: usize) {
  let _ = call("discoveryStop", "stop", |env, _, helpers| {
    env.call_static_method(
      helpers,
      jni::jni_str!("discoveryStop"),
      jni::jni_sig!("(J)V"),
      &[JValue::Long(id as i64)],
    )?;
    Ok(STARTED)
  });
}

// ---- the callbacks ---------------------------------------------------------------

// An event of SolidRTDiscovery, on a thread of NsdManager.
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTDiscovery_nativeEvent(
  env: *mut c_void,
  _class: *mut c_void,
  id: i64,
  event: i32,
  code: i32,
  name: *mut c_void,
  network: i64,
) {
  let name = crate::android::java_string_raw(env, name);
  let _ = post(Message::Event(id as usize, event, code, name, network as u64));
}

// A service's record: its host ("" when Android does not tell), its port,
// its TXT record as on the wire (each string after a byte with its length),
// its addresses and the interface of the link-local ones (0: not told).
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTDiscovery_nativeRecord(
  env: *mut c_void,
  _class: *mut c_void,
  id: i64,
  host: *mut c_void,
  port: i32,
  txt: *mut c_void,
  addresses: *mut c_void,
  interface: i32,
) {
  if env.is_null() || txt.is_null() || addresses.is_null() {
    return;
  }
  let host = crate::android::java_string_raw(env, host);
  let read = crate::android::with_raw_env(env.cast(), |env| {
    // SAFETY: the non-null local references the native method received,
    // valid for that call on this env.
    let (txt, addresses) = unsafe {
      let addresses = JObjectArray::<JString>::from_raw(env, addresses as jni::sys::jobjectArray);
      (JByteArray::from_raw(env, txt as jni::sys::jbyteArray), addresses)
    };
    Ok((env.convert_byte_array(txt)?, crate::android::java_strings(env, &addresses)?))
  });
  let (txt, addresses) = match read {
    Ok(read) => read,
    Err(e) => return log::warn!("[ore] A service's record could not be read: {e}"),
  };
  let record = Resolved {
    host,
    port: u16::try_from(port).unwrap_or(0),
    txt: Some(txt_entries(super::table::txt_strings(&txt))),
    addresses: addresses.iter().filter_map(|ip| ip.parse::<IpAddr>().ok()).collect(),
    interface: u32::try_from(interface).ok().filter(|index| *index != 0),
  };
  let _ = post(Message::Record(id as usize, record));
}
