---
title: "flux:notify: what the OS shows the user"
description: "ore::notify (a pure notification store with a file, an Android arm over NotificationManager and the alarm-clock API, a Linux arm over org.freedesktop.Notifications on zbus, unavailable stubs for Windows, macOS and iOS with the mapping noted), timed delivery as an internal wake of ore::wake routed back to notify, a tap as a wake fire with a reserved id prefix delivered as the `notify` wake event, flux:notify (notify, cancelNotification, notifications), the notify and alarm permissions, the kind degradation rule, and the pack's uses patching extended with notify and alarm."
created: 2026-12-07
---

# flux:notify: what the OS shows the user

Plan for the backlog item it replaced, the other half of the split made
2026-12-07 while building scheduled wakes (okf/plans/scheduled-wakes.md):
`flux:wake` is the OS running the app's code, `flux:notify` is the OS
presenting something to the person. The word "alarm" is this module's; a
timed run of the app's code is a scheduled wake.

## Decisions that need the maintainer (planned with the recommendation; not blocking)

1. **A tap opens the window; an action runs the background entry.** The
   item says the app is "woken or launched". Recommendation (planned): a
   tap on the notification's body starts or foregrounds the window (the
   person wants to see the app), delivered as a `wake` of reason `notify`
   once the window's entry ran; an action is a wake for the background
   entry by default (snooze, mark done: no window needed), and an action
   with `opens: true` opens the window instead. An action's record is
   `{ id, label, opens? }`, one field more than the item's `id` and
   `label`.
2. **A timed notification rides ore::wake as an internal wake.** The item
   says the timed delivery "is a scheduled wake that posts the
   notification, so it shares flux:wake's receiver and queue".
   Recommendation (planned): ore::notify sets a wake in ore::wake with the
   reserved id prefix `notify:` (`ore::notify::WAKE_PREFIX`) and ore::wake
   routes a fire of such an id to `ore::notify::due` instead of the pending
   queue. One timer thread, one file-persist path, one re-arm at boot, one
   missed rule, no second AlarmManager binding. Apps cannot set or cancel a
   wake with the prefix (`Invalid`), and `scheduledWakes()` hides them.
3. **A tap is a wake fire too.** Recommendation (planned): a tap or an
   action is pushed into ore::wake's pending queue as a `Fire { id:
   "notify:<id>", at: now, data: <action or ""> }` (`ore::wake::push_fire`),
   and lattice's `emit_fires` turns a fire with the prefix into the `notify`
   wake event `{ reason: "notify", id, action }`. Every no-loss guard the
   wake plan built (requeue on an engine that ends first, the refused
   broadcast's redelivery, the host start's drain) covers a tap for free,
   and `wake_from_trigger` needs one more row, not a second delivery path.
4. **`sound` is a vocabulary, not a file.** Android's channel sound needs a
   resource or content URI; a sound file of the app would need the
   FileProvider to serve it with a grant to the system UI, and a channel's
   sound is fixed at its creation. Recommendation (planned): `sound?:
   "default" | "alarm" | "none"` (the platform's notification sound, its
   alarm sound, silent). A custom sound file is a later item
   (okf/backlog, one line).
5. **The `alarm` permission is the full-screen right.** On Android the
   alarm kind is gated twice: `SCHEDULE_EXACT_ALARM` (already the
   `exact-wake` permission) for `setAlarmClock`, and `USE_FULL_SCREEN_INTENT`
   (a special app access on Android 14, `canUseFullScreenIntent`) for the
   lock-screen presentation. Recommendation (planned): `Permission::Alarm`
   ("alarm") is the full-screen right (Android: `canUseFullScreenIntent`,
   its settings screen as the request, answered at the next foreground,
   the exact-wake shape); the exactness stays `exact-wake`. The kind is
   presented as `alarm` only when both read `Granted`. On iOS the same name
   will be AlarmKit's authorization. The desktops read `Denied` (no alarm
   clock for third-party apps there); the kind degrades.
6. **No dismissal tracking.** `notifications()` lists what waits for its
   time (and the repeats); a once notification leaves the store when it is
   posted. Tracking "showing" would need a delete intent on Android that
   cold-starts the process for every swipe-away, and a `NotificationClosed`
   watch on Linux, for a `state` field nothing needs yet. Recommendation
   (planned): leave it out; `cancelNotification(id)` always takes a shown
   notification down too, and resolves true when a record existed.
7. **`quiet` works where the OS reports the foreground.** ore learns the
   foreground from the lifecycle watch (`DidForeground`/`WillBackground`),
   which SDL reports on Android and iOS only. Recommendation (planned):
   `quiet: true` suppresses a notification due while ore reads foreground;
   on the desktops it does nothing, and the doc says so with the
   alternative (the app skips `notify()` when its window has focus, which
   it knows). No desktop focus tracking in ore for this.
8. **`notify` denied rejects.** Recommendation (planned): `notify()` asks
   for the `notify` permission when it reads `Prompt` (Android 13's
   runtime prompt, inside the call like an exact `scheduleWake`), and
   rejects with a `NotAllowedError` (the web's name for a denied
   `Notification`) when it reads `Denied` after that. Nothing is stored
   then; a notification Android would drop silently is not a notification.
9. **The ringing screen is the app's window.** Android's full-screen
   intent starts an activity; a SolidRT app has one, `MainActivity`.
   Recommendation (planned): the alarm kind's full-screen intent is the
   NOTIFY intent to `MainActivity` with an extra `full-screen`, which
   `onCreate`/`onNewIntent` turn into `setShowWhenLocked(true)` and
   `setTurnScreenOn(true)`; the app draws the ringing screen from the
   `notify` wake and takes the ringing down with `cancelNotification(id)`.
   Snooze and stop are the app's own actions (the item's "with snooze and
   stop" is iOS's AlarmKit, which brings its own).

## Review findings

What holds, from the code read:

- The Android receiver path is general: `SolidRTWakeReceiver` (non-exported,
  the app's own PendingIntents and the system reach it) runs
  `SolidRTWindowless.deliver` (`nativeDeliver`: `publish_raw`, `open_quiet`,
  `wake::wake_from_trigger`, `wake::deliver`) and, with `DELIVERED_NONE`,
  `run` (`nativeRun`, `android_windowless`, the windowless host). Adding an
  action is one intent-filter line and one `Trigger` row (`classify`).
- `wake::deliver` serves every entry (the receiver, the desktop sink, the
  test verb, the dev server), and `Wake::scheduled(fires)` carries fires
  alone with every guard (`Undelivered`, `end_gui_host`'s requeue,
  `Unstarted`). A tap pushed as a fire needs none of that again.
- `ore::permission` has the deferred Android answer (`DEFERRED`,
  `answer_deferred` at `DidForeground`), the settings-screen request shape
  (`request_exact_wake`) and `refresh`; the alarm permission is a second
  instance of it. The runtime-permission path (`SDL_RequestAndroidPermission`,
  the asked-before bit) serves `POST_NOTIFICATIONS` unchanged.
- zbus `=5.19.0` is pinned in the workspace and used by ore on Linux and the
  BSDs (`portal.rs`: a one-shot current-thread tokio runtime on a thread of
  its own; the `proxy` macro is exported without default features). The
  Linux arm needs no new dependency.
- The launch facts reach the runtime as `getArguments()` flags (`--restored`,
  `--link`) parsed by `launch_arg` into `Launch`; a launch wake is one more
  pair of flags, spelled as the windowless ones (`--wake`, `--wake-data`).
- Availability and permission are tables (`Facility::ALL`,
  `Permission::ALL`); flux's `_named` lookups iterate them, so the new names
  need no flux change beyond the tests.
- The pack patches permissions only (`addUsesPermissions`); components live
  in the stock runner's manifest. The NOTIFY action on the wake receiver and
  the activity flags are runner changes, not pack ones.

Where the item is thin or wrong:

- "A channel per sound/kind": right, and a channel's importance, sound and
  audio usage are fixed once created, so the channel id must encode kind and
  sound (`solidrt.notification.default`, `solidrt.alarm.alarm`, ...), created
  lazily. Changing a channel later is a new id.
- "`USE_EXACT_ALARM` (alarm-clock apps, Play policy restricted) or the
  exact-wake grant": `USE_EXACT_ALARM` is an auto-granted alternative Play
  reserves for alarm-clock and calendar apps; adopting it would put a
  policy decision into the stock runner for every app. Planned: the
  exact-wake grant only, which the item already has.
- "a `PendingIntent` back into the app with the id and action": two kinds,
  `getActivity` for the body and an `opens` action, `getBroadcast` to the
  wake receiver for the rest (decision 1). The data URI
  (`solidrt-notify:<id>#<action>`) keeps same-code intents distinct, as
  the wake's does.
