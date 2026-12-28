//! The Linux and BSD arm: Avahi over D-Bus (`org.freedesktop.Avahi`, on the
//! system bus), from one thread of its own (`ore-discovery`) that drives a
//! zbus connection on a current-thread tokio runtime, as `crate::notify`'s
//! does. The thread starts at the first availability read or the first
//! call.
//!
//! One task watches the daemon: who owns its bus name and whether its
//! server runs. That settles `Facility::Discovery`, and follows it: a
//! daemon that stops makes the facility unavailable, one that starts makes
//! it available. Each advertisement and each browse is a task that runs
//! while the daemon does and starts again with the next one.
//!
//! An object of the daemon (a browser, a resolver, an entry group) is made
//! with `Server2`'s Prepare calls (Avahi 0.8). A browser and an entry group
//! send no signal before `Start` or `Commit`: theirs are subscribed in
//! between, so none is missed. A resolver of Avahi 0.8 does: its answer
//! follows the reply of the Prepare call when the daemon knows it already
//! (fixed in 0.9), and is not sent again. So the signals of every resolver
//! come through one subscription that is there first (`super::routes`).
//! `Object` frees it when dropped, so a task can be aborted anywhere.
//!
//! An open resolver follows a new port, new attributes and a new address of
//! the host. When the name moves to another host it reports that host with
//! the address of the old one, and stays so (seen with Avahi 0.9-rc5). So a
//! new host ends the resolver, and a new one gives the record.
//!
//! Two things zbus does not do for us:
//! - It does not check the sender of a signal matched by a well-known name,
//!   so `Signals`, and `Routes` for a resolver, compare it with the daemon's
//!   unique name.
//! - A signal queue that is full holds up the whole connection, the replies
//!   included. So no task waits for a reply while its own queue can fill:
//!   a browse resolves each name in a task of its own, and the task that
//!   sorts the resolvers' signals waits for nothing else.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, OnceLock};
use std::task::Poll;
use std::time::Duration;

use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::sync::watch;
use zbus::export::futures_core::Stream;
use zbus::message::{Body, Message, Type};
use zbus::zvariant::OwnedObjectPath;
use zbus::{Connection, MatchRule, MessageStream};

use super::routes::{Route, Routes};
use super::table::{txt_entries, Address, Record, Scope};
use super::{AdvertisementFacts, BrowserFacts, DiscoveryError, Offer, Running};
use crate::availability::{self, Availability, Facility};

/// How long the bus or the daemon may take to answer one call: room for the
/// bus to start an activatable daemon, while a wedged one holds nothing up
/// for good.
const CALL_DEADLINE: Duration = Duration::from_secs(5);

/// How long to wait before asking again for a name that did not resolve, or
/// a browse the daemon ended: a lost packet is common on Wi-Fi, and a name
/// that stays silent costs one query in this time.
const RETRY: Duration = Duration::from_secs(10);

/// The most names an advertisement tries before the daemon keeps one: every
/// conflict costs a second of probing, and a peer that answers for every
/// name would go on for ever.
const MAX_RENAMES: usize = 32;

/// The signals a browser, or all resolvers together, may have waiting: a
/// burst of the names of a large network, on every interface.
const BURST_QUEUE: usize = 1024;

const BUS_NAME: &str = "org.freedesktop.Avahi";
const SERVER_PATH: &str = "/";
const SERVER: &str = "org.freedesktop.Avahi.Server2";
const SERVICE_BROWSER: &str = "org.freedesktop.Avahi.ServiceBrowser";
const SERVICE_RESOLVER: &str = "org.freedesktop.Avahi.ServiceResolver";
const ENTRY_GROUP: &str = "org.freedesktop.Avahi.EntryGroup";
/// The error of a name another service of this machine holds.
const COLLISION_ERROR: &str = "org.freedesktop.Avahi.CollisionError";

/// AVAHI_IF_UNSPEC and AVAHI_PROTO_UNSPEC: every interface, both families.
const ANY: i32 = -1;
/// AvahiServerState. Running: the host name is settled, services can be
/// added. Registering and collision come before it: the daemon settles the
/// name, after its start or when another host has it.
const SERVER_REGISTERING: i32 = 1;
const SERVER_RUNNING: i32 = 2;
const SERVER_COLLISION: i32 = 3;
/// AvahiEntryGroupState.
const GROUP_ESTABLISHED: i32 = 2;
const GROUP_COLLISION: i32 = 3;
const GROUP_FAILURE: i32 = 4;
/// No flags.
const NO_FLAGS: u32 = 0;
/// The default domain (`local`) and the default host (this one).
const DEFAULT: &str = "";

