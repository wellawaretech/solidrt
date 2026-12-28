//! Service discovery (DNS-SD): announcing a service on the local network,
//! and a live view of the ones that are there, through the service the OS
//! runs for it. The runtime speaks no mDNS of its own: a second responder
//! beside the OS's shares its port badly, answers for the same host name,
//! and is not allowed on iOS (okf/done/service-discovery.md).
//!
//! The arms: Avahi over D-Bus (`linux`, Linux and the BSDs), the
//! DNS-SD calls of Windows (`windows`), `NsdManager` (`android`) and `dns_sd`
//! (`apple`, macOS and iOS).
//!
//! An arm reports facts and nothing else. For a browse it reports names and
//! records, and one table (`table`) makes the services, so found, changed
//! and lost mean the same everywhere. For an advertisement it reports the
//! name the OS gave it, again when that changes: a name is not final, the
//! OS renames a service later when another host takes the name.
//!
//! `Session` is what an embedder keeps per engine. It owns its
//! advertisements and browsers: when the engine ends (a dev reload, another
//! app in the player) they are withdrawn, so the next engine gets its name
//! back. At the exit of the process the OS withdraws them. A session set to
//! stay local reaches no network: its advertisements are seen by its own
//! browsers only (a test host's engine, a render).
//!
//! When the service of the OS restarts, the arm registers and browses
//! again; the services are lost and found again. An advertisement or a
//! browser fails for good only when the OS refuses it.

mod local;
#[cfg(any(test, target_os = "windows", target_os = "android"))]
pub(crate) mod names;
#[cfg(any(test, not(any(target_os = "windows", target_os = "macos", target_os = "android", target_os = "ios"))))]
pub(crate) mod routes;
pub(crate) mod table;
#[cfg(all(not(test), any(target_os = "windows", target_os = "android", target_os = "macos", target_os = "ios")))]
mod worker;

#[cfg(all(not(test), not(any(target_os = "windows", target_os = "macos", target_os = "android", target_os = "ios"))))]
#[path = "discovery/linux.rs"]
mod arm;
#[cfg(all(not(test), target_os = "windows"))]
#[path = "discovery/windows.rs"]
mod arm;
#[cfg(all(not(test), target_os = "android"))]
#[path = "discovery/android.rs"]
mod arm;
#[cfg(all(not(test), any(target_os = "macos", target_os = "ios")))]
#[path = "discovery/apple.rs"]
mod arm;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::watch;

use crate::availability::Availability;
use table::Table;
pub use table::{Address, Event, Service};

/// The services one browser holds when the app names no limit.
pub const DEFAULT_MAX_SERVICES: usize = 256;

/// How long the OS may take to start an advertisement or a browse when the
/// app names no time: a registration probes the network for its name for
/// under a second, and again after each conflict.
pub const DEFAULT_START_TIMEOUT: Duration = Duration::from_secs(10);

/// The most bytes of a name: one DNS label.
const MAX_NAME_BYTES: usize = 63;
/// The most characters of a type's first label after its underscore
/// (RFC 6335, 5.1).
const MAX_TYPE_NAME: usize = 15;
/// The most bytes of one TXT string, `key=value`: its length is one byte.
const MAX_TXT_STRING_BYTES: usize = 255;
/// The most bytes of all TXT strings of an advertisement, each with its
/// length byte: what fits one packet of 1500 bytes (RFC 6763, 6.2).
const MAX_TXT_RECORD_BYTES: usize = 1300;

/// Why a call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiscoveryError {
  /// No service of the OS to ask, here or now.
  Unavailable,
  /// The person or the platform denied the app the local network.
  NotAllowed,
  /// The project of the app does not name this service type
  /// (`Session::set_declared`).
  Undeclared(String),
  /// The arguments break the contract; the message says how.
  Invalid(String),
  /// The OS did not answer in the time given.
  TimedOut,
  /// The OS refused or failed; its message.
  Failed(String),
}

impl std::fmt::Display for DiscoveryError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      DiscoveryError::Unavailable => f.write_str("service discovery is not available here"),
      DiscoveryError::NotAllowed => f.write_str("the app may not use the local network"),
      DiscoveryError::TimedOut => f.write_str("the service discovery of the system did not answer in time"),
      DiscoveryError::Undeclared(service_type) => write!(f, "the project does not declare \"{service_type}\""),
      DiscoveryError::Invalid(message) | DiscoveryError::Failed(message) => f.write_str(message),
    }
  }
}

/// What an app announces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
  /// As `_mygame._tcp`.
  pub service_type: String,
  pub port: u16,
  /// The name to ask for; None takes the device's.
  pub name: Option<String>,
  pub txt: Vec<(String, String)>,
}