- "Android 14 gates [full-screen intents] to alarm and call apps": on Play;
  for a sideloaded app the user switches it in the settings
  (`Settings.ACTION_MANAGE_APP_USE_FULL_SCREEN_INTENT`). That switch is the
  `alarm` permission's request (decision 5).
- The item's `notify(id, opts)` "a second call replaces": a replace of a
  shown notification updates it in place (same tag) on Android and
  `replaces_id` on Linux; a replace of a scheduled one re-arms its wake.
- The item has no desktop availability rule. Planned: Linux `Unknown` until
  the notify thread's first connection settles it (`Available` when the bus
  has `org.freedesktop.Notifications`, `Unavailable` on a session without
  it, a server); Windows, macOS, iOS `Unavailable`.
- `Wake.data` is a string map and the typed shape is the event (the wake
  plan's rule): the `notify` wake is `{ reason: "notify", id, action }` as
  an event, built from a fire; nothing new in `Wake`.

## Scope widened

- **ore::wake gains internal wakes**: the reserved id prefix (validation
  refuses it from the app, `Session::list` and `list` hide it), the routing
  of a fire with the prefix to `crate::notify::due` in `fired`, `fire_due`
  (`open`, `rearm`, `fire_due_now`), `pub(crate) fn push_fire(fire)` (push,
  persist, signal the sink), and `ScheduledWake.alarm_clock: bool`
  (`#[serde(default)]`, `#[doc(hidden)]`, always false from flux): the
  Android arm arms it with `setAlarmClock` (the status-bar alarm icon,
  exempt from battery restrictions; it needs the exact-wake grant like
  `setExactAndAllowWhileIdle`, so it falls back the same way).
- **"notify" is a second reserved wake reason** (`check_reason`), and
  `emit_fires` shapes a prefixed fire as the `notify` event.
- **`Launch` gains a wake** (`--wake`, `--wake-data` in `getArguments`),
  delivered through `wake::wake_from_trigger` and `wake::deliver` once the
  GUI host registered its background entry. `wake_from_trigger` loses its
  Android-only cfg.
- **ore gets a foreground fact** (`notify::on_lifecycle`, wired in
  `platform.rs` beside haptics and permission), for `quiet`.
- **`ore::permission` grows two**: `Notify` (a runtime permission on
  Android 13, `areNotificationsEnabled` below) and `Alarm` (decision 5).
- **`uses` grows two**: `notify` (on by default, `POST_NOTIFICATIONS`) and
  `alarm` (default off, `USE_FULL_SCREEN_INTENT`); `DECLARED_CAPABILITIES`
  too.
- **Java splits**: `SolidRTNotify.java` holds the notification bodies
  (channels, builder, intents); `SolidRTContext` keeps thin static entry
  points so native's one helper class stays one.

## iOS, Windows and macOS: how the contract maps (no code in this plan)

- **iOS.** `UNUserNotificationCenter`: `requestAuthorization` is the
  `notify` permission (`Prompt` until asked, then the center's settings
  status); a notification with `at` is a `UNCalendarNotificationTrigger` or
  `UNTimeIntervalNotificationTrigger` (repeats as the interval), so the arm
  schedules itself and sets no internal wake (`Arm::schedules_itself()`
  true; the store still holds the record); `actions` are a
  `UNNotificationCategory` per action set (`UNNotificationActionOptions
  .foreground` for `opens`); a tap or action arrives in
  `userNotificationCenter(_:didReceive:)` in the app's own process and
  calls `tapped(id, action)`, so the same fire path delivers it under the
  live platform (the windowless host is Android's). `sound: "alarm"` is a
  `UNNotificationSound` of the default critical sound where the entitlement
  exists, else the default. `kind: "alarm"`: AlarmKit (iOS 26) presents the
  alarm with its own sound and buttons with the app killed; the person's
  one-time AlarmKit authorization is the `alarm` permission; the outcome
  reaches the app through its intent as `tapped`. Below iOS 26 the alarm
  kind degrades and the record says `kind: "notification"`. Until the arm
  lands: `availability("notify")` reads `Unavailable`, both permissions
  `Denied`.
- **macOS.** `UNUserNotificationCenter` needs a bundle identity, which a
  bare executable has not; `Unavailable` until the macOS pack exists.
- **Windows.** WinRT toasts need an AUMID (a Start shortcut or an MSIX
  identity) and a COM activator for the actions; `Unavailable` until the
  MSIX pack exists.

Nothing in the record, the events or the file is Android-shaped: `at` is
epoch ms, `every` ms, `sound` a vocabulary, `kind` a word, actions ids.

## Decisions taken

- The contract (`flux:notify`):

  ```ts
  notify(id, { title, body?, at?, every?, sound?, actions?, kind?, quiet? }): Promise<Notification>
  cancelNotification(id): Promise<boolean>
  notifications(): Promise<Notification[]>
  // Notification = { id, title, body, at?, every?, sound, actions, kind, quiet }
  ```

  `id` a non-empty string (a second call replaces); `title` a non-empty
  string; `body` a string (default ""); `at` a whole number of epoch ms not
  before the epoch, absent means now; `every` a whole number of ms above
  zero, needs `at`; `sound` one of `"default" | "alarm" | "none"` (default
  `"default"`, `"alarm"` for the alarm kind); `actions` up to
  `MAX_ACTIONS = 3` (Android shows three) of `{ id: non-empty string,
  label: non-empty string, opens?: boolean }` with distinct ids; `kind`
  `"notification" | "alarm"` (default `"notification"`); `quiet` a boolean
  (default false). Validation throws (TypeError on a wrong type or an
  empty string, RangeError on a number out of range or too many actions);
  everything is dev today.
- The record's `kind` is what the platform will present given what it
  grants now: `alarm` iff asked, the `alarm` permission `Granted`, the
  exact-wake permission `Granted` (so `setAlarmClock` arms) and the
  project declares both uses; else `notification`. A degraded alarm still
  posts on the alarm channel with the alarm sound. `sound` in the record
  is as asked.
- The `notify` wake event: `{ reason: "notify", id: string, action: string
  | null }` (`action` null for the body and the full-screen presentation);
  the types narrow on `action !== undefined` (the other two shapes get
  `action?: undefined`), as scheduled wakes narrow on `id`.
- Delivery of a tap: killed app, body tap: the activity starts with the
  NOTIFY intent, `getArguments` carries `--wake notify --wake-data id=..
  --wake-data action=..` (`--wake-data full-screen=true` for the alarm's
  screen), `launch_arg` fills `Launch.wake`, and `start_with` delivers it
  (`wake_from_trigger` then `wake::deliver`) right after
  `set_gui_background`: the background entry runs for it and the window's
  JS gets the `notify` event once its top level ran (`gui_engine_ready`).
  Window in front, body tap: `onNewIntent` calls `SolidRTWindowless.deliver`
  with the intent, the GUI host takes it. Action (no `opens`): the
  broadcast to `SolidRTWakeReceiver` with the NOTIFY action, the existing
  receiver path (killed: the windowless run; window: beside it). A refused
  broadcast (a run going) is redelivered like a wake's: the tap already
  waits in the queue.
- Timed delivery: `ore::notify::set` with `at` stores the record and sets
  the internal wake (`id = "notify:<id>"`, `at`, `every`, `exact = kind ==
  alarm`, `alarm_clock = kind == alarm`, `data = ""`). Its fire routes to
  `notify::due(id, at)`, which posts (or suppresses: `quiet` and
  foreground), removes a once record and keeps a repeat (the wake advanced
  it). A notification with no `at` posts at once and stores nothing.
  Missed: a fire missed while the process was down (desktop) or the device
  off posts at the next start or boot, late; nothing is replayed per
  period (the wake's rule).
- Android channels: `solidrt.<kind>.<sound>`; notification kind importance
  DEFAULT (`sound: "none"`: LOW), alarm kind importance HIGH with
  `AudioAttributes` usage ALARM (the alarm stream, through silent mode; DND
  follows the user's channel switch), `setAutoCancel(true)`, the body's
  `contentIntent`, `setFullScreenIntent(.., true)` and
  `CATEGORY_ALARM` for a presented alarm, `NotificationManager.notify(tag =
  id, 0, ..)`, cancel by tag. Request codes: `request_code("notify:<id>")`
  for the body, `request_code("notify:<id>#<action>")` per action, with
  the data URI keeping them distinct.
- Linux: one thread `ore-notify` with a current-thread tokio runtime, a
  `zbus::Connection::session()`, a `#[zbus::proxy]` for
  `org.freedesktop.Notifications` (`Notify`, `CloseNotification`, the
  signals `ActionInvoked` and `NotificationClosed`), commands over an
  `mpsc` channel (`Post`, `Close`), a map of the app's id to the server's
  `u32` (replacement passes `replaces_id`; `NotificationClosed` drops the
  entry). Actions as `["default", "<label>", "<id>", "<label>", ..]`; hints
  `urgency` 2 for the alarm kind, `sound-name` "alarm-clock-elapsed" for
  `"alarm"`, `suppress-sound` for `"none"`; `ActionInvoked` with
  `"default"` is a body tap (`action` null). The connection settles the
  availability at its first result; a failed connection reads
  `Unavailable` and every call rejects `Unavailable`.
- Store: `<client_dir>/notifications.json` beside `wakes.json`, serde,
  rewritten whole: `{ "records": [{ "id", "title", "body", "at", "every",
  "sound", "actions": [{ "id", "label", "opens" }], "kind", "quiet" }] }`.
  Opened by `storage::enter` before `ore::wake::open` (a routed fire needs
  the store), and in `nativeDeliver`/`android_windowless` with the quiet
  open.
- Permissions: `Permission::Notify` ("notify"): Android 13+ the runtime
  mapping over `POST_NOTIFICATIONS` (the asked bit applies), below
  `areNotificationsEnabled()` as `Granted`/`Denied`; Linux `Granted`;
  Windows, macOS, iOS `Denied` for now. `Permission::Alarm` ("alarm"):
  Android 14+ `canUseFullScreenIntent()`, Android 10 to 13
  `checkSelfPermission(USE_FULL_SCREEN_INTENT)`, below `Granted`; its
  request the settings screen on the activity, deferred; every other
  platform `Denied`. Neither has a `Prompt` beyond the Android 13 runtime
  prompt.
- Availability: `Facility::Notify` ("notify"): Android `Available`; Linux
  and the BSDs `Unknown` until the thread's first connection; Windows,
  macOS, iOS `Unavailable`. The record-only session (the test host)
  overrides it `Available`, as wake does.
- `Session` (the link shape): record-only keeps a private store, posts
  nothing, arms nothing, answers `kind` as asked; a `requested()` log of
  every posted notification (`REQUESTED_LOG_CAP = 64`) for a test or an
  agent to read back.

## Files

Create:
- `ore/src/notify.rs` (the contract, the process store, `Session`, the
  foreground fact, the tap entry `tapped`)
- `ore/src/notify/store.rs` (pure core: records, validation, serde)
- `ore/src/notify/android.rs` (JNI to `SolidRTContext.notify*`)
- `ore/src/notify/linux.rs` (the zbus thread)
- `ore/src/tests/notify.rs`
- `flux/src/ore_plugins/notify.rs`
- `flux/tests/notify.test.ts`
- `packages/flux-types/modules/notify.d.ts`
- `lattice/android/app/src/main/java/com/solidrt/app/SolidRTNotify.java`

Change:
- `ore/src/wake.rs`, `ore/src/wake/schedule.rs`, `ore/src/wake/android.rs`
  (the prefix, the routing, `push_fire`, `alarm_clock`), `ore/src/lib.rs`
  (`pub mod notify`), `ore/src/availability.rs` (`Facility::Notify`),
  `ore/src/permission.rs` (`Notify`, `Alarm`), `ore/src/platform.rs`
  (`notify::on_lifecycle`), `ore/src/tests/wake.rs`,
  `ore/src/tests/availability.rs`, `ore/src/tests/permission.rs`,
  `ore/src/tests/mod.rs`
- `flux/src/ore_plugins/mod.rs`, `flux/src/plugins/mod.rs`,
  `flux/src/lib.rs`, `flux/tests/availability.test.ts`,
  `flux/tests/permissions.test.ts`, `flux/tests/wake.test.ts` (the prefix
  is refused)
- `lattice/src/wake.rs` (`ACTION_NOTIFY`, `Trigger::Notify`,
  `NOTIFY_REASON`, `check_reason`, `emit_fires`), `lattice/src/entry.rs`
  (`launch_arg`), `lattice/src/lib.rs` (`Launch.wake`, its delivery,
  `nativeDeliver` opens the store, `stepped_engine` record-only, the
  prelude's `on_tap` is not needed: a tap signals the wake sink),
  `lattice/src/storage.rs` (`enter` opens the store), `lattice/src/manifest.rs`
  (`DECLARED_CAPABILITIES`), `lattice/src/tests/wake.rs`,
  `lattice/src/tests/windowless.rs`
- `lattice/android/app/src/main/java/com/solidrt/app/SolidRTContext.java`,
  `SolidRTActivity.java`, `SolidRTWindowless.java`,
  `lattice/android/app/src/main/AndroidManifest.xml`,
  `lattice/android/app/src/player/AndroidManifest.xml`
- `packages/cli/src/lib/uses.ts`, `packages/cli/src/pack/main.ts`,
  `packages/cli/src/pack/docs.md`, `packages/cli/src/init/scaffold/package.json`,
  `packages/cli/tests/project-uses.test.ts`
- `packages/flux-types/index.d.ts`, `packages/flux-types/lattice/events.d.ts`,
  `docs/runtime/index.md`
- `okf/design/platform-layering.md` (the local notifications row points
  here), `okf/backlog/notify.md` -> `okf/plans/notify.md` (this file)

## Steps (ordered)

### 1. ore::wake: internal wakes (`wake.rs`, `wake/schedule.rs`, `wake/android.rs`, tests)

- `ScheduledWake` gains `#[serde(default)] #[doc(hidden)] pub alarm_clock:
  bool` (doc: "armed as the platform's alarm clock, set by `crate::notify`
  for its alarm kind; an embedder passes false"). `arm` on Android passes it
  to `wakeSet(.., exact, alarmClock)`: `alarmClock && exact allowed` arms
  with `setAlarmClock(new AlarmClockInfo(at, showIntent), pending)`
  (`showIntent` the NOTIFY activity intent of the notification, built by
  `SolidRTNotify.showIntent`), answered `ARMED_EXACT`; a `SecurityException`
  falls through to the existing branches.
- `pub(crate) const INTERNAL_PREFIX: &str = "notify:"` lives in `notify.rs`
  as `pub const WAKE_PREFIX`; `wake::validate` refuses an app id with it
  (`Invalid("the id prefix \"notify:\" is reserved")`) through a
  `set_internal` twin that skips that one check (`pub(crate) fn
  set_internal(wake, respond)`; `set` keeps its signature and checks).
  `clear_internal(id)` likewise; `Session::list`, `list` and
  `Schedule::records` filter the prefix out (`Schedule::records_visible`).
- Routing: after `schedule.fired(..)` in `fired`, after `fire_due(..)` in
  `open_with`, `rearm` and `fire_due_now`, `route_internal(&mut
  store.schedule)` takes the pending fires whose id starts with the prefix
  (`Schedule::take_pending_with_prefix`) and, with the lock released, calls
  `crate::notify::due(fire)` for each. The sink is signalled only when
  app fires remain.
- `pub(crate) fn push_fire(fire: Fire)`: push to pending (with no store
  open: logged, dropped), persist, `signal()`.
- Tests (`ore/src/tests/wake.rs`): `an_internal_prefix_is_refused_from_the_app_and_hidden_from_list`,
  `an_internal_fire_is_routed_not_pended` (a `Schedule` with one prefixed
  and one plain record due: `take_pending_with_prefix` yields the one, the
  other stays), `the_file_round_trips_the_alarm_clock_flag_and_defaults_it`.

### 2. ore::notify core (`notify/store.rs`, `notify.rs`, availability, permission, platform, tests)

`store.rs`, no platform, no I/O, no statics:

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)] pub enum Kind { Notification, Alarm }   // name(): "notification" | "alarm"; from_name
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)] pub enum Sound { Default, Alarm, None }  // name(), from_name
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)] pub struct Action { pub id: String, pub label: String, pub opens: bool }
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification { pub id: String, pub title: String, pub body: String, pub at: Option<i64>, pub every: Option<i64>, pub sound: Sound, pub actions: Vec<Action>, pub kind: Kind, pub quiet: bool, pub ask_alarm: bool }   // ask_alarm false: the project excludes alarm or exact-wake
/// What the app reads back: the notification and the kind the platform presents.
#[derive(Clone, Debug, PartialEq, Eq)] pub struct Record { pub notification: Notification, pub kind: Kind }
pub const MAX_ACTIONS: usize = 3;   // what Android shows
#[derive(Default, Serialize, Deserialize)] pub(crate) struct Store { records: Vec<Notification> }
impl Store { decode, encode, set (replace or insert; the previous), remove(id) -> Option<Notification>, get(id), records() -> Vec<Notification>, advance(id, at) }
pub(crate) fn validate(n: &Notification) -> Result<(), NotifyError>;   // non-empty id and title, at >= 0, every > 0 and needs at, <= MAX_ACTIONS actions, non-empty distinct action ids and labels, no WAKE_PREFIX in the id
pub(crate) fn presented_kind(n: &Notification, alarm: PermissionState, exact: PermissionState) -> Kind;   // the degradation rule, pure
```

`notify.rs`, the contract (module doc: the platform table, the desktop
meaning, decision 7's `quiet` rule, the mapping section above):

```rust
pub use store::{Action, Kind, Notification, Record, Sound, MAX_ACTIONS};
pub const WAKE_PREFIX: &str = "notify:";
pub enum NotifyError { Unavailable, NotAllowed, NotOpen, Invalid(String), Failed(String) }   // Display like WakeError
pub type NotifyResponder = Box<dyn FnOnce(Result<Record, NotifyError>) + Send>;
pub type NotifyStored = Box<dyn FnOnce() + Send>;
pub fn availability() -> Availability;  pub(crate) fn probe() -> Availability;
pub fn open(dir: &Path) -> Result<(), String>;  pub fn open_quiet(dir: &Path) -> Result<(), String>;   // load, re-set the internal wakes of every record (idempotent: same id, same PendingIntent)
pub fn set(n: Notification, stored: NotifyStored, respond: NotifyResponder);   // validate; Unavailable; NotOpen; permission flow (below); at: store + wake::set_internal; no at: post now
pub fn clear(id: &str) -> Result<bool, NotifyError>;   // remove the record, wake::clear_internal, arm::cancel(id) always
pub fn list() -> Result<Vec<Record>, NotifyError>;
/// The internal wake fired (ore::wake routes it): post or suppress, remove a once record.
pub(crate) fn due(fire: Fire);
/// The person acted (Android: the receiver or the activity, through lattice; Linux: ActionInvoked): a fire into ore::wake's queue.
pub fn tapped(id: &str, action: Option<&str>);
pub(crate) fn on_lifecycle(lifecycle: &Lifecycle);   // FOREGROUND: DidForeground true, WillBackground false
#[doc(hidden)] pub fn close();
pub struct Session { .. }   // new, set_record_only, is_record_only, requested() -> Vec<Notification>, set, clear, list
```

The permission flow in `set`: `permission::state(Notify)`: `Granted` ->
go on; `Denied` -> `NotAllowed`; `Prompt` -> `permission::request(Notify,
answer)` and go on in the answer (`Granted` -> store and arm, else
`NotAllowed`); a request that cannot be made (no activity) answers by the
state (`Denied` -> `NotAllowed`). Kind alarm with `permission::state(Alarm)
!= Granted`: stored and armed degraded at once (`stored` runs), then
`permission::request(Alarm, ..)`; the answer re-reads the record by id (the
latest set wins; a clear meanwhile answers `Failed`), re-arms the internal
wake with `alarm_clock = true` on a grant and responds with the record as
it is then. The internal wake's `exact` asks for exact-wake through
`wake::set`'s own flow, one screen per answer: while the alarm permission
is asked for, the wake is armed without asking (`set_internal(wake,
ask_exact: false)`), and the grant's re-arm asks (`ask_exact: true`).
`presented_kind` is read at `due` time too: what the
builder sets (`fullScreenIntent`, `CATEGORY_ALARM`) follows the grants then.

Arm trait, private: `fn post(n: &Notification, kind: Kind) -> Result<(),
String>`, `fn cancel(id: &str)`, `fn schedules_itself() -> bool` (false
everywhere in this plan) in `android.rs` and `linux.rs`; a stub module for
`windows`, `macos`, `ios` answering `Err(Unavailable)` (one-liners).
`probe()`: Android `Available`; Linux and the BSDs `Unknown` (`linux::start`
settles it); else `Unavailable`.

`availability.rs`: `Facility::Notify` ("notify") in the enum, `ALL`, `name`,
`probe_once`. `permission.rs`: `Permission::Notify` ("notify") and
`Permission::Alarm` ("alarm") in the enum and `ALL`; `has_asked_bit`: Notify
yes (Android 13+ only, read at run time: `SolidRTContext.notifyIsRuntimePermission`),
Alarm no; the Android `name`: `android.permission.POST_NOTIFICATIONS`,
`android.permission.USE_FULL_SCREEN_INTENT`; `android::probe` branches:
Notify below 33 -> `SolidRTContext.notifyEnabled(context)`, Alarm ->
`SolidRTContext.notifyCanUseFullScreen(context)`; `android::request`:
Alarm -> `request_settings(Permission::Alarm,
"notifyRequestFullScreen")` (the `request_exact_wake` body generalized over
the permission and the helper name); the apple arm: both `Denied`;
`consent_store`: both `Denied`; `unix_state`: Notify `Granted`, Alarm
`Denied`. `platform.rs`: `crate::notify::on_lifecycle(&lifecycle)` under
its own `catch_unwind` beside haptics and permission.

Tests (`ore/src/tests/notify.rs`): `validate_holds_the_contract` (every
rule, the prefix included), `presented_kind_degrades_without_either_grant`,
`a_set_with_the_same_id_replaces`, `the_file_round_trips` and
`a_broken_file_is_an_error_not_a_panic`,
`a_record_only_session_posts_nothing_logs_the_request_and_answers_kind_as_asked`,
`tapped_pushes_a_prefixed_fire_into_the_wake_queue` (a wake schedule in a
temp dir, `tapped("reminder", Some("snooze"))`, `wake::take_pending()` holds
`Fire { id: "notify:reminder", data: "snooze" }`; `facts_lock` held).
`availability.rs`/`permission.rs` name lists gain `"notify"`, and
`"notify"`, `"alarm"`.

### 3. ore::notify Linux arm (`notify/linux.rs`)

`static THREAD: OnceLock<Sender<Command>>`; `start()` at the first post or
the first availability read (`probe` returns `Unknown` and kicks it like
`portal::settle_from_portal`; not under `cfg(test)`): the thread
`ore-notify` builds a current-thread runtime, connects
(`zbus::Connection::session()`, `DEADLINE = 5 s` like the portal's), builds
the proxy (`#[zbus::proxy(interface = "org.freedesktop.Notifications",
default_service = "org.freedesktop.Notifications", default_path =
"/org/freedesktop/Notifications")]`), settles `Facility::Notify`
(`Available`, or `Unavailable` with one info line and the thread ending;
every later post answers `Unavailable`), then selects over the command
channel and the two signal streams. `Post` calls `Notify(app_name = "",
replaces_id = map[id] or 0, app_icon = "", summary = title, body, actions,
hints, expire_timeout = -1 for the alarm kind else 0)` and stores the
id; `Close` calls `CloseNotification`. `ActionInvoked(server_id, key)`
-> `super::tapped(id, key == "default" ? None : Some(key))`;
`NotificationClosed` drops the map entry. Constants: `ACTION_DEFAULT =
"default"`, `URGENCY_CRITICAL: u8 = 2`, `ALARM_SOUND_NAME =
"alarm-clock-elapsed"`, `NO_EXPIRY: i32 = -1`, `SERVER_EXPIRY: i32 = 0`,
each with its comment. No test beyond compile (a bus is not a unit test).

### 4. Java (`SolidRTNotify`, `SolidRTContext`, `SolidRTActivity`, `SolidRTWindowless`, manifests)

`SolidRTNotify.java` (package-private statics, Context first):

```java
static final String ACTION_NOTIFY = "com.solidrt.app.NOTIFY";       // the tap and action intents
private static final String NOTIFY_URI_SCHEME = "solidrt-notify";
private static final String CHANNEL_PREFIX = "solidrt.";             // <prefix><kind>.<sound>
static final String EXTRA_ID = "id", EXTRA_ACTION = "action", EXTRA_FULL_SCREEN = "full-screen";
// ore's Kind and Sound numbers (notify/store.rs), and what post() returns.
private static final int KIND_NOTIFICATION = 0, KIND_ALARM = 1;
private static final int SOUND_DEFAULT = 0, SOUND_ALARM = 1, SOUND_NONE = 2;
static final int POSTED = 0, NOT_ALLOWED = 1, FAILED = 2;
static boolean enabled(Context c)                        // NotificationManagerCompat-free: NotificationManager.areNotificationsEnabled()
static boolean isRuntimePermission()                     // SDK >= TIRAMISU
static boolean canUseFullScreen(Context c)               // SDK >= UPSIDE_DOWN_CAKE: canUseFullScreenIntent(); >= Q: checkSelfPermission(USE_FULL_SCREEN_INTENT); else true
static boolean requestFullScreen(Activity a)             // SDK >= UPSIDE_DOWN_CAKE: startActivity(Settings.ACTION_MANAGE_APP_USE_FULL_SCREEN_INTENT, package: URI); else false (nothing to ask)
static int post(Context c, String id, String title, String body, int sound, int kind, boolean fullScreen, String[] actionIds, String[] actionLabels, boolean[] actionOpens)
static void cancel(Context c, String id)                 // NotificationManager.cancel(id, 0)
static Intent showIntent(Context c, String id)           // the activity intent of the body tap (for setAlarmClock's AlarmClockInfo)
private static String channel(Context c, int kind, int sound)   // creates on first use: importance, sound URI (RingtoneManager TYPE_NOTIFICATION / TYPE_ALARM, null for none), AudioAttributes USAGE_ALARM for the alarm kind
private static PendingIntent tapIntent(Context c, String id, String action, boolean opens, boolean fullScreen)
    // opens: getActivity(c, requestCode("notify:" + id + (action == null ? "" : "#" + action)), activityIntent(..), FLAG_UPDATE_CURRENT | FLAG_IMMUTABLE)
    // else: getBroadcast(.., new Intent(ACTION_NOTIFY).setClass(c, SolidRTWakeReceiver.class).setData(Uri.fromParts(NOTIFY_URI_SCHEME, id, action)).putExtra(EXTRA_ID, id).putExtra(EXTRA_ACTION, action), ..)