/// What an arm runs, for the thread.
enum Command {
  Advertise(Offer, Arc<AdvertisementFacts>, tokio::sync::oneshot::Receiver<()>),
  Browse(String, Arc<BrowserFacts>, tokio::sync::oneshot::Receiver<()>),
}

/// The daemon as the watch task sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Daemon {
  /// Not asked yet, or about to serve: a call waits.
  Asking,
  /// Not there, or not able to serve.
  Down,
  /// Serving, under this unique bus name. The count tells one run of its
  /// server from the next.
  Up { owner: String, run: u64 },
}

static THREAD: OnceLock<UnboundedSender<Command>> = OnceLock::new();

/// Start the thread, once per process.
fn thread() -> &'static UnboundedSender<Command> {
  THREAD.get_or_init(|| {
    let (commands, receiver) = unbounded_channel();
    let spawned = std::thread::Builder::new().name("ore-discovery".to_string()).spawn(move || run(receiver));
    if let Err(e) = spawned {
      // The receiver went with the closure: every call answers Unavailable.
      log::info!("[ore] The discovery thread could not start: {e}");
    }
    commands
  })
}

/// Unknown until the daemon answers, which the thread started here waits
/// for.
pub(super) fn probe() -> Availability {
  if thread().is_closed() {
    Availability::Unavailable
  } else {
    Availability::Unknown
  }
}

pub(super) fn advertise(offer: Offer, facts: Arc<AdvertisementFacts>) -> Result<Running, DiscoveryError> {
  send(|stop| Command::Advertise(offer, facts, stop))
}

pub(super) fn browse(service_type: &str, facts: Arc<BrowserFacts>) -> Result<Running, DiscoveryError> {
  send(|stop| Command::Browse(service_type.to_string(), facts, stop))
}

fn send(command: impl FnOnce(tokio::sync::oneshot::Receiver<()>) -> Command) -> Result<Running, DiscoveryError> {
  // Dropped with the `Running`, which ends the task.
  let (running, stop) = tokio::sync::oneshot::channel::<()>();
  thread().send(command(stop)).map_err(|_| DiscoveryError::Unavailable)?;
  Ok(Box::new(std::sync::Mutex::new(running)))
}

/// The thread: connect, watch the daemon, serve the commands.
fn run(mut commands: UnboundedReceiver<Command>) {
  let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
    Ok(runtime) => runtime,
    Err(e) => return refuse(commands, &e.to_string()),
  };
  runtime.block_on(async move {
    let connection = match tokio::time::timeout(CALL_DEADLINE, Connection::system()).await {
      Ok(Ok(connection)) => connection,
      Ok(Err(e)) => return refuse(commands, &format!("no system bus: {e}")),
      Err(_) => return refuse(commands, "the system bus does not answer"),
    };
    let routes = Routes::new();
    match tokio::time::timeout(CALL_DEADLINE, resolver_signals(&connection)).await {
      Ok(Ok(signals)) => drop(tokio::spawn(route(signals, routes.clone()))),
      Ok(Err(e)) => return refuse(commands, &e.to_string()),
      Err(_) => return refuse(commands, "the system bus does not answer"),
    }
    let (daemon, watched) = watch::channel(Daemon::Asking);
    tokio::spawn(watch_daemon(connection.clone(), daemon));
    while let Some(command) = commands.recv().await {
      let (connection, watched) = (connection.clone(), watched.clone());
      match command {
        Command::Advertise(offer, facts, stop) => tokio::spawn(async move {
          tokio::select! {
            _ = stop => {}
            () = keep_advertised(connection, watched, offer, facts) => {}
          }
        }),
        Command::Browse(service_type, facts, stop) => {
          let routes = routes.clone();
          tokio::spawn(async move {
            tokio::select! {
              _ = stop => {}
              () = keep_browsing(connection, routes, watched, service_type, facts) => {}
            }
          })
        }
      };
    }
  });
}