/// Check `offer` against the contract: `Invalid` says what is wrong.
pub fn validate(offer: &Offer) -> Result<(), DiscoveryError> {
  validate_type(&offer.service_type)?;
  let invalid = |message: String| Err(DiscoveryError::Invalid(message));
  if offer.port == 0 {
    return invalid("the port must be 1 to 65535".to_string());
  }
  if let Some(name) = &offer.name {
    if name.is_empty() || name.len() > MAX_NAME_BYTES {
      return invalid(format!("the name must be 1 to {MAX_NAME_BYTES} bytes, and \"{name}\" is {}", name.len()));
    }
    if name.chars().any(char::is_control) {
      return invalid("the name must not hold a control character".to_string());
    }
  }
  let mut bytes = 0;
  for (index, (key, value)) in offer.txt.iter().enumerate() {
    if key.is_empty() || !key.bytes().all(|byte| (b' '..=b'~').contains(&byte) && byte != b'=') {
      return invalid(format!("the txt key \"{key}\" must be printable ASCII without \"=\""));
    }
    if offer.txt[..index].iter().any(|(before, _)| before.eq_ignore_ascii_case(key)) {
      return invalid(format!("the txt key \"{key}\" is there twice (keys do not differ by case)"));
    }
    let length = key.len() + 1 + value.len();
    if length > MAX_TXT_STRING_BYTES {
      return invalid(format!("the txt entry \"{key}\" is {length} bytes, over the {MAX_TXT_STRING_BYTES} that fit"));
    }
    bytes += length + 1;
  }
  if bytes > MAX_TXT_RECORD_BYTES {
    return invalid(format!("the txt is {bytes} bytes, over the {MAX_TXT_RECORD_BYTES} that fit"));
  }
  Ok(())
}

/// Check a service type: `_name._tcp` or `_name._udp`, the name 1 to 15
/// letters, digits and single inner hyphens, with a letter (RFC 6335, 5.1).
pub fn validate_type(service_type: &str) -> Result<(), DiscoveryError> {
  let name = service_type
    .strip_suffix("._tcp")
    .or_else(|| service_type.strip_suffix("._udp"))
    .and_then(|name| name.strip_prefix('_'))
    .unwrap_or_default();
  let well_formed = !name.is_empty()
    && name.len() <= MAX_TYPE_NAME
    && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    && name.bytes().any(|byte| byte.is_ascii_alphabetic())
    && !name.starts_with('-')
    && !name.ends_with('-')
    && !name.contains("--");
  if well_formed {
    return Ok(());
  }
  Err(DiscoveryError::Invalid(format!(
    "the type \"{service_type}\" must be like \"_mygame._tcp\": 1 to {MAX_TYPE_NAME} letters, digits and hyphens, then \"._tcp\" or \"._udp\""
  )))
}

/// Where an advertisement or a browse is.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
  /// Asked of the OS, not answered yet.
  Starting,
  /// Running.
  Live,
  /// Ended by its owner.
  Closed,
  /// Ended by the OS for good.
  Failed(DiscoveryError),
}

impl Phase {
  fn ended(&self) -> bool {
    matches!(self, Phase::Closed | Phase::Failed(_))
  }
}

/// What an arm runs for one advertisement or browse: dropped, it stops, and
/// the arm withdraws what it registered.
pub(crate) type Running = Box<dyn std::any::Any + Send + Sync>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Wait until `phase` of what `receiver` holds has left `Starting`, at most
/// `timeout`.
async fn started<T>(
  receiver: &mut watch::Receiver<T>,
  phase: impl Fn(&T) -> &Phase,
  timeout: Duration,
) -> Result<(), DiscoveryError> {
  let answered = tokio::time::timeout(timeout, receiver.wait_for(|state| *phase(state) != Phase::Starting)).await;
  let state = answered
    .map_err(|_| DiscoveryError::TimedOut)?
    .map_err(|_| DiscoveryError::Failed("the service discovery of the system ended".to_string()))?;
  match phase(&state) {
    Phase::Failed(e) => Err(e.clone()),
    Phase::Closed => Err(DiscoveryError::Failed("closed before it started".to_string())),
    Phase::Starting | Phase::Live => Ok(()),
  }
}

// ---- advertise --------------------------------------------------------------

#[derive(Clone, Debug)]
struct AdvertisementState {
  phase: Phase,
  name: String,
}