private static Intent activityIntent(Context c, String id, String action, boolean fullScreen)
    // new Intent(ACTION_NOTIFY).setClass(c, MainActivity (c.getPackageManager().getLaunchIntentForPackage's component)).setData(uri).putExtra(EXTRA_ID, id).putExtra(EXTRA_ACTION, action).putExtra(EXTRA_FULL_SCREEN, fullScreen).addFlags(FLAG_ACTIVITY_NEW_TASK)
```

`post` builds a `Notification.Builder(c, channel)`: small icon the app's
launcher icon (`c.getApplicationInfo().icon`), title, body,
`setContentIntent(tapIntent(id, null, true, false))`, `setAutoCancel(true)`,
one `addAction(0, label, tapIntent(id, actionId, opens, false))` per action,
and for `fullScreen`: `setCategory(CATEGORY_ALARM)`,
`setFullScreenIntent(tapIntent(id, null, true, true), true)`; a
`SecurityException` (notifications off) answers `NOT_ALLOWED`, anything
else `FAILED` (logged). `requestCode` is `SolidRTContext.requestCode`, made
package-private.

`SolidRTContext`: `public static` one-line forwards `notifyEnabled`,
`notifyIsRuntimePermission`, `notifyCanUseFullScreen`,
`notifyRequestFullScreen`, `notifyPost`, `notifyCancel`; `wakeSet` gains
`boolean alarmClock` and the `setAlarmClock` branch (step 1), with
`SolidRTNotify.showIntent(context, id.substring(WAKE_PREFIX.length()))`
when the id has ore's prefix (`WAKE_PREFIX` a constant here with a comment
naming `ore/src/notify.rs`).

`SolidRTActivity`: `onCreate` reads a NOTIFY intent (not on a restore:
`savedInstanceState == null`) into `launchWake` (reason and the three
extras as strings) and clears the action and extras from the intent;
`getArguments` adds `--wake <reason>` and one `--wake-data k=v` per extra;
`EXTRA_FULL_SCREEN` true calls `setShowWhenLocked(true)` and
`setTurnScreenOn(true)` (API 27+, minSdk is 26: `FLAG_SHOW_WHEN_LOCKED |
FLAG_TURN_SCREEN_ON` window flags on 26). `onNewIntent` with the NOTIFY
action calls `SolidRTWindowless.deliver(getApplicationContext(), intent)`
(and the lock flags when `full-screen`), and keeps the drop-file path for
a VIEW intent.

`SolidRTWindowless.run`: the refusal redelivers for `ACTION_NOTIFY` too.

Manifest (`src/main`): the `SolidRTWakeReceiver` intent-filter gains
`<action android:name="com.solidrt.app.NOTIFY" />`, with the comment
extended. The player overlay adds `POST_NOTIFICATIONS` and
`USE_FULL_SCREEN_INTENT`. The runner declares none (the pack patches).

### 5. ore::notify Android arm (`notify/android.rs`)

`post` -> `with_context("notification post", ..)` calling `notifyPost`
(the actions as three parallel Java arrays through `java_strings`'s
inverse, a small `java_string_array` helper added to `android.rs` if none
exists); `POSTED` -> Ok, `NOT_ALLOWED` -> `Err(NotifyError::NotAllowed)`
(the one arm error with a name: `post` returns `Result<(), NotifyError>`),
`FAILED` -> `Failed`. `cancel` -> `notifyCancel`, a failure logged.
Nothing else: the taps arrive through the receiver and the activity, not
through this arm.

### 6. lattice (`wake.rs`, `entry.rs`, `lib.rs`, `storage.rs`, `manifest.rs`, tests)

- `wake.rs`: `pub(crate) const NOTIFY_REASON: &str = "notify"`,
  `pub(crate) const ACTION_NOTIFY: &str = "com.solidrt.app.NOTIFY"`;
  `check_reason` refuses `NOTIFY_REASON` too (the message names both);
  `Trigger::Notify { id: String, action: Option<String> }` from
  `ACTION_NOTIFY` (an empty or missing `id` is `Drain`); `wake_from_trigger`:
  `Notify` -> `ore::notify::tapped(&id, action.as_deref())` then
  `scheduled_waiting()` (never None here). `emit_fires`/`fire_event`: a fire
  whose id has `ore::notify::WAKE_PREFIX` builds `{ reason: "notify", id:
  <without the prefix>, action: <data, null when empty> }`; `fires_only`
  wakes keep their reason `schedule` (only the events differ). The
  Android-only cfg leaves `wake_from_trigger` and `scheduled_waiting`.
- `entry.rs`: `launch_arg` parses `--wake <reason>` and `--wake-data k=v`
  into `Launch.wake: Option<(String, Vec<(String, String)>)>` (the same
  spelling as `WindowlessFlags`, its `take` reused for the two flags).
- `lib.rs`: `Launch` gains `wake`; `start_with` after
  `wake::set_gui_background(..)`: `if let Some((reason, data)) = launch.wake
  { if let Some(w) = wake::wake_from_trigger(reason, data) { wake::deliver(w); } }`
  (a comment: the GUI host holds the lease and registered its entry, so the
  wake runs the background entry and reaches the window's engine once it is
  ready). `nativeDeliver` and `android_windowless` call
  `ore::notify::open_quiet(dir)` before `ore::wake::open_quiet(dir)`.
  `stepped_engine` adds `flux::notify::set_record_only(ctx)`.
- `storage.rs`: `enter` opens `ore::notify::open(&dir)` before
  `ore::wake::open(&dir)` (warn on Err, keep going).
- `manifest.rs`: `DECLARED_CAPABILITIES` gains `"notify"`, `"alarm"`.
- Tests: `lattice/src/tests/wake.rs`:
  `classify_reads_the_notify_action_into_a_tap`,
  `check_reason_refuses_notify_too`,
  `a_prefixed_fire_is_emitted_as_the_notify_event` (a flux engine,
  `emit_fires` with `Fire { id: "notify:reminder", data: "snooze" }`, the
  listener records `{ reason, id, action }`; and `data: ""` gives `action:
  null`); `tests/windowless.rs`: `a_tap_reaches_the_background_entry_as_a_notify_wake`
  (a run with `Wake::scheduled(vec![prefixed fire])`, the entry `exit()`s on
  `wake.action !== undefined`).

### 7. flux:notify (`flux/src/ore_plugins/notify.rs`, registration, types, docs)

Marshalling only over `ore::notify::Session`: `NotifyState(Arc<Session>)`,
`store_state`, `session(ctx)`, `set_record_only(ctx)` (also
`availability::set_override(ctx, Facility::Notify, Available)`). Exports
`notify(id, options)`, `cancelNotification(id)`, `notifications()`, each a
`Promised`; `notify` holds the engine `in_flight("notify")` until `stored`
runs (the wake shape: a set waiting on a permission answer resolves later
without a hold). `usable_session` refuses an excluded `notify`
(`NotSupportedError`); `notification_of` validates as the contract says
and sets `ask_alarm: false` on the `Notification` when the project
excludes `alarm` or `exact-wake`: ore then never asks for either and
presents the alarm as a notification (as the record then says), still on
the alarm channel with the alarm sound. Errors:
`Unavailable` -> `NotSupportedError`, `NotAllowed` -> `NotAllowedError`
(`named_error`), `Invalid` -> `TypeError`, the rest plain `Error`. A record
marshals frozen: `{ id, title, body, at?, every?, sound, actions: [{ id,
label, opens }], kind, quiet }` (the actions array and its objects frozen
too). Registration: `plugins/mod.rs` resolver and loader (`"flux:notify"`),
`store_state`; `ore_plugins/mod.rs`; `lib.rs` `pub use ore_plugins::notify`.
Not in `BASE_CAPABILITIES` (a platform facility, reported by availability).

`packages/flux-types/modules/notify.d.ts`:

```ts
declare module "flux:notify" {
  export type NotificationSound = "default" | "alarm" | "none"
  export type NotificationKind = "notification" | "alarm"
  export type NotificationAction = { id: string; label: string; opens?: boolean }
  export type NotificationOptions = { title: string; body?: string; at?: number; every?: number; sound?: NotificationSound; actions?: NotificationAction[]; kind?: NotificationKind; quiet?: boolean }
  export type Notification = { id: string; title: string; body: string; at?: number; every?: number; sound: NotificationSound; actions: Required<NotificationAction>[]; kind: NotificationKind; quiet: boolean }
  export function notify(id: string, options: NotificationOptions): Promise<Notification>
  export function cancelNotification(id: string): Promise<boolean>
  export function notifications(): Promise<Notification[]>
}
```

with the contract in doc comments (replace, `at`, `every`, the sound
vocabulary, the actions and `opens`, the kind and its degradation, `quiet`
and where it works, the permissions and the `NotAllowedError`, the
`notify` wake event, the desktop meaning). `events.d.ts`: `export type
NotifyWake = { reason: "notify"; id: string; action: string | null; at?:
undefined }`, `action?: undefined` on `ScheduleWake` and `TriggerWake`,
`Wake = ScheduleWake | NotifyWake | TriggerWake`, the narrowing note
(`action !== undefined`), `"notify"` in the reserved reasons;
`AvailabilityMap.notify`, `PermissionMap.notify` and `.alarm`.
`index.d.ts`: the reference line; the `Flux.availability` and
`Flux.permission` doc lists. `docs/runtime/index.md`: a `flux:notify` row
in the modules table, `notify` in the availability names, `notify` and
`alarm` in the permission names, and a "Notifications" section after
"Scheduled wakes" (ASD-STE100: what a notification is, `at` and `every`,
a tap and an action, the alarm kind and the two permissions, the
desktops).

Tests (`flux/tests/notify.test.ts`, the record-only session): `notify`
resolves with the frozen record, `kind` as asked, defaults filled (`body`
"", `sound` "default", `actions` [], `quiet` false); a second set replaces;
`notifications()` lists in first-set order; `cancelNotification` true then
false; validation: a non-string or empty id, an empty title, a non-finite
or negative `at`, `every` without `at` or not above zero, four actions,
two actions with one id, an unknown `sound` or `kind`, a non-boolean
`quiet`, each with its named error; the reserved prefix in the id throws;
`Flux.availability("notify")` is `"available"`, `Flux.permission("notify")`
and `("alarm")` read one of the three states. `wake.test.ts`:
`scheduleWake("notify:x", ..)` throws a `TypeError`. `availability.test.ts`
and `permissions.test.ts` get the names. `bun run sol check`;
`cargo test -p flux --lib --features gui` and `--features test` stay green.

### 8. The pack and the project (`uses.ts`, `pack/main.ts`, docs, scaffold, tests)

`USES` gains `"notify"`, `"alarm"`; `DEFAULT_OFF = ["exact-wake", "alarm"]`
(the comment: `USE_FULL_SCREEN_INTENT` is granted by default to alarm and
call apps only on Android 14, and Play reviews it). `ANDROID_DECLARATIONS`:
`notify: "android.permission.POST_NOTIFICATIONS"`, `alarm:
"android.permission.USE_FULL_SCREEN_INTENT"`. `pack/docs.md`: two rows (iOS
column: `notify` -> the `UNUserNotificationCenter` authorization at run
time, no key; `alarm` -> the AlarmKit entitlement, later; the desktops
nothing) and the default-off sentence extended ("an alarm clock sets
`exact-wake` and `alarm` to true"). Scaffold `package.json`: `"notify": true,
"alarm": false`. `project-uses.test.ts`: `DEFAULT_OFF` is `["exact-wake",
"alarm"]`, the default lists and `ALL_OFF` gain the names, the sorted
manifest entry.

### 9. okf

This file replaces the backlog item (moved). `okf/design/platform-layering.md`
"Local notifications" row: "notify and alarm permissions, the wake
receiver's NOTIFY action (okf/plans/notify.md)". One backlog line in
`okf/ideas.md` or a small item: a custom notification sound file (decision
4). `bun scripts/build-okf-index.ts` regenerates the index. Findings go to
`## Findings` here during the work.