/// No bus: the facility is unavailable for the life of the process.
fn refuse(mut commands: UnboundedReceiver<Command>, reason: &str) {
  log::info!("[ore] No service discovery: {reason}");
  availability::set(Facility::Discovery, Availability::Unavailable);
  // Closed first, so no command lands after this.
  commands.close();
  while let Ok(command) = commands.try_recv() {
    match command {
      Command::Advertise(_, facts, _) => facts.failed(DiscoveryError::Unavailable),
      Command::Browse(_, facts, _) => facts.failed(DiscoveryError::Unavailable),
    }
  }
}

// ---- the daemon --------------------------------------------------------------

/// Follow the daemon for the life of the process (see the module doc).
async fn watch_daemon(connection: Connection, daemon: watch::Sender<Daemon>) {
  // Each subscribed before the first look, so no change falls between.
  let owners = MatchRule::builder()
    .msg_type(Type::Signal)
    .sender("org.freedesktop.DBus")
    .and_then(|rule| rule.member("NameOwnerChanged"))
    .and_then(|rule| rule.add_arg(BUS_NAME))
    .map(|rule| rule.build());
  let states = signals_of(SERVER_PATH).and_then(|rule| rule.member("StateChanged")).map(|rule| rule.build());
  let subscribed = async {
    let owners = MessageStream::for_match_rule(owners?, &connection, None).await?;
    let states = MessageStream::for_match_rule(states?, &connection, None).await?;
    Ok::<_, zbus::Error>((owners, states))
  };
  let (mut owners, mut states) = match subscribed.await {
    Ok(streams) => streams,
    Err(e) => {
      log::info!("[ore] No service discovery: {e}");
      return settle(&daemon, Daemon::Down);
    }
  };
  let mut run = 0;
  loop {
    let now = look(&connection).await;
    let next = match (now, &*daemon.borrow()) {
      (Seen::Down, _) => Daemon::Down,
      (Seen::Settling, _) => Daemon::Asking,
      (Seen::Serving(owner), Daemon::Up { owner: before, run }) if owner == *before => Daemon::Up { owner, run: *run },
      (Seen::Serving(owner), _) => {
        run += 1;
        Daemon::Up { owner, run }
      }
    };
    settle(&daemon, next);
    tokio::select! {
      message = next_message(&mut owners) => {
        if message.is_none() {
          return settle(&daemon, Daemon::Down);
        }
        // Another process, or none: whatever runs starts again, also when
        // the new one is there before this looks.
        settle(&daemon, Daemon::Down);
      }
      message = next_message(&mut states) => {
        if message.is_none() {
          return settle(&daemon, Daemon::Down);
        }
      }
    }
  }
}

/// What one look at the daemon gives.
enum Seen {
  Down,
  /// It settles its host name.
  Settling,
  /// Its server runs, under this unique name.
  Serving(String),
}

async fn look(connection: &Connection) -> Seen {
  let state = match call(connection, SERVER_PATH, SERVER, "GetState", &()).await {
    Ok(state) => state,
    Err(e) => {
      log::debug!("[ore] Avahi does not answer: {e}");
      return Seen::Down;
    }
  };
  match (state.body().deserialize::<i32>(), state.header().sender()) {
    (Ok(SERVER_RUNNING), Some(owner)) => Seen::Serving(owner.to_string()),
    (Ok(SERVER_REGISTERING | SERVER_COLLISION), _) => Seen::Settling,
    _ => Seen::Down,
  }
}

fn settle(daemon: &watch::Sender<Daemon>, now: Daemon) {
  let there = match now {
    Daemon::Asking => Availability::Unknown,
    Daemon::Down => Availability::Unavailable,
    Daemon::Up { .. } => Availability::Available,
  };
  daemon.send_if_modified(|before| {
    let changed = *before != now;
    *before = now;
    changed
  });
  availability::set(Facility::Discovery, there);
}

/// Wait until the daemon serves, and give its unique name. None when it is
/// down and `wait` is false.
async fn serving(daemon: &mut watch::Receiver<Daemon>, wait: bool) -> Option<String> {
  loop {
    match &*daemon.borrow_and_update() {
      Daemon::Up { owner, .. } => return Some(owner.clone()),
      Daemon::Down if !wait => return None,
      Daemon::Asking | Daemon::Down => {}
    }
    daemon.changed().await.ok()?;
  }
}

// ---- calls, signals, objects ---------------------------------------------------

