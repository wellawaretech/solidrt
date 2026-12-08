//! The Linux and BSD arm: `org.freedesktop.Notifications` on the session
//! bus (the Desktop Notifications Specification), from one thread of its
//! own (`ore-notify`) that drives a zbus connection on a current-thread
//! tokio runtime, the portal probe's shape (`crate::portal`).
//!
//! The thread starts at the first availability read or the first post
//! (`start`). It connects and asks the server for its information within
//! `DEADLINE`, which settles `Facility::Notify`: `Available` when a server
//! answers, else `Unavailable` (one info line says why), and the thread
//! ends, so every later post answers `Unavailable`. Then it serves the
//! posts and closes sent over a channel, and listens for the server's
//! `ActionInvoked` (a tap: `super::tapped`, the `default` key being the
//! body) and `NotificationClosed` (the server's id is forgotten).
//!
//! A post answers once it is handed to the thread, before the server
//! answers: a refusal of the server is logged, never returned, so
//! `NotAllowed` cannot surface here. A post handed over while the fact is
//! still `Unknown` is dropped when the connection then fails (logged at
//! warn).
//!
//! The app's id maps to the server's id of its shown notification, so a
//! second post of one id replaces it in place (`replaces_id`) and a cancel
//! closes it. The map lives in the process: after a restart
//! `cancelNotification` cannot close a notification the previous process
//! showed, and a post of its id shows a second one (shown notifications
//! are not tracked, as on every platform). The hints follow the kind and sound as asked: the server has
//! no alarm clock (the alarm permission reads denied here), so a degraded
//! alarm still asks for critical urgency, no expiry and the alarm sound.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::task::Poll;
use std::time::Duration;

use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use zbus::export::futures_core::Stream;
use zbus::zvariant::Value;

use super::{Kind, Notification, NotifyError, Sound};
use crate::availability::{self, Availability, Facility};

/// How long the connection and the server's first answer may take before
/// the thread gives up and notifications read unavailable: room for the
/// bus to start an activatable server on first use, while a wedged bus
/// does not leave the fact unsettled (the portal probe's deadline).
const DEADLINE: Duration = Duration::from_secs(5);

/// The action key the specification reserves for a click on the body.
const ACTION_DEFAULT: &str = "default";
/// The label of the body's action: servers do not show it.
const ACTION_DEFAULT_LABEL: &str = "";
/// The `app_name` sent with a post: the server falls back to the sender.
const APP_NAME: &str = "";
/// The `app_icon` sent with a post: none, the server's default.
const APP_ICON: &str = "";
/// `replaces_id` for a new notification.
const NEW_NOTIFICATION: u32 = 0;
/// The `urgency` hint's critical level: shown until dismissed, over
/// do-not-disturb on most servers; the alarm kind's.
const URGENCY_CRITICAL: u8 = 2;
/// The freedesktop sound theme's alarm sound, the `sound-name` hint of
/// the alarm sound.
const ALARM_SOUND_NAME: &str = "alarm-clock-elapsed";
/// `expire_timeout` for a notification that stays until dismissed: the
/// alarm kind's.
const NEVER_EXPIRE: i32 = 0;
/// `expire_timeout` that leaves the expiry to the server's settings.
const SERVER_EXPIRY: i32 = -1;
/// The hint names the posts use.
const HINT_URGENCY: &str = "urgency";
const HINT_SOUND_NAME: &str = "sound-name";
const HINT_SUPPRESS_SOUND: &str = "suppress-sound";

#[zbus::proxy(
  interface = "org.freedesktop.Notifications",
  default_service = "org.freedesktop.Notifications",
  default_path = "/org/freedesktop/Notifications"
)]
trait Notifications {
  #[allow(clippy::too_many_arguments)]
  fn notify(
    &self,
    app_name: &str,
    replaces_id: u32,
    app_icon: &str,
    summary: &str,
    body: &str,
    actions: &[&str],
    hints: HashMap<&str, Value<'_>>,
    expire_timeout: i32,
  ) -> zbus::Result<u32>;

  fn close_notification(&self, id: u32) -> zbus::Result<()>;

  /// The server's name, vendor, version and specification version.
  fn get_server_information(&self) -> zbus::Result<(String, String, String, String)>;

  #[zbus(signal)]
  fn action_invoked(&self, id: u32, action_key: &str) -> zbus::Result<()>;