## Tests

Rust, ore (`cargo test -p ore`): step 1's wake tests, step 2's notify
tests, the names in `availability.rs` and `permission.rs`.

Rust, lattice (`cargo test -p lattice`): step 6's tests.

flux (`bun run sol test`, `flux/tests/notify.test.ts` and the touched
tests), `bun run sol check`, `cargo test -p flux --lib --features gui`,
`cargo test -p flux --lib --features test`.

CLI (`packages/cli/tests/project-uses.test.ts`): step 8.

## Device verification left to the maintainer

- A packed app (`notify: true`) calls `notify("hello", { title })` on
  Android 13+: the runtime prompt shows once, the notification posts; a
  denial makes the call reject with `NotAllowedError` and
  `Flux.permission("notify")` read `denied`.
- A notification with an action and the app force-stopped: a body tap
  starts the window and the entry gets `{ reason: "notify", id, action:
  null }` after its top level; an action tap runs the background entry
  with `action: "<id>"` and no window; an action with `opens: true` starts
  the window with that action.
- The same with the window in front (`onNewIntent`) and with the window
  in the background: the window's JS gets the `notify` event, the
  background entry runs beside it.
- A notification set two minutes out shows at that time with the app
  killed (the internal wake through `SolidRTWakeReceiver`, no JS run:
  `Handled` in the log); a repeating one shows again; after `adb reboot`
  a missed one shows once at boot and the next is armed.