/// Why a call to the daemon failed.
#[derive(Debug)]
enum CallError {
  Collision,
  Denied,
  Other(String),
}

impl std::fmt::Display for CallError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      CallError::Collision => f.write_str("the name is taken"),
      CallError::Denied => f.write_str("the bus denied the call"),
      CallError::Other(message) => f.write_str(message),
    }
  }
}

impl From<CallError> for DiscoveryError {
  fn from(e: CallError) -> DiscoveryError {
    match e {
      CallError::Denied => DiscoveryError::NotAllowed,
      other => DiscoveryError::Failed(other.to_string()),
    }
  }
}

/// Call `method` and give its reply.
async fn call<B>(
  connection: &Connection,
  path: &str,
  interface: &str,
  method: &str,
  body: &B,
) -> Result<Message, CallError>
where
  B: serde::ser::Serialize + zbus::zvariant::DynamicType,
{
  let reply = connection.call_method(Some(BUS_NAME), path, Some(interface), method, body);
  match tokio::time::timeout(CALL_DEADLINE, reply).await {
    Ok(Ok(reply)) => Ok(reply),
    Ok(Err(zbus::Error::MethodError(name, _, _))) if name.as_str() == COLLISION_ERROR => Err(CallError::Collision),
    Ok(Err(zbus::Error::MethodError(name, _, _))) if name.as_str() == "org.freedesktop.DBus.Error.AccessDenied" => {
      Err(CallError::Denied)
    }
    Ok(Err(e)) => Err(CallError::Other(format!("{method}: {e}"))),
    Err(_) => Err(CallError::Other(format!("{method}: no answer within {} ms", CALL_DEADLINE.as_millis()))),
  }
}

fn signals_of(path: &str) -> zbus::Result<zbus::match_rule::Builder<'_>> {
  MatchRule::builder().msg_type(Type::Signal).sender(BUS_NAME)?.path(path)
}

/// The next message of `stream`: None when the connection is gone.
async fn next_message(stream: &mut MessageStream) -> Option<Message> {
  let next = std::future::poll_fn(|cx| -> Poll<_> { std::pin::Pin::new(&mut *stream).poll_next(cx) }).await;
  next?.inspect_err(|e| log::debug!("[ore] The system bus connection: {e}")).ok()
}

/// An object of the daemon, freed when dropped. Freeing an entry group
/// withdraws what it announced.
struct Object {
  connection: Connection,
  path: OwnedObjectPath,
  interface: &'static str,
  // Of an entry group: dropped once the daemon has freed it, which tells
  // the owner of the advertisement that it is withdrawn.
  facts: Option<Arc<AdvertisementFacts>>,
}

impl Object {
  async fn call<B>(&self, method: &str, body: &B) -> Result<Message, CallError>
  where
    B: serde::ser::Serialize + zbus::zvariant::DynamicType,
  {
    call(&self.connection, self.path.as_str(), self.interface, method, body).await
  }
}

impl Drop for Object {
  fn drop(&mut self) {
    let (connection, path, interface) = (self.connection.clone(), self.path.clone(), self.interface);
    let facts = self.facts.take();
    // Only this thread's tasks hold one, so a runtime is there; at its end
    // the daemon frees what the connection had.
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
      runtime.spawn(async move {
        if let Err(e) = call(&connection, path.as_str(), interface, "Free", &()).await {
          log::debug!("[ore] Avahi did not free {}: {e}", path.as_str());
        }
        drop(facts);
      });
    }
  }
}

/// The signals of one object, in order.
struct Signals {
  stream: MessageStream,
  owner: String,
}

impl Signals {
  /// The next signal's member and body: None when the connection is gone.
  async fn next(&mut self) -> Option<(String, Body)> {
    loop {
      let message = next_message(&mut self.stream).await?;
      let header = message.header();
      if header.sender().is_some_and(|sender| sender.as_str() == self.owner) {
        if let Some(member) = header.member() {
          return Some((member.to_string(), message.body()));
        }
      }
    }
  }
}