/// The side of an advertisement its arm reports to. Any thread. The arm
/// drops it when the service is withdrawn, and not before: `close` waits
/// for that.
pub(crate) struct AdvertisementFacts {
  state: watch::Sender<AdvertisementState>,
}

impl AdvertisementFacts {
  /// The OS registered it as `name`: the first time, after a rename, and
  /// after the service of the OS restarted.
  pub(crate) fn registered(&self, name: &str) {
    self.state.send_if_modified(|state| {
      if state.phase.ended() || (state.phase == Phase::Live && state.name == name) {
        return false;
      }
      state.phase = Phase::Live;
      state.name = name.to_string();
      true
    });
  }

  /// The OS refused it, or ended it for good.
  pub(crate) fn failed(&self, error: DiscoveryError) {
    self.state.send_if_modified(|state| {
      let running = !state.phase.ended();
      if state.phase == Phase::Live {
        log::warn!("[ore] The service \"{}\" is no longer announced: {error}", state.name);
      }
      if running {
        state.phase = Phase::Failed(error);
      }
      running
    });
  }
}

/// A service announced by this app. It is withdrawn by `close`, or when its
/// session ends.
pub struct Advertisement {
  state: watch::Receiver<AdvertisementState>,
  // Whether `close` came while it ran: one the OS had ended stays ended by
  // the OS.
  closing: watch::Sender<bool>,
  running: Mutex<Option<Running>>,
}

impl Advertisement {
  /// The name it has now.
  pub fn name(&self) -> String {
    self.state.borrow().name.clone()
  }

  /// Whether it is over: no rename comes any more.
  pub fn ended(&self) -> bool {
    *self.closing.borrow() || self.state.borrow().phase.ended()
  }

  /// Withdraw it, answered when the OS has the withdrawal. It starts at the
  /// call; a second call waits for the same.
  pub fn close(&self) -> impl std::future::Future<Output = ()> + Send + 'static {
    if !self.state.borrow().phase.ended() {
      self.closing.send_replace(true);
    }
    let running = lock(&self.running).take();
    drop(running);
    withdrawn(self.state.clone())
  }

  /// Wait until its name is another than `known`, and give it; None once it
  /// ended. Asked with the last name each time, a caller misses no rename
  /// that lasts.
  pub fn renamed(&self, known: String) -> impl std::future::Future<Output = Option<String>> + Send + 'static {
    let (mut state, mut closing) = (self.state.clone(), self.closing.subscribe());
    async move {
      let renamed = state.wait_for(|state| state.phase.ended() || state.name != known);
      tokio::select! {
        biased;
        _ = closing.wait_for(|closing| *closing) => None,
        state = renamed => state.ok().filter(|state| !state.phase.ended()).map(|state| state.name.clone()),
      }
    }
  }

  /// Wait for its end: `Ok` after `close` (or the end of its session) and
  /// the withdrawal, an error when the OS ended it for good.
  pub fn closed(&self) -> impl std::future::Future<Output = Result<(), DiscoveryError>> + Send + 'static {
    let (mut state, mut closing) = (self.state.clone(), self.closing.subscribe());
    let withdrawn = withdrawn(self.state.clone());
    async move {
      let ended = tokio::select! {
        biased;
        _ = closing.wait_for(|closing| *closing) => None,
        state = state.wait_for(|state| state.phase.ended()) => state.ok().map(|state| state.phase.clone()),
      };
      match ended {
        Some(Phase::Failed(e)) => Err(e),
        _ => {
          withdrawn.await;
          Ok(())
        }
      }
    }
  }
}

/// Until the arm has dropped its side.
async fn withdrawn(mut state: watch::Receiver<AdvertisementState>) {
  while state.changed().await.is_ok() {}
}

// ---- browse -----------------------------------------------------------------

struct BrowserState {
  phase: Phase,
  table: Table,
}

/// The side of a browser its arm reports to. Any thread.
pub(crate) struct BrowserFacts {
  state: watch::Sender<BrowserState>,
}

impl BrowserFacts {
  /// The OS listens for the type.
  pub(crate) fn listening(&self) {
    self.state.send_if_modified(|state| {
      let starting = state.phase == Phase::Starting;
      if starting {
        state.phase = Phase::Live;
      }
      starting
    });
  }

  /// The OS refused it, or ended it for good.
  pub(crate) fn failed(&self, error: DiscoveryError) {
    self.state.send_if_modified(|state| {
      let running = !state.phase.ended();
      if running {
        state.phase = Phase::Failed(error);
        state.table.clear();
      }
      running
    });
  }