- `kind: "alarm"` with `exact-wake: true`, `alarm: true` and both
  settings switches on, on an Android 14 with the screen locked: the
  status bar shows the alarm icon ahead of time, the window appears over
  the lock screen at the time with the alarm sound through silent mode,
  the `notify` event has `action: null`, and `cancelNotification` stops
  the sound. Without the full-screen switch the record says `kind:
  "notification"` and a heads-up notification shows instead.
- A second `notify` with the same id updates the shown notification in
  place; `cancelNotification` takes it down.
- Desktop (Linux, a session with a notification server): a notification
  with an action shows; the action reaches the running window as the
  `notify` event; a `--windowless` run whose entry listens for `wake` gets
  it; `Flux.availability("notify")` reads `available` there and
  `unavailable` on a server session.
- The tablet (Android 12) and the phone: the channel sounds (`"default"`,
  `"alarm"`, `"none"`) and `quiet: true` with the window in front.

## Findings

Taken during the work, where the code asks more than the steps say.

The Desktop Notifications Specification's `expire_timeout`: `-1` leaves the
expiry to the server's settings, `0` means the notification never expires
(stays until dismissed), any other value is milliseconds. So "stays until
dismissed" is `0`, not `-1`.

A notification server is often D-Bus activatable: a session bus connection
succeeds without one running, and only a method call on
`org.freedesktop.Notifications` (`GetServerInformation`) starts it or
reveals that none exists. That call, not the connection, is the
availability check.