/// Make an object with the server's `method`.
async fn make<B>(
  connection: &Connection,
  interface: &'static str,
  method: &'static str,
  body: B,
  facts: Option<Arc<AdvertisementFacts>>,
) -> Result<Object, CallError>
where
  B: serde::ser::Serialize + zbus::zvariant::DynamicType + Send + Sync + 'static,
{
  // In a task of its own, which goes on when the caller is aborted: the
  // object that comes back is then dropped, and so freed.
  let made = {
    let connection = connection.clone();
    tokio::spawn(async move {
      let reply = call(&connection, SERVER_PATH, SERVER, method, &body).await?;
      let path =
        reply.body().deserialize::<OwnedObjectPath>().map_err(|e| CallError::Other(format!("{method}: {e}")))?;
      Ok(Object { connection, path, interface, facts })
    })
  };
  made.await.map_err(|e| CallError::Other(e.to_string()))?
}

/// Make an object with the server's `method`, and hear its signals. Not for
/// a resolver (see the module doc).
async fn object<B>(
  connection: &Connection,
  owner: &str,
  interface: &'static str,
  method: &'static str,
  body: B,
  queue: Option<usize>,
  facts: Option<Arc<AdvertisementFacts>>,
) -> Result<(Object, Signals), CallError>
where
  B: serde::ser::Serialize + zbus::zvariant::DynamicType + Send + Sync + 'static,
{
  let object = make(connection, interface, method, body, facts).await?;
  let rule = signals_of(object.path.as_str()).map(|rule| rule.build());
  let stream = match rule {
    Ok(rule) => MessageStream::for_match_rule(rule, connection, queue).await,
    Err(e) => Err(e),
  };
  let stream = stream.map_err(|e| CallError::Other(e.to_string()))?;
  Ok((object, Signals { stream, owner: owner.to_string() }))
}

/// The signals of every resolver of this connection, those still to be made
/// included.
async fn resolver_signals(connection: &Connection) -> zbus::Result<MessageStream> {
  let rule = MatchRule::builder().msg_type(Type::Signal).sender(BUS_NAME)?.interface(SERVICE_RESOLVER)?.build();
  MessageStream::for_match_rule(rule, connection, Some(BURST_QUEUE)).await
}

/// Hand each of `signals` to the resolver it is of, for the life of the
/// connection.
async fn route(mut signals: MessageStream, routes: Arc<Routes<Message>>) {
  while let Some(message) = next_message(&mut signals).await {
    let header = message.header();
    if let (Some(sender), Some(path)) = (header.sender(), header.path()) {
      routes.deliver(sender.as_str(), path.as_str(), message.clone());
    }
  }
}

/// Make a resolver, and hear its signals from the first one on.
async fn resolver<B>(
  connection: &Connection,
  routes: &Arc<Routes<Message>>,
  owner: &str,
  body: B,
) -> Result<(Object, Route<Message>), CallError>
where
  B: serde::ser::Serialize + zbus::zvariant::DynamicType + Send + Sync + 'static,
{
  let making = routes.making(owner);
  let object = make(connection, SERVICE_RESOLVER, "ServiceResolverPrepare", body, None).await?;
  let signals = making.claim(object.path.as_str());
  Ok((object, signals))
}

/// A spawned task, aborted when dropped.
struct Task(tokio::task::JoinHandle<()>);

impl Drop for Task {
  fn drop(&mut self) {
    self.0.abort();
  }
}

// ---- advertise -----------------------------------------------------------------

/// Why a run of an advertisement or a browse ended.
enum Ended {
  /// The daemon restarted or stopped: go on with the next one.
  Daemon,
  /// Refused for good.
  Refused(DiscoveryError),
}

async fn keep_advertised(
  connection: Connection,
  mut daemon: watch::Receiver<Daemon>,
  offer: Offer,
  facts: Arc<AdvertisementFacts>,
) {
  let mut wait = false;
  while let Some(owner) = serving(&mut daemon, wait).await {
    wait = true;
    let ended = tokio::select! {
      _ = daemon.changed() => Ended::Daemon,
      ended = advertise_once(&connection, &owner, &offer, &facts) => ended,
    };
    if let Ended::Refused(e) = ended {
      return facts.failed(e);
    }
  }
  facts.failed(DiscoveryError::Unavailable);
}