  /// Report facts to the table (see `table::Table`), several at once where
  /// the OS gives them together, so a reader sees them as one step. What
  /// comes after the end is dropped.
  pub(crate) fn report<T: Default>(&self, facts: impl FnOnce(&mut Table) -> T) -> T {
    let mut answer = T::default();
    self.state.send_if_modified(|state| {
      if state.phase.ended() {
        return false;
      }
      answer = facts(&mut state.table);
      true
    });
    answer
  }
}

/// A live view of the services of one type. It ends by `close`, or when its
/// session ends.
pub struct Browser {
  facts: Arc<BrowserFacts>,
  running: Mutex<Option<Running>>,
}

impl Browser {
  /// The services that can be used now, by name.
  pub fn services(&self) -> Vec<Service> {
    self.facts.state.borrow().table.services()
  }

  /// A reader of what changes, which starts with every service there is.
  pub fn events(&self) -> Events {
    Events { receiver: self.facts.state.subscribe(), reported: BTreeMap::new() }
  }

  fn ended(&self) -> bool {
    self.facts.state.borrow().phase.ended()
  }

  /// Stop listening: the services are forgotten and every reader ends. A
  /// second call does nothing.
  pub fn close(&self) {
    self.facts.state.send_if_modified(|state| {
      let running = !state.phase.ended();
      if running {
        state.phase = Phase::Closed;
        state.table.clear();
      }
      running
    });
    let running = lock(&self.running).take();
    drop(running);
  }
}

/// See `Browser::events`.
pub struct Events {
  receiver: watch::Receiver<BrowserState>,
  reported: BTreeMap<String, Service>,
}

impl Events {
  /// Wait for the next event: None once the browser is closed, an error
  /// when the OS ended it.
  pub async fn next(&mut self) -> Result<Option<Event>, DiscoveryError> {
    loop {
      {
        let state = self.receiver.borrow_and_update();
        match &state.phase {
          Phase::Closed => return Ok(None),
          Phase::Failed(e) => return Err(e.clone()),
          Phase::Starting | Phase::Live => {}
        }
        if let Some(event) = table::next_event(&mut self.reported, &state.table.services()) {
          return Ok(Some(event));
        }
      }
      if self.receiver.changed().await.is_err() {
        return Ok(None);
      }
    }
  }
}

// ---- session ----------------------------------------------------------------

/// The discovery session of one engine (see the module doc).
pub struct Session {
  local: AtomicBool,
  // The service types the app's project declares; None where no project
  // says, and every type is allowed.
  declared: Mutex<Option<Vec<String>>>,
  network: Arc<local::Network>,
  owned: Arc<Mutex<Owned>>,
}

/// What a session keeps running, whether or not the app still holds it: an
/// app that announces its service and drops the handle still announces it.
#[derive(Default)]
struct Owned {
  ended: bool,
  advertisements: Vec<Arc<Advertisement>>,
  browsers: Vec<Arc<Browser>>,
}

impl Owned {
  /// Take one that started; what has ended since is let go. False when the
  /// session is over.
  fn advertisement(&mut self, started: &Arc<Advertisement>) -> bool {
    self.advertisements.retain(|one| !one.ended());
    if !self.ended {
      self.advertisements.push(started.clone());
    }
    !self.ended
  }

  fn browser(&mut self, started: &Arc<Browser>) -> bool {
    self.browsers.retain(|one| !one.ended());
    if !self.ended {
      self.browsers.push(started.clone());
    }
    !self.ended
  }
}

impl Session {
  pub fn new() -> Arc<Session> {
    Arc::new(Session {
      local: AtomicBool::new(false),
      declared: Mutex::default(),
      network: Arc::default(),
      owned: Arc::default(),
    })
  }

  /// Never reach the network in this session (see the module doc).
  pub fn set_local(&self) {
    self.local.store(true, Ordering::Relaxed);
  }

  pub fn is_local(&self) -> bool {
    self.local.load(Ordering::Relaxed)
  }

  /// In a local session: another host takes the name `from`, so the service
  /// of that name gets `to`. For the tests of an embedder.
  pub fn rename_local(&self, from: &str, to: &str) {
    self.network.rename(from, to);
  }

  /// In a local session: the OS ends everything that runs, with `error`.
  /// For the tests of an embedder.
  pub fn fail_local(&self, error: DiscoveryError) {
    self.network.fail(error);
  }

  /// Allow only `types` in this session: the ones the app's project
  /// declares. A call for another answers `Undeclared` on every platform, as
  /// it would on the ones that check the declaration themselves (iOS).
  pub fn set_declared(&self, types: Vec<String>) {
    *lock(&self.declared) = Some(types);
  }