`SolidRTReceiver.onReceive` hands one intent to native twice when no host
takes it: `SolidRTWindowless.deliver` (`nativeDeliver`) and then `run`
(`android_windowless`) both classify the same trigger. Recording a trigger
there must therefore be idempotent: `ore::wake::fired` and `rearm` are, a
pushed tap is not, so the windowless run only drains for a tap
(`android::wake_for_run`).

`ore::wake::push_fire` runs the schedule's sink synchronously, and the sink
(`wake::scheduled_fired`) takes the pending queue and delivers it; a caller
that pushes a tap and then drains (`wake_from_trigger`) usually finds the
queue empty and answers None, which is a delivered tap, not a lost one.

`SDLActivity.onCreate` forwards the launch intent's data path as a drop
file, so an activity intent that carries a data URI for PendingIntent
identity (a notification's tap) must have it cleared before
`super.onCreate`, as the VIEW link is.

- **`am force-stop` removes the app's alarms.** Android puts a force-stopped
  package in the stopped state and AlarmManager drops its alarms (`dumpsys
  alarm` logs the `[remove]` from uid 1000), so a timed notification set
  before a force-stop never fires. A kill that keeps the package out of the
  stopped state (`am kill` after HOME, a swipe from recents, the OS reclaiming
  memory) keeps the alarm; it fired on time into a fresh process on Android
  12, which posted the notification from the receiver.

- **A tap queued while the dev player was closed reaches its first engine
  only.** The player starts its default app, replays the pending wakes into
  that engine (`replay_pending`), then reloads into the served app, which
  never sees them. A packed app has one engine and gets the replay. The dev
  loop for queued wakes is okf/backlog/background-entry-dev-loop.md's.