async fn advertise_once(connection: &Connection, owner: &str, offer: &Offer, facts: &Arc<AdvertisementFacts>) -> Ended {
  let run = async {
    let mut name = match &offer.name {
      Some(name) => name.clone(),
      None => text(call(connection, SERVER_PATH, SERVER, "GetHostName", &()).await?)?,
    };
    let (group, mut signals) =
      object(connection, owner, ENTRY_GROUP, "EntryGroupNew", (), None, Some(facts.clone())).await?;
    let txt: Vec<Vec<u8>> = offer.txt.iter().map(|(key, value)| format!("{key}={value}").into_bytes()).collect();
    let mut renames = 0;
    let mut add = true;
    loop {
      if add {
        add = false;
        let service = (ANY, ANY, NO_FLAGS, &name, &offer.service_type, DEFAULT, DEFAULT, offer.port, &txt);
        match group.call("AddService", &service).await {
          Ok(_) => drop(group.call("Commit", &()).await?),
          // Another service of this machine has the name.
          Err(CallError::Collision) => {
            (name, renames) = alternative(connection, &name, renames).await?;
            group.call("Reset", &()).await?;
            add = true;
            continue;
          }
          Err(e) => return Err(e),
        }
      }
      let Some((member, body)) = signals.next().await else {
        return Ok(());
      };
      if member != "StateChanged" {
        continue;
      }
      let (state, error) = body.deserialize::<(i32, String)>().map_err(|e| CallError::Other(e.to_string()))?;
      match state {
        GROUP_ESTABLISHED => {
          renames = 0;
          facts.registered(&name);
        }
        // Another host has the name, now or later on.
        GROUP_COLLISION => {
          (name, renames) = alternative(connection, &name, renames).await?;
          group.call("Reset", &()).await?;
          add = true;
        }
        GROUP_FAILURE => return Err(CallError::Other(format!("Avahi could not register the service: {error}"))),
        _ => {}
      }
    }
  };
  match run.await {
    Ok(()) => Ended::Daemon,
    Err(e) => Ended::Refused(e.into()),
  }
}

/// The daemon's next name after `name`, and the count of names tried.
async fn alternative(connection: &Connection, name: &str, renames: usize) -> Result<(String, usize), CallError> {
  if renames >= MAX_RENAMES {
    return Err(CallError::Other(format!("no free name after {MAX_RENAMES} tries, the last \"{name}\"")));
  }
  let next = call(connection, SERVER_PATH, SERVER, "GetAlternativeServiceName", &(name)).await?;
  Ok((text(next)?, renames + 1))
}

fn text(reply: Message) -> Result<String, CallError> {
  reply.body().deserialize::<String>().map_err(|e| CallError::Other(e.to_string()))
}

// ---- browse --------------------------------------------------------------------

async fn keep_browsing(
  connection: Connection,
  routes: Arc<Routes<Message>>,
  mut daemon: watch::Receiver<Daemon>,
  service_type: String,
  facts: Arc<BrowserFacts>,
) {
  let mut wait = false;
  while let Some(owner) = serving(&mut daemon, wait).await {
    let ended = tokio::select! {
      _ = daemon.changed() => Ok(()),
      ended = browse_once(&connection, &routes, &owner, &service_type, &facts) => ended,
    };
    facts.report(|table| table.clear());
    if let Err(e) = ended {
      // The first refusal is the answer to the call; a browse that ran is
      // taken up again.
      if !wait {
        return facts.failed(e.into());
      }
      log::warn!("[ore] The browse for {service_type} ended ({e}); trying again");
      tokio::time::sleep(RETRY).await;
    }
    wait = true;
  }
  facts.failed(DiscoveryError::Unavailable);
}

/// What the daemon sends of a name: interface, family, name, type, domain,
/// flags.
type Item = (i32, i32, String, String, String, u32);