  #[zbus(signal)]
  fn notification_closed(&self, id: u32, reason: u32) -> zbus::Result<()>;
}

/// What the thread is asked to do.
enum Command {
  Post(Notification),
  Close(String),
}

/// The app's ids of the shown notifications, to the server's.
type Shown = Arc<Mutex<HashMap<String, u32>>>;

static THREAD: OnceLock<UnboundedSender<Command>> = OnceLock::new();

/// Start the thread, once per process; later calls do nothing. The unit
/// tests never start it: a thread settling the availability mid-test would
/// race them, and a unit test reaches no bus.
pub(super) fn start() {
  if cfg!(test) {
    return;
  }
  THREAD.get_or_init(|| {
    let (commands, receiver) = unbounded_channel();
    let spawned = std::thread::Builder::new().name("ore-notify".to_string()).spawn(move || run(receiver));
    if let Err(e) = spawned {
      // The receiver went with the closure: every post answers Unavailable.
      log::info!("[ore] The notification thread could not start: {e}");
    }
    commands
  });
}

/// Show `notification` (its kind and sound as asked, see the module doc):
/// sent to the thread, which logs a refusal of the server. `Unavailable`
/// when the thread ended (no server), which corrects the fact.
pub(super) fn post(notification: &Notification, _kind: Kind) -> Result<(), NotifyError> {
  send(Command::Post(notification.clone()))
    .inspect_err(|_| availability::set(Facility::Notify, Availability::Unavailable))
}

/// Close the shown notification `id`, if the server shows one.
pub(super) fn cancel(id: &str) {
  let _ = send(Command::Close(id.to_string()));
}

fn send(command: Command) -> Result<(), NotifyError> {
  start();
  let sent = THREAD.get().is_some_and(|commands| commands.send(command).is_ok());
  if sent {
    Ok(())
  } else {
    Err(NotifyError::Unavailable)
  }
}

/// The thread: connect within the deadline, settle the fact, serve.
fn run(commands: UnboundedReceiver<Command>) {
  let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
    Ok(runtime) => runtime,
    Err(e) => {
      log::info!("[ore] No runtime for notifications ({e}); notifications are unavailable");
      availability::set(Facility::Notify, Availability::Unavailable);
      return;
    }
  };
  runtime.block_on(async move {
    let mut commands = commands;
    let connected = match tokio::time::timeout(DEADLINE, connect()).await {
      Ok(connected) => connected,
      Err(_) => Err(format!("no answer within {} ms", DEADLINE.as_millis())),
    };
    match connected {
      Ok(proxy) => {
        availability::set(Facility::Notify, Availability::Available);
        serve(proxy, commands).await;
      }
      Err(reason) => {
        log::info!("[ore] No notification server: {reason}; notifications are unavailable");
        availability::set(Facility::Notify, Availability::Unavailable);
        // Closed first, so no post lands after the count.
        commands.close();
        let mut dropped = 0;
        while let Ok(command) = commands.try_recv() {
          if matches!(command, Command::Post(_)) {
            dropped += 1;
          }
        }
        if dropped > 0 {
          log::warn!("[ore] {dropped} notification(s) set before the bus failed were not shown");
        }
      }
    }
  });
}

/// The session bus and the server behind it: its information call is the
/// check that a server answers (an activatable one starts on it).
async fn connect() -> Result<NotificationsProxy<'static>, String> {
  let connection = zbus::Connection::session().await.map_err(|e| format!("no session bus: {e}"))?;
  let proxy = NotificationsProxy::new(&connection).await.map_err(|e| e.to_string())?;
  let (name, _vendor, version, _spec) = proxy.get_server_information().await.map_err(|e| e.to_string())?;
  log::info!("[ore] Notifications through {name} {version}");
  Ok(proxy)
}

/// Serve the commands until every sender is gone, with the signal
/// listener beside.
async fn serve(proxy: NotificationsProxy<'static>, mut commands: UnboundedReceiver<Command>) {
  let shown: Shown = Arc::new(Mutex::new(HashMap::new()));
  let invoked = proxy
    .receive_action_invoked()
    .await
    .inspect_err(|e| log::warn!("[ore] Notification taps cannot be heard: {e}"))
    .ok();
  let closed = proxy
    .receive_notification_closed()
    .await
    .inspect_err(|e| log::warn!("[ore] Closed notifications cannot be heard: {e}"))
    .ok();
  tokio::spawn(listen(shown.clone(), invoked, closed));
  while let Some(command) = commands.recv().await {
    match command {
      Command::Post(notification) => show(&proxy, &shown, &notification).await,
      Command::Close(id) => {
        let server_id = lock(&shown).remove(&id);
        if let Some(server_id) = server_id {
          if let Err(e) = proxy.close_notification(server_id).await {
            log::debug!("[ore] Notification \"{id}\" was not closed: {e}");
          }
        }
      }
    }
  }
}