  /// What `set_declared` was told.
  pub fn declared(&self) -> Option<Vec<String>> {
    lock(&self.declared).clone()
  }

  fn check_declared(&self, service_type: &str) -> Result<(), DiscoveryError> {
    // Types are DNS labels: their case does not tell them apart.
    let declared =
      lock(&self.declared).as_ref().is_none_or(|types| types.iter().any(|one| one.eq_ignore_ascii_case(service_type)));
    if declared {
      Ok(())
    } else {
      Err(DiscoveryError::Undeclared(service_type.to_string()))
    }
  }

  /// Announce `offer`, answered once the OS has registered it, or with why
  /// not within `timeout`. The registration starts at the call, and is
  /// withdrawn when the future is dropped before its answer.
  pub fn advertise(
    &self,
    offer: Offer,
    timeout: Duration,
  ) -> impl std::future::Future<Output = Result<Arc<Advertisement>, DiscoveryError>> + Send + 'static {
    let asked = validate(&offer).and_then(|()| self.check_declared(&offer.service_type)).and_then(|()| {
      let name = offer.name.clone().unwrap_or_default();
      let (state, receiver) = watch::channel(AdvertisementState { phase: Phase::Starting, name });
      let facts = Arc::new(AdvertisementFacts { state });
      let running = if self.is_local() { self.network.advertise(offer, facts) } else { arm::advertise(offer, facts)? };
      let advertisement = Arc::new(Advertisement {
        state: receiver.clone(),
        closing: watch::Sender::new(false),
        running: Mutex::new(Some(running)),
      });
      Ok((advertisement, receiver))
    });
    let owned = self.owned.clone();
    async move {
      let (advertisement, mut receiver) = asked?;
      started(&mut receiver, |state| &state.phase, timeout).await?;
      if !lock(&owned).advertisement(&advertisement) {
        drop(advertisement.close());
      }
      Ok(advertisement)
    }
  }

  /// Listen for the services of `service_type`, at most `max_services` of
  /// them, answered once the OS listens, or with why not within `timeout`.
  pub fn browse(
    &self,
    service_type: &str,
    max_services: usize,
    timeout: Duration,
  ) -> impl std::future::Future<Output = Result<Arc<Browser>, DiscoveryError>> + Send + 'static {
    let asked = validate_type(service_type).and_then(|()| self.check_declared(service_type)).and_then(|()| {
      let table = Table::new(service_type.to_string(), max_services);
      let (state, receiver) = watch::channel(BrowserState { phase: Phase::Starting, table });
      let facts = Arc::new(BrowserFacts { state });
      let running = if self.is_local() {
        self.network.browse(service_type, facts.clone())
      } else {
        arm::browse(service_type, facts.clone())?
      };
      let browser = Arc::new(Browser { facts, running: Mutex::new(Some(running)) });
      Ok((browser, receiver))
    });
    let owned = self.owned.clone();
    async move {
      let (browser, mut receiver) = asked?;
      started(&mut receiver, |state| &state.phase, timeout).await?;
      if !lock(&owned).browser(&browser) {
        browser.close();
      }
      Ok(browser)
    }
  }

  /// Withdraw every advertisement and end every browser, for good: one that
  /// starts later ends at once. `Drop` does it too.
  pub fn close(&self) {
    let (advertisements, browsers) = {
      let mut owned = lock(&self.owned);
      owned.ended = true;
      (std::mem::take(&mut owned.advertisements), std::mem::take(&mut owned.browsers))
    };
    for advertisement in advertisements {
      drop(advertisement.close());
    }
    for browser in browsers {
      browser.close();
    }
  }
}

impl Drop for Session {
  fn drop(&mut self) {
    self.close();
  }
}

/// The first availability (`crate::availability`).
pub(crate) fn probe() -> Availability {
  arm::probe()
}

/// No arm here: each comes with its platform. The unit tests have none
/// either: a test reaches no network but a session's own.
#[cfg(test)]
mod arm {
  use std::sync::Arc;

  use super::{AdvertisementFacts, BrowserFacts, DiscoveryError, Offer, Running};
  use crate::availability::Availability;

  pub(super) fn probe() -> Availability {
    Availability::Unavailable
  }

  pub(super) fn advertise(_offer: Offer, facts: Arc<AdvertisementFacts>) -> Result<Running, DiscoveryError> {
    facts.failed(DiscoveryError::Unavailable);
    Ok(Box::new(()))
  }

  pub(super) fn browse(_service_type: &str, facts: Arc<BrowserFacts>) -> Result<Running, DiscoveryError> {
    facts.failed(DiscoveryError::Unavailable);
    Ok(Box::new(()))
  }
}