async fn browse_once(
  connection: &Connection,
  routes: &Arc<Routes<Message>>,
  owner: &str,
  service_type: &str,
  facts: &Arc<BrowserFacts>,
) -> Result<(), CallError> {
  let asked = (ANY, ANY, service_type.to_string(), DEFAULT, NO_FLAGS);
  let (browser, mut signals) =
    object(connection, owner, SERVICE_BROWSER, "ServiceBrowserPrepare", asked, Some(BURST_QUEUE), None).await?;
  // Beside the signals, which come before its reply too.
  let start = browser.call("Start", &());
  let mut start = std::pin::pin!(start);
  let mut started = false;
  let mut resolvers: HashMap<(String, Scope), Task> = HashMap::new();
  loop {
    let signal = tokio::select! {
      reply = &mut start, if !started => {
        reply?;
        started = true;
        facts.listening();
        continue;
      }
      signal = signals.next() => signal,
    };
    let Some((member, body)) = signal else {
      return Ok(());
    };
    match member.as_str() {
      "ItemNew" | "ItemRemove" => {
        let Ok(item) = body.deserialize::<Item>() else {
          continue;
        };
        let scope = scope_of(item.0, item.1);
        let key = (item.2.clone(), scope);
        if member == "ItemRemove" {
          resolvers.remove(&key);
          let admitted = facts.report(|table| {
            table.gone(&item.2, scope);
            table.admit()
          });
          for (name, scope) in admitted {
            let (interface, family) = (scope.interface as i32, i32::from(scope.family));
            let waited = (interface, family, name.clone(), item.3.clone(), item.4.clone(), item.5);
            let resolving = resolve(connection.clone(), routes.clone(), owner.to_string(), waited, facts.clone());
            resolvers.insert((name, scope), Task(tokio::spawn(resolving)));
          }
        } else if facts.report(|table| table.seen(&item.2, scope)) {
          let resolving = resolve(connection.clone(), routes.clone(), owner.to_string(), item, facts.clone());
          resolvers.insert(key, Task(tokio::spawn(resolving)));
        }
      }
      "Failure" => return Err(CallError::Other(body.deserialize::<String>().unwrap_or_default())),
      _ => {}
    }
  }
}

fn scope_of(interface: i32, family: i32) -> Scope {
  // Both are small numbers of the daemon's, or -1 for "any".
  Scope { interface: interface.max(0) as u64, family: family.max(0) as u8 }
}

/// Keep `item` resolved: its record, again when it changes, for as long as
/// this runs.
async fn resolve(
  connection: Connection,
  routes: Arc<Routes<Message>>,
  owner: String,
  item: Item,
  facts: Arc<BrowserFacts>,
) {
  let (name, scope) = (item.2.clone(), scope_of(item.0, item.1));
  loop {
    match resolve_once(&connection, &routes, &owner, &item, scope, &facts).await {
      // The old record stands until the new one is there, a moment later.
      Ok(Resolved::OtherHost | Resolved::Behind) => continue,
      Err(e) => log::debug!("[ore] \"{name}\" did not resolve: {e}"),
    }
    facts.report(|table| table.record_gone(&name, scope));
    tokio::time::sleep(RETRY).await;
  }
}

/// What a resolver found: interface, family, name, type, domain, host,
/// address family, address, port, TXT strings, flags.
type Found = (i32, i32, String, String, String, String, i32, String, u16, Vec<Vec<u8>>, u32);

/// Why a resolver was given up without a failure.
enum Resolved {
  /// The name moved to another host (see the module doc).
  OtherHost,
  /// More changes came than its queue holds.
  Behind,
}

async fn resolve_once(
  connection: &Connection,
  routes: &Arc<Routes<Message>>,
  owner: &str,
  item: &Item,
  scope: Scope,
  facts: &BrowserFacts,
) -> Result<Resolved, CallError> {
  let (interface, family, name, service_type, domain, _) = item.clone();
  let asked = (interface, family, name, service_type, domain, family, NO_FLAGS);
  let (resolver, mut signals) = resolver(connection, routes, owner, asked).await?;
  resolver.call("Start", &()).await?;
  let mut host: Option<String> = None;
  while let Some(message) = signals.next().await {
    let (header, body) = (message.header(), message.body());
    match header.member().map_or("", |member| member.as_str()) {
      "Found" => {
        let found = body.deserialize::<Found>().map_err(|e| CallError::Other(e.to_string()))?;
        if host.get_or_insert_with(|| found.5.clone()) != &found.5 {
          return Ok(Resolved::OtherHost);
        }
        let address =
          found.7.parse::<IpAddr>().ok().and_then(|ip| Address::seen_on(ip, u32::try_from(scope.interface).ok()));
        let record = Record {
          host: found.5.trim_end_matches('.').to_string(),
          port: found.8,
          addresses: address.into_iter().collect(),
          txt: txt_entries(found.9.iter().map(Vec::as_slice)),
        };
        facts.report(|table| table.record(&item.2, scope, record));
      }
      "Failure" => return Err(CallError::Other(body.deserialize::<String>().unwrap_or_default())),
      _ => {}
    }
  }
  Ok(Resolved::Behind)
}