/// One signal, from whichever stream had one (None: that stream ended).
enum Signal {
  Invoked(Option<ActionInvoked>),
  Closed(Option<NotificationClosed>),
}

/// Hear the taps and the closes in one task, the tap first. A click on a
/// notification sends `ActionInvoked` and then `NotificationClosed`, and
/// the connection hands each stream its messages in that wire order, so
/// a ready close has its tap ready too. Polling the taps first means the
/// tap still finds the app's id before the close forgets it; two tasks
/// would race there and drop the tap.
async fn listen(shown: Shown, invoked: Option<ActionInvokedStream>, closed: Option<NotificationClosedStream>) {
  let mut invoked = invoked.map(Box::pin);
  let mut closed = closed.map(Box::pin);
  while invoked.is_some() || closed.is_some() {
    let signal = std::future::poll_fn(|cx| {
      if let Some(stream) = invoked.as_mut() {
        if let Poll::Ready(item) = stream.as_mut().poll_next(cx) {
          return Poll::Ready(Signal::Invoked(item));
        }
      }
      if let Some(stream) = closed.as_mut() {
        if let Poll::Ready(item) = stream.as_mut().poll_next(cx) {
          return Poll::Ready(Signal::Closed(item));
        }
      }
      Poll::Pending
    })
    .await;
    match signal {
      Signal::Invoked(None) => invoked = None,
      Signal::Closed(None) => closed = None,
      Signal::Invoked(Some(signal)) => {
        let Ok(args) = signal.args() else {
          continue;
        };
        let Some(id) = app_id(&lock(&shown), *args.id()) else {
          continue;
        };
        let key = *args.action_key();
        super::tapped(&id, if key == ACTION_DEFAULT { None } else { Some(key) });
      }
      Signal::Closed(Some(signal)) => {
        if let Ok(args) = signal.args() {
          let server_id = *args.id();
          lock(&shown).retain(|_, shown_id| *shown_id != server_id);
        }
      }
    }
  }
}

/// Post `notification`, replacing the shown one of its id.
async fn show(proxy: &NotificationsProxy<'static>, shown: &Shown, notification: &Notification) {
  let replaces = lock(shown).get(&notification.id).copied().unwrap_or(NEW_NOTIFICATION);
  let mut actions = vec![ACTION_DEFAULT, ACTION_DEFAULT_LABEL];
  for action in &notification.actions {
    actions.push(action.id.as_str());
    actions.push(action.label.as_str());
  }
  let alarm = notification.kind == Kind::Alarm;
  let mut hints = HashMap::new();
  if alarm {
    hints.insert(HINT_URGENCY, Value::from(URGENCY_CRITICAL));
  }
  match notification.sound {
    Sound::Default => {}
    Sound::Alarm => {
      hints.insert(HINT_SOUND_NAME, Value::from(ALARM_SOUND_NAME));
    }
    Sound::None => {
      hints.insert(HINT_SUPPRESS_SOUND, Value::from(true));
    }
  }
  let expire = if alarm { NEVER_EXPIRE } else { SERVER_EXPIRY };
  let posted =
    proxy.notify(APP_NAME, replaces, APP_ICON, &notification.title, &notification.body, &actions, hints, expire).await;
  match posted {
    Ok(server_id) => {
      lock(shown).insert(notification.id.clone(), server_id);
    }
    Err(e) => log::warn!("[ore] Notification \"{}\" was not shown: {e}", notification.id),
  }
}

/// The app's id of the server's `server_id`.
fn app_id(shown: &HashMap<String, u32>, server_id: u32) -> Option<String> {
  shown.iter().find(|(_, shown_id)| **shown_id == server_id).map(|(id, _)| id.clone())
}

fn lock(shown: &Shown) -> MutexGuard<'_, HashMap<String, u32>> {
  shown.lock().unwrap_or_else(PoisonError::into_inner)
}
