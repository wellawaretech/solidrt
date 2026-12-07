---
title: Alarms: wake the app at a time
description: "ore::alarm (a pure schedule core with a file, an Android arm over AlarmManager, a desktop timer arm), one pending-fires queue every host drains, a generalized wake with fires, the Android intent mapping (ALARM, BOOT_COMPLETED, exact-permission change) on a second non-exported receiver, flux:alarm, exact alarms through ore::permission, and the pack's uses patching extended with alarm and exact-alarm."
created: 2026-12-07
---

# Alarms: wake the app at a time

Plan for okf/backlog/alarms.md, over okf/plans/windowless-run-mode.md (done 2026-12-07).

## Decisions that need the maintainer (planned with the recommendation; not blocking)

1. **The alarm PendingIntent cannot target `SolidRTReceiver`.** It is declared `android:permission="android.permission.DUMP"`; a broadcast sent from a PendingIntent is permission-checked against its creator (the app), which never holds DUMP. Recommendation (planned): a second receiver `SolidRTAlarmReceiver extends SolidRTReceiver` (no body), `android:exported="false"`, with intent-filters for `com.solidrt.app.ALARM`, `android.intent.action.BOOT_COMPLETED` and `android.app.action.SCHEDULE_EXACT_ALARM_PERMISSION_STATE_CHANGED`. The system delivers to a non-exported receiver (system uid is exempt from the export check); the app's own PendingIntent reaches it because it is the same app. Device verification confirms both.
2. **Missed fires are delivered at the next start on every platform, not only at boot on Android.** The item's desktop paragraph says "list() after a start shows the alarms with at in the past as missed" and nothing fires. Recommendation (planned): one contract: `open()` turns every record with `at <= now` into a pending fire with its original `at` (and advances or removes the record); the first host of the process drains the pending fires into the app as `alarm` events. `missed` on a listed record means "its fire is pending, not yet delivered". Desktop keeps "in-process schedule only": no OS scheduler, nothing fires while the process is down.
3. **Names.** The item mixes `flux:alarm`, `availability("alarm")` and `uses.alarms.exact`. Recommendation (planned): singular everywhere, and flat `uses` names (the `uses` map is flat; a nested `alarms.exact` would change `resolveUses`, the manifest's `uses` array and `excluded_capabilities`): facility `alarm`, module `flux:alarm`, `uses` names `alarm` and `exact-alarm`, permission `exact-alarm` (the same string as the use, like `haptics`, so `capability_excluded` works unchanged for `Flux.permission`).
4. **`exact-alarm` is the first `uses` name that is off by default.** Every `uses` name is on by default; `SCHEDULE_EXACT_ALARM` needs a Play policy justification and is denied by default on Android 13+ for apps targeting 33, so defaulting it on would put a permission into every APK. Recommendation (planned): `DEFAULT_OFF: Use[] = ["exact-alarm"]` in `uses.ts`, with the rule stated in the comment and in pack/docs.md.
5. **Module exports.** The item shows `import { alarms } from "flux:alarm"; alarms.set(...)`. Every flux module exports free functions (`openLink`, `feedback`). Recommendation (planned): `setAlarm`, `clearAlarm`, `listAlarms`.
6. **A boot or permission-change wake with no pending fire runs no JS.** Recommendation (planned): `Delivery::Handled` ends the broadcast at once; a cold start of the app's engine at every boot for nothing is the thing to avoid. An app that wants "boot" as a wake is a later item.

## Review findings

What holds:

- The receiver runs the background entry for any broadcast: `SolidRTReceiver.onReceive` calls `SolidRTWindowless.prepare`, then `deliver` (`nativeDeliver` -> `wake::deliver_under_gui`), and `run` (`nativeRun` -> `android_windowless` -> `windowless_host::run`) when no GUI host took it. The wake's `reason` is the intent action, `data` the String/Number/Boolean extras as strings (`SolidRTWindowless.extrasOf`).
- The budget is `BROADCAST_RUN_BUDGET_MS = 9000` counted from `onReceive`, what is left at the run thread's start is passed as `deadline_ms`; `windowless_host::run` subtracts its wait for the lease.
- `wake` reaches the background engine sticky (`wake::emit(&exec, &run.wake, true)` before `eval_module_or`; the `wake` listeners are cleared once the top level ran) and the window's JS plain (`deliver_under_gui` -> `emit(exec, wake, false)`, or queued in `GuiState.pending` and replayed at the next engine build, lattice/src/lib.rs:1577).
- The desktop `--windowless` run holds while the engine has work: a standing listener on any event other than `wake` (the host clears only `wake`), a timer, or in-flight work. "Fires while the run is held open" is therefore an entry that subscribes to `alarm` after its top level or holds a timer.
- Availability is one table (`ore/src/availability.rs`: `Facility`, `of`, `set`, `probe_once`), marshalled by `flux/src/ore_plugins/availability.rs`, which answers `Unavailable` for a facility whose name the project excluded (`capability_excluded(ctx, facility.name())`).
- The pack already patches permissions: `packages/cli/src/pack/main.ts` maps `resolveUses(config)` through `ANDROID_DECLARATIONS: Record<Use, string>` and `addUsesPermissions` (packages/cli/src/pack/android/strings.ts:258) splices `<uses-permission>` elements before `<application>`. Adding a `uses` name is: `USES` in `packages/cli/src/lib/uses.ts`, `ANDROID_DECLARATIONS`, `DECLARED_CAPABILITIES` in lattice/src/manifest.rs, the scaffold's package.json, pack/docs.md's table, and `packages/cli/tests/project-uses.test.ts`.

Where the item is wrong or stale:

- **"PendingIntent for SolidRTReceiver"**: refused by the receiver's DUMP permission (decision 1).
- **"JSON next to ore.permissions"**: `ore.permissions` is an Android `SharedPreferences` file written by `SolidRTContext.notePermissionAsked`, not a file ore writes; there is no desktop counterpart. ore has no file-backed per-app state today and no serde dependency. The schedule file needs a directory a host hands in: `lattice::storage::pref_dir(app)` (`ore::folders::pref_dir("SolidRT", app)`, which on Android is `getFilesDir()/`, a sibling of `shared_prefs/`).
- **"The receiver already runs the background entry for any broadcast; the Android entry maps the action"**: true, but `nativeDeliver` runs before anything published the Android context (`publish_raw` happens in `nativeRun`), so an alarm acknowledged while the GUI host runs could not reach ore's file. `nativeDeliver` must take the context and the helper class too.
- **"A fire reuses the receiver's budget"**: also its refusal policy. `SolidRTWindowless.run` refuses a broadcast while a run goes, and AlarmManager does not retry: an alarm firing during another run would be lost. The windowless plan's own comment says alarms take their own receiver and policy. Planned: the fire is acknowledged into ore's pending queue before the run decision, and a refused alarm broadcast re-posts a drain intent two seconds out (`SolidRTContext.alarmRedeliver`).
- **"A fire that was missed while off is delivered once at boot"**: the boot receiver run is one run with one sticky wake; several missed fires cannot ride one sticky event. Planned: `alarm` events are emitted plain, one per fire, right after the entry's top level has run (the same point where the `wake` listeners are dropped), so a boot run with N missed fires delivers N `alarm` events to top-level subscribers.
- **"An app with no background entry ... else the fire is logged and dropped"**: not needed. The fire stays pending in the file and the next host (the window's next start, the next wake) drains it. On Android the re-arm and persistence happen in `nativeDeliver` before the "no background entry" exit, so a windowless process with no entry still re-arms repeats.
- **`exact: true` "asks through ore::permission"**: `ore::permission::request` on Android goes through `SDL_RequestAndroidPermission`, which only knows runtime permissions. `SCHEDULE_EXACT_ALARM` is a special app-op: read with `AlarmManager.canScheduleExactAlarms()` (API 31+; always allowed below), asked by starting `Settings.ACTION_REQUEST_SCHEDULE_EXACT_ALARM`, answered when the app returns to the foreground. The permission facility needs a second Android request path and a deferred answer (planned below); its states are `Granted` or `Denied`, never `Prompt`.
- **`Wake.data` is `Record<string, string>`** (an intent's extras); the item's `wake` for an alarm `{ reason: "alarm", data }` with `data` the alarm's string does not fit. Planned: `wake.data` stays a string map, `{ id, at, data }` as strings for an alarm wake; the typed payload is the `alarm` event.
- **The Wake test verb** (`sol:test` `wake(reason, data)`, lattice/src/plugins/test.rs:229) and the dev server's `wake` command (lattice/src/go/connection.rs:1164) build a `Wake` directly; both change with the Wake shape.
- The design doc's test-set row says "receiver": right, but it is a second receiver (decision 1).

Open points the item left, taken below: who owns the file and its path (ore, dir from the host); request code derivation; what `wake.data` holds for an alarm; the refusal policy; the exact-permission request path; whether boot runs JS with nothing to deliver; where the desktop fire enters the hosts (a sink, not alloy's event path: alloy must not name alarms).

## Scope widened

- **One pending-fires queue in ore** (`Schedule.pending`, persisted). Every delivery path (an Android alarm intent, a boot, a redelivery, a desktop timer fire, a host start) pushes into it or drains it. This replaces three ad hoc paths the item implied (deliver, log-and-drop, boot-missed) with one, and it is what makes "no fire is lost" cheap.
- **`Wake` carries fires**: `Wake { reason, data, fires: Vec<ore::alarm::Fire> }`. `wake::emit` emits `wake` and one `alarm` per fire. One deliverer, `wake::deliver(wake) -> Delivery`, serves the Android receiver, the desktop sink, the dev server command and the test verb; it also reaches a desktop `--windowless` run's own engine (new `Delivery::Windowless`), so a fire during a held-open run lands.
- **A generalized intent mapping** in lattice (`wake::Trigger`, `classify`): the action decides what ore is told and what wake runs. Boot and the exact-permission change are two more rows of the same table, not special cases in Java.
- **A second receiver** for the OS's own broadcasts (decision 1), sharing `SolidRTReceiver`'s body.
- **`uses` gains a default-off rule** (decision 4) rather than a one-off flag.
- **ore grows `serde`/`serde_json`** (exact pins, workspace versions) for the schedule file; hand-rolled JSON is the shortcut avoided.
- **`ore::permission` gains a deferred Android answer** (a request answered on the next foreground probe) because the exact-alarm grant lives in Settings; it is the general shape for every settings-screen permission to come (notifications, full-screen intents).

## iOS: how the contract maps (no code in this plan)

An iOS arm later implements the same `ore::alarm` functions over BGTaskScheduler: `set` submits a `BGAppRefreshTaskRequest` with `earliestBeginDate = at`; the OS picks the time, so the arm records `armed_exact = false` for every record (the record's `exact` the app reads is what it got, never a promise), and `ore::permission::state(ExactAlarm)` answers `Denied` there, so `setAlarm({ exact: true })` resolves with `exact: false` exactly as on an Android without the grant. A fire arrives in the app's own process (the GUI host or a launched-in-background process), so the arm calls the same `fired(id, at)` and the host drains `take_pending()` into the background engine beside the GUI host. `list()`'s `missed` keeps its meaning (a pending fire with its original `at`); `open()` at launch detects what the OS never ran. `availability("alarm")` reads `Available` (the OS schedules, at a time of its choice); the record's `exact` and the permission state carry the "inexact only" fact. Nothing in the record, the events or the file format is Android-shaped: `at` is epoch ms, `data` a string, `every` ms, the request code is derived, not stored.

## Decisions taken

- The schedule file: `<pref_dir>/alarms.json` (lattice `storage::pref_dir(app_id)`), opened by the host (`ore::alarm::open(&dir)`) in `storage::enter`, before any JS, on every host path (GUI, windowless, test, render). Format: `{ "records": [{ "id", "at", "every", "data", "exact" }], "pending": [{ "id", "at", "data" }] }`, serde, rewritten whole on every change (tens of records at most).
- Request code: `fn request_code(id: &str) -> i32` = FNV-1a 32-bit of the id's UTF-8 bytes, reinterpreted as i32. The intent also carries `data = "solidrt-alarm:<id>"` so two ids with one code still make distinct PendingIntents (`Intent.filterEquals` compares the data URI); `clear` rebuilds the same intent and cancels it.
- Repeats: `next_at(at, every, now) = at + every * k`, the smallest `k >= 1` with `at + every * k > now`: from the previous `at`, never from the run time, phase kept, skipped periods not replayed (the missed fire itself is delivered once with its original `at`).
- Missed: at `open()`, and at every `fired`, a record with `at <= now` is missed; `pending.push(Fire { id, at, data })`, then advance or remove.
- Exact: the record stores `exact` as requested; `armed_exact` is what the arm got (Android: `setExactAndAllowWhileIdle` without a `SecurityException`, API < 31 always; desktop: always true since a timer is exact; others false). `set` on Android with `exact` requested and the permission not `Granted` first calls `permission::request(ExactAlarm, ..)` and arms in the answer. The record the app reads (`set`, `list`) has `exact = armed_exact`.
- Desktop arm: one thread `ore-alarm` parked on a `Condvar` until the earliest `at` (re-woken on `set`/`clear`); when due it runs `fired(id, at)` for every due record and calls the sink once. No OS scheduler registration.
- Availability: `Facility::Alarm` ("alarm"): `Available` on Android and the desktops (with the documented desktop meaning), `Unavailable` where no arm exists (iOS until its arm lands).
- The `alarm` event payload: `{ id: string, at: number, data: string }`; `wake.data` for an alarm wake: `{ id, at: "<ms>", data }` as strings; `reason` `"alarm"` (also for a redelivery and a boot drain, since what the entry handles is the fires; `wake.data` then carries the first fire).
- The background engine gets `wake` sticky as today, then, once the top level ran, one plain `alarm` per fire, then `wake` and `alarm` listeners are cleared. The GUI engine gets both plain at once (queued in `pending` between engines). A `--windowless` run's engine gets a mid-run fire plain.
- One windowless run at a time stays; a refused alarm broadcast re-posts a drain intent (`REDELIVER_MS = 2000`).

## Files

Create:
- `ore/src/alarm.rs` (the contract, the process schedule, `Session`, the sink)
- `ore/src/alarm/schedule.rs` (pure core: records, pending, `next_at`, missed, serde (de)serialization)
- `ore/src/alarm/android.rs` (JNI to `SolidRTContext.alarm*`)
- `ore/src/alarm/desktop.rs` (the timer thread)
- `ore/src/tests/alarm.rs`
- `flux/src/ore_plugins/alarm.rs`
- `flux/tests/alarm.test.ts`
- `packages/flux-types/modules/alarm.d.ts`
- `lattice/android/app/src/main/java/com/solidrt/app/SolidRTAlarmReceiver.java`

Change:
- `ore/Cargo.toml` (serde, serde_json, exact pins as the workspace), `ore/src/lib.rs` (`pub mod alarm`), `ore/src/availability.rs` (`Facility::Alarm`), `ore/src/permission.rs` (`Permission::ExactAlarm`, deferred Android answer), `ore/src/tests/availability.rs`, `ore/src/tests/permission.rs`, `ore/src/tests/mod.rs`
- `flux/src/ore_plugins/mod.rs`, `flux/src/plugins/mod.rs` (resolver, loader, `store_state`), `flux/src/lib.rs` (`pub use ore_plugins::alarm`), `flux/tests/availability.test.ts`, `flux/tests/permissions.test.ts`
- `lattice/src/wake.rs`, `lattice/src/windowless_host.rs`, `lattice/src/entry.rs`, `lattice/src/lib.rs` (JNI exports, `prelude`, `stepped_engine`), `lattice/src/storage.rs` (`enter` opens the schedule), `lattice/src/manifest.rs` (`DECLARED_CAPABILITIES`), `lattice/src/plugins/test.rs`, `lattice/src/go/connection.rs`, `lattice/src/tests/wake.rs`, `lattice/src/tests/windowless.rs`
- `lattice/android/app/src/main/java/com/solidrt/app/SolidRTContext.java`, `SolidRTWindowless.java`, `SolidRTReceiver.java`, `lattice/android/app/src/main/AndroidManifest.xml`
- `packages/cli/src/lib/uses.ts`, `packages/cli/src/pack/main.ts`, `packages/cli/src/pack/docs.md`, `packages/cli/src/init/scaffold/package.json`, `packages/cli/tests/project-uses.test.ts`
- `packages/flux-types/index.d.ts`, `packages/flux-types/lattice/events.d.ts`, `docs/runtime/index.md`
- `okf/design/platform-layering.md` (the alarms row points here), `okf/backlog/alarms.md` -> `okf/plans/alarms.md` (this file)

## Steps (ordered)

### 1. ore::alarm core (`ore/src/alarm/schedule.rs`, `ore/src/alarm.rs`, tests)

`schedule.rs`, no platform, no I/O, no statics:

```rust
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Alarm { pub id: String, pub at: i64, pub every: Option<i64>, pub data: String, pub exact: bool }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fire { pub id: String, pub at: i64, pub data: String }

/// What the app reads back: the alarm, what the arm got, and whether its fire waits.
#[derive(Clone, Debug, PartialEq)]
pub struct Record { pub alarm: Alarm, pub armed_exact: bool, pub missed: bool }

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Schedule { records: Vec<Stored>, pending: Vec<Fire> }
#[derive(Clone, Serialize, Deserialize)]
struct Stored { alarm: Alarm, armed_exact: bool }

impl Schedule {
  pub(crate) fn decode(json: &str) -> Result<Schedule, String>;
  pub(crate) fn encode(&self) -> String;
  /// Replace or insert; returns the slot's previous record (to cancel on the platform).
  pub(crate) fn set(&mut self, alarm: Alarm, armed_exact: bool) -> Option<Alarm>;
  pub(crate) fn clear(&mut self, id: &str) -> Option<Alarm>;
  pub(crate) fn get(&self, id: &str) -> Option<&Stored>;
  pub(crate) fn records(&self) -> Vec<Record>;      // missed = a pending fire has this id
  /// The OS or the timer says `id` fired at `at` (or every record due at `now`): push the fire, advance or remove. Returns the records to re-arm.
  pub(crate) fn fired(&mut self, id: &str, now: i64) -> Option<Alarm>;
  pub(crate) fn fire_due(&mut self, now: i64) -> Vec<Alarm>;   // desktop and open(): every record with at <= now
  pub(crate) fn next_due(&self) -> Option<i64>;
  pub(crate) fn take_pending(&mut self) -> Vec<Fire>;
}

pub(crate) fn next_at(at: i64, every: i64, now: i64) -> i64;
pub fn request_code(id: &str) -> i32;   // FNV-1a 32
```

`alarm.rs`, the contract (module doc states the platform table, the desktop meaning, and the iOS mapping above):

```rust
pub use schedule::{Alarm, Fire, Record, request_code};

pub enum AlarmError { Unavailable, NotOpen, Invalid(String), Failed(String) }   // Display like LinkError
pub type AlarmResponder = Box<dyn FnOnce(Result<Record, AlarmError>) + Send>;

pub fn availability() -> Availability;            // availability::of(Facility::Alarm)
pub(crate) fn probe() -> Availability;            // Available on android + desktops, Unavailable elsewhere
/// Open (or re-open) the schedule at `dir/alarms.json`: load, detect missed (-> pending), arm every record on the platform, persist. Host concern; idempotent for the same dir.
pub fn open(dir: &Path) -> Result<(), String>;
/// The process schedule's API (the `Session` below forwards to these when not record-only).
pub fn set(alarm: Alarm, respond: AlarmResponder);  // validates (id non-empty, every > 0); exact asks permission on Android, arms in the answer
pub fn clear(id: &str) -> Result<bool, AlarmError>;
pub fn list() -> Result<Vec<Record>, AlarmError>;
/// The OS says `id` fired at `at` (Android intent). Pushes the fire, advances, re-arms, persists.
pub fn fired(id: &str, at: i64);
/// Re-arm every record (boot, the exact permission changed); missed ones become pending first.
pub fn rearm();
pub fn take_pending() -> Vec<Fire>;
pub fn has_pending() -> bool;
/// The desktop arm's signal: fires are pending. Set once per process by the host.
pub fn on_fire(sink: impl Fn() + Send + Sync + 'static);

/// Per-engine session (the link/haptics shape): record-only keeps a private `Schedule` in memory, arms nothing, writes nothing, and answers every set with `armed_exact = alarm.exact`.
pub struct Session { record_only: AtomicBool, private: Mutex<Schedule> }
impl Session { pub fn new() -> Arc<Session>; pub fn set_record_only(&self); pub fn is_record_only(&self) -> bool;
  pub fn set(&self, alarm: Alarm, respond: AlarmResponder); pub fn clear(&self, id: &str) -> Result<bool, AlarmError>; pub fn list(&self) -> Result<Vec<Record>, AlarmError>; }
```

Statics: `static STATE: Mutex<Option<Store>>` with `Store { dir: PathBuf, schedule: Schedule }`, `static SINK: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>`. `persist()` writes `encode()` to a temp file then renames. `now_ms()` = `SystemTime::now()` since epoch (the contract is wall-clock ms; the desktop thread converts the wait to a `Duration`).

Arm trait, private: `fn arm(alarm: &Alarm) -> Result<bool /*armed exact*/, String>` and `fn disarm(alarm: &Alarm)` in `android.rs` and `desktop.rs`; `#[cfg(not(any(target_os = "android", target_os = "ios")))]` picks desktop, `#[cfg(target_os = "ios")]` has a stub module that returns `Err(Unavailable)` (no code beyond the two one-liners; the arm comes with the iOS target).

`desktop.rs`: `static TIMER: OnceLock<Timer>` with `Timer { wake: Condvar, next: Mutex<Option<i64>> }`; `arm` recomputes `next = schedule.next_due()` and notifies; the thread (`std::thread::Builder::new().name("ore-alarm")`) loops: wait until `next` (or park with no next), then `alarm::fire_due_now()` (locks STATE, `fire_due(now)`, re-arms repeats, persists, calls SINK). Constants: none beyond names.

`availability.rs`: `Facility::Alarm` ("alarm") added to the enum, `ALL`, `name`, `probe_once` (`crate::alarm::probe()`).

`permission.rs`: `Permission::ExactAlarm` ("exact-alarm"), `ALL`; Android name `android.permission.SCHEDULE_EXACT_ALARM`; `android::probe` branches: for `ExactAlarm`, `SolidRTContext.alarmCanScheduleExact(context)` -> `Granted`/`Denied` (no asked-bit, no rationale); `android::request` branches: `ExactAlarm` -> `Granted` at once when allowed, else `with_activity` -> `SolidRTContext.alarmRequestExact(activity)` (starts the settings screen) and parks the answer in `static DEFERRED: Mutex<Vec<(Permission, Answer)>>`; `on_lifecycle(DidForeground)` after its probe loop runs every deferred answer with the fresh state. `NoActivity` -> answers `Denied` at once (a windowless process shows no settings). Non-Android arms answer `Granted` for `ExactAlarm` (a timer is exact), the apple arm `Denied` on iOS (`cfg(target_os = "ios")`) and `Granted` on macOS. Cargo: `serde = { workspace pin, features = ["derive"] }`, `serde_json = { workspace pin }` in `[dependencies]` of ore with the same `=x.y.z` as the workspace table.

### 2. Java (`SolidRTContext`, `SolidRTAlarmReceiver`, `SolidRTWindowless`, `SolidRTReceiver`, manifest)

`SolidRTContext` statics (all take the Context first):

```java
public static final String ACTION_ALARM = "com.solidrt.app.ALARM";
private static final String ALARM_URI_SCHEME = "solidrt-alarm";
// What alarmSet returns.
private static final int ALARM_ARMED_EXACT = 0, ALARM_ARMED_INEXACT = 1, ALARM_FAILED = 2;
public static boolean alarmCanScheduleExact(Context c)        // SDK < S: true; else AlarmManager.canScheduleExactAlarms()
public static boolean alarmRequestExact(Activity a)           // startActivity(Settings.ACTION_REQUEST_SCHEDULE_EXACT_ALARM, package: URI); false if no activity resolves it
public static int alarmSet(Context c, String id, long at, String data, boolean exact)
    // PendingIntent.getBroadcast(c, requestCode(id), intent(c, id, at, data), FLAG_UPDATE_CURRENT | FLAG_IMMUTABLE)
    // exact && canScheduleExact: setExactAndAllowWhileIdle(RTC_WAKEUP, at, pi) -> ARMED_EXACT (SecurityException -> fall through)
    // else setAndAllowWhileIdle(RTC_WAKEUP, at, pi) -> ARMED_INEXACT
public static void alarmCancel(Context c, String id)          // cancel(PendingIntent with FLAG_NO_CREATE | FLAG_IMMUTABLE for the same intent), then pi.cancel()
public static void alarmRedeliver(Context c, long delayMs)    // set(ELAPSED_REALTIME_WAKEUP, now + delayMs, drain intent: ACTION_ALARM, no id)
private static Intent alarmIntent(Context c, String id, long at, String data)
    // new Intent(ACTION_ALARM).setClass(c, SolidRTAlarmReceiver.class).setData(Uri.fromParts(ALARM_URI_SCHEME, id, null)).putExtra("id", id).putExtra("at", at).putExtra("data", data)
private static int requestCode(String id)                     // FNV-1a 32, the same bytes as ore's request_code (a comment names ore/src/alarm/schedule.rs)
```

`SolidRTAlarmReceiver.java`: `public class SolidRTAlarmReceiver extends SolidRTReceiver {}` with a comment on why it exists (decision 1).

Manifest (`src/main/AndroidManifest.xml`), beside the existing receiver:

```xml
<receiver android:name="com.solidrt.app.SolidRTAlarmReceiver" android:exported="false">
    <intent-filter>
        <action android:name="com.solidrt.app.ALARM" />
        <action android:name="android.intent.action.BOOT_COMPLETED" />
        <action android:name="android.app.action.SCHEDULE_EXACT_ALARM_PERMISSION_STATE_CHANGED" />
    </intent-filter>
</receiver>
```

No `uses-permission` here (flavor-scoped as today: the player overlay adds `RECEIVE_BOOT_COMPLETED` and `SCHEDULE_EXACT_ALARM`; the runner gets them from the pack).

`SolidRTWindowless`:
- `deliver(Context application, Intent intent)` -> `nativeDeliver(application, SolidRTContext.class, reason, keys, values)` returning an int `Delivery` code: `DELIVERED_GUI = 0` (taken), `DELIVERED_HANDLED = 1` (nothing to run: boot with nothing pending, the permission change), `DELIVERED_NONE = 2` (run the windowless host). `SolidRTReceiver.onReceive` finishes at once for 0 and 1.
- `run(...)` refusal: when refused and `ACTION_ALARM.equals(intent.getAction())`, `SolidRTContext.alarmRedeliver(application, REDELIVER_MS)` with `static final long REDELIVER_MS = 2000;` (comment: the fire is already pending natively; this only asks for a run once the current one ends). The ordered-broadcast refusal text stays for the dev receiver.
- Class comment: update the "takes its own receiver with its own policy" sentence to name the alarm receiver and the redelivery.

### 3. lattice wake generalization (`wake.rs`, `windowless_host.rs`, `lib.rs`, `entry.rs`)

`wake.rs`:

```rust
pub(crate) struct Wake { pub reason: String, pub data: Vec<(String, String)>, pub fires: Vec<ore::alarm::Fire> }
impl Wake {
  pub(crate) fn plain(reason: String, data: Vec<(String, String)>) -> Wake;
  /// An alarm wake: reason "alarm", data from the first fire (id, at, data as strings), every fire carried.
  pub(crate) fn alarms(fires: Vec<ore::alarm::Fire>) -> Wake;
}
pub(crate) const ALARM_REASON: &str = "alarm";
pub(crate) const ACTION_ALARM: &str = "com.solidrt.app.ALARM";
pub(crate) const ACTION_BOOT: &str = "android.intent.action.BOOT_COMPLETED";
pub(crate) const ACTION_EXACT_ALARM_CHANGED: &str = "android.app.action.SCHEDULE_EXACT_ALARM_PERMISSION_STATE_CHANGED";

/// What an OS trigger means, decided from its action and extras alone (pure, tested).
pub(crate) enum Trigger { AlarmFired { id: String, at: i64 }, DrainAlarms, Boot, ExactAlarmChanged, Plain }
pub(crate) fn classify(reason: &str, data: &[(String, String)]) -> Trigger;

/// Tell ore what the trigger means, then the wake to deliver (None: handled, nothing to run).
pub(crate) fn wake_from_trigger(reason: String, data: Vec<(String, String)>) -> Option<Wake>
  // AlarmFired -> ore::alarm::fired(&id, at); fires = take_pending(); Some(Wake::alarms(fires)) (fires never empty here)
  // DrainAlarms -> fires = take_pending(); empty -> None, else Some(Wake::alarms)
  // Boot | ExactAlarmChanged -> ore::alarm::rearm(); fires = take_pending(); empty -> None, else Some(Wake::alarms)
  // Plain -> Some(Wake::plain(reason, data) with fires = take_pending())   // any wake also carries what waits

pub(crate) enum Delivery { NoHost, Pending, Background, NoBackground, Windowless, Handled }
/// The one entry: a GUI host (deliver_under_gui as today), else the windowless run's own engine, else NoHost.
pub(crate) fn deliver(wake: Wake) -> Delivery;
pub(crate) fn set_windowless_engine(exec: ExecHandle); pub(crate) fn clear_windowless_engine();
/// The desktop arm's sink (set in prelude): the pending fires as an alarm wake; NoHost is logged (the fires stay pending for the next host).
pub(crate) fn alarm_fired();
pub(crate) fn emit(exec: &ExecHandle, wake: &Wake, sticky: bool)   // wake as today; when !sticky also one plain `alarm` per fire
pub(crate) fn emit_fires(ctx: &Ctx<'_>, fires: &[Fire])             // plain `alarm` events, { id, at, data }
```

`deliver_under_gui` keeps its body but becomes private behind `deliver`; the `NoBackground` branch with fires: the GUI engine already got the `alarm` events in `emit`, so nothing is dropped. `set_gui_background(None)` drains the queue as today but the fires in those wakes were emitted to the engine (or are in `pending`), so the log line stays informational.

`windowless_host.rs`: `WindowlessRun` gains `pub own_platform: bool` (true from `run`, false from `work_off`); `run_engine` after `builder.build()`: `if run.own_platform { wake::set_windowless_engine(exec.clone()) }` and clears it before returning. The `wake_delivered` closure becomes `|ctx, _| { wake::emit_fires(&ctx, &run.wake.fires); flux::clear_listeners(&ctx, "wake"); flux::clear_listeners(&ctx, "alarm"); }` (comment: the run's fires reached the top-level subscribers; a late subscriber holds the run again, which is how a desktop run waits for a timer fire).

`lib.rs`: `prelude()` adds `ore::alarm::on_fire(wake::alarm_fired)`. `start_with` after the first engine build already replays `take_pending_notifications`; nothing else. `stepped_engine` adds `flux::alarm::set_record_only(ctx)`. JNI: `Java_com_solidrt_app_SolidRTWindowless_nativeDeliver(env, _class, context, helpers, reason, keys, values) -> i32`: `ore::android::publish_raw(env, context, helpers)`, `open_alarms_for_android()` (`crate::storage::pref_dir` with the packed app id: read `payload::load` once per process for the id, or use `ore::folders::pref_dir("SolidRT", "")` which ignores both on Android), then `match wake::wake_from_trigger(reason, data) { None => DELIVERED_HANDLED, Some(wake) => match wake::deliver(wake) { NoHost => DELIVERED_NONE, _ => DELIVERED_GUI } }`. Constants `DELIVERED_GUI/HANDLED/NONE` mirror the Java ones with a comment on each side. `android_windowless` (entry.rs): after `publish_raw` and the payload load, `ore::alarm::open(dir)`, then `wake_from_trigger`; `None` -> `NO_BACKGROUND_EXIT`-style early return with an info log (reached only in a race: the receiver's `deliver` already answered Handled); the `payload.background` check stays after that, so re-arm happened before the "no background entry" exit. The `--windowless` desktop path: `WindowlessFlags::wake()` builds `Wake::plain` and `run_windowless` appends `ore::alarm::take_pending()` after `storage::enter` ran (move the `take_pending` into `windowless_host::run` after `storage::enter`, so both paths share it). `storage::enter` ends with `ore::alarm::open(&pref_dir)` (warn on Err, keep going). `manifest.rs`: `DECLARED_CAPABILITIES = &["camera", "microphone", "haptics", "alarm", "exact-alarm"]`. `plugins/test.rs` `wake` verb and `go/connection.rs` build `Wake::plain(reason, pairs)` and call `wake::deliver`.

### 4. flux:alarm (`flux/src/ore_plugins/alarm.rs`, registration, types, docs)

Module doc: marshalling only over `ore::alarm::Session`. Userdata `AlarmState(Arc<Session>)`, `store_state`, `session(ctx)`, `set_record_only(ctx)` (also `availability::set_override(ctx, Facility::Alarm, Available)`, the link pattern). Exports:

```rust
fn set_alarm<'js>(ctx: Ctx<'js>, id: Value<'js>, options: Value<'js>) -> rquickjs::Result<Promised<impl Future<Output = JsResult<AlarmRecordJs>>>>
  // id: non-empty string (TypeError); options object: at finite integer >= 0 (RangeError), every optional finite > 0 (RangeError), data optional string (TypeError), exact optional boolean
  // excluded("alarm") -> NotSupportedError; hold = in_flight("setAlarm"); session.set(alarm, responder -> oneshot)
fn clear_alarm<'js>(ctx: Ctx<'js>, id: Value<'js>) -> rquickjs::Result<Promised<..bool..>>
fn list_alarms<'js>(ctx: Ctx<'js>) -> rquickjs::Result<Promised<..Vec<Record>..>>
```

A record marshals as a frozen object `{ id, at, every?, data, exact: record.armed_exact, missed }`. Errors: `AlarmError::Unavailable` -> `named_error("NotSupportedError")`, `Invalid` -> `TypeError`, others plain `Error` (`"setAlarm: ..."`). Registration: `plugins/mod.rs` `resolver.add_module("flux:alarm")`, `loader.add_module("flux:alarm", crate::ore_plugins::alarm::AlarmModule)`, `crate::ore_plugins::alarm::store_state(&ctx)`; `ore_plugins/mod.rs` `pub mod alarm;`; `lib.rs` `pub use ore_plugins::alarm;`. Not in `BASE_CAPABILITIES` (a platform facility, reported by availability, like link). `availability.rs`/`permission.rs` in flux need no change beyond the ore enums growing (the `_named` lookups iterate `ALL`).

`packages/flux-types/modules/alarm.d.ts`:

```ts
declare module "flux:alarm" {
  export type AlarmOptions = { at: number; every?: number; data?: string; exact?: boolean }
  export type AlarmRecord = { id: string; at: number; every?: number; data: string; exact: boolean; missed: boolean }
  export function setAlarm(id: string, options: AlarmOptions): Promise<AlarmRecord>
  export function clearAlarm(id: string): Promise<boolean>
  export function listAlarms(): Promise<AlarmRecord[]>
}
```

with the contract in doc comments: a second set with the same id replaces; `at` epoch ms; `every` from the previous `at`; `exact` in the record is what the platform armed (false when the `exact-alarm` permission is not granted; `Flux.permission("exact-alarm")` reads it, the request happens inside `setAlarm`); `missed`; `Flux.availability("alarm")` and the desktop meaning; the `alarm` and `wake` events. `events.d.ts`: `export type AlarmFire = { id: string; at: number; data: string }`, `on/once("alarm", ...)` with the delivery rules (background entry: plain after the top level, one per fire; window: plain notification; a redelivered or boot-missed fire carries its original `at`). `index.d.ts`: the reference line; the `Flux.availability` and `Flux.permission` doc lists gain `"alarm"` and `"exact-alarm"`. `docs/runtime/index.md`: a `flux:alarm` row in the modules table, `alarm` in the availability names, `exact-alarm` in the permission names, and an "Alarms" paragraph under "Run with no window" (ASD-STE100), the Android receiver sentence updated.

### 5. The pack and the project (`uses.ts`, `pack/main.ts`, docs, scaffold, tests)

`uses.ts`: `USES = ["camera", "microphone", "haptics", "internet", "alarm", "exact-alarm"]`, `const DEFAULT_OFF: readonly Use[] = ["exact-alarm"]` with the rule in the comment; `resolveUses` = `USES.filter(name => config.uses?.[name] ?? !DEFAULT_OFF.includes(name))`. `pack/main.ts` `ANDROID_DECLARATIONS`: `alarm: "android.permission.RECEIVE_BOOT_COMPLETED"`, `"exact-alarm": "android.permission.SCHEDULE_EXACT_ALARM"`. `pack/docs.md`: two table rows (iOS column: `alarm` -> `UIBackgroundModes fetch` + `BGTaskSchedulerPermittedIdentifiers`, later; `exact-alarm` -> nothing), and the default-off sentence. Scaffold `package.json` `uses`: `"alarm": true, "exact-alarm": false`. Player manifest overlay: `RECEIVE_BOOT_COMPLETED` and `SCHEDULE_EXACT_ALARM`. `project-uses.test.ts`: the default-off case and the sorted manifest entry.

### 6. okf

`git mv okf/backlog/alarms.md okf/plans/alarms.md` (this plan replaces its body); `okf/design/platform-layering.md` alarms row: "exact-alarm permission, own receiver" and a pointer to this plan. Findings go to `## Findings` here during the work.

## Tests

Rust, ore (`cargo test -p ore`, `ore/src/tests/alarm.rs`, pure core and the desktop arm):
- `next_at_keeps_the_phase_and_skips_what_passed`: `next_at(1000, 100, 1050) == 1100`, `next_at(1000, 100, 1399) == 1400`, `next_at(1000, 100, 1400) == 1500`, `next_at(1000, 100, 999) == 1100`.
- `a_set_with_the_same_id_replaces_and_returns_the_previous`.
- `fired_pushes_the_fire_removes_a_once_alarm_and_advances_a_repeat` (the pending fire carries the original `at`; the record's `at` is the next tick).
- `fire_due_marks_every_past_record_missed_once` (`records()` show `missed` until `take_pending`).
- `the_file_round_trips` (`encode` then `decode`, pending included) and `a_broken_file_is_an_error_not_a_panic`.
- `request_code_is_stable_and_differs_for_different_ids` (two fixed vectors, so Java can assert the same values in a comment).
- `a_record_only_session_arms_nothing_and_answers_exact_as_asked`.
- desktop only (`cfg(not(any(android, ios)))`): `the_timer_fires_a_near_alarm_and_signals_the_sink` with a schedule opened in a temp dir, `set` at `now + 50 ms`, the sink a `mpsc` channel, `take_pending` then holds one fire; `facts_lock` held.
- `ore/src/tests/availability.rs`: the names list gains `"alarm"`; `permission.rs`: `"exact-alarm"` in the names.

Rust, lattice (`cargo test -p lattice`, beside `tests/wake.rs`):
- `classify_reads_the_alarm_action_its_drain_the_boot_and_the_permission_change` (pure).
- `an_alarm_wake_carries_its_first_fire_as_string_data`.
- `the_windowless_engine_takes_a_wake_when_no_gui_host_runs` (lease windowless, `set_windowless_engine(FluxEngine::new().exec_handle())`, `deliver` == `Windowless`; cleared -> `NoHost`).
- `tests/windowless.rs`: `fires_reach_top_level_alarm_listeners_and_the_run_ends` (a run with two fires, the entry counts `alarm` events and `exit()`s on the second: `Exited`) and `a_mid_run_fire_reaches_a_late_alarm_subscriber` (the entry subscribes in a `setTimeout`, the test calls `wake::deliver(Wake::alarms(..))` from another thread after a short sleep, the handler `exit()`s).

flux (`flux/tests/alarm.test.ts`, run by `sol test`, on the record-only session of the test host): `setAlarm` returns the frozen record with `exact` as asked and `missed: false`; a second set replaces; `listAlarms` lists it; `clearAlarm` answers true then false; validation: a non-string id, an empty id, a non-finite `at`, `every: 0` throw the named errors; `Flux.availability("alarm")` is `"available"` and `Flux.permission("exact-alarm")` is one of the three states. `availability.test.ts` and `permissions.test.ts` get the new names. `bun run sol check` for the typings; `cargo test -p flux --lib --features gui` must stay green (the enums grew).

CLI (`packages/cli/tests/project-uses.test.ts`): `exact-alarm` is off unless set, `alarm` is on, and the manifest array is sorted with both names.

## Device verification left to the maintainer

- A packed app sets an alarm two minutes out, is force-stopped, and `SolidRTAlarmReceiver` starts the background entry with the `alarm` event and no window (the non-exported receiver takes the app's own PendingIntent: decision 1).
- The same with the window up: the entry runs beside the window and the window's JS gets `wake` and `alarm`.
- An alarm firing while another windowless run goes is redelivered about two seconds after that run ends (the `alarmRedeliver` path), once.
- A repeating alarm fires again without a re-set; after `adb reboot`, `BOOT_COMPLETED` reaches the non-exported receiver, the missed fire arrives once with its original `at`, and the next tick is armed.
- `setAlarm({ exact: true })` without the grant resolves `exact: false`; the settings screen opens from `Settings.ACTION_REQUEST_SCHEDULE_EXACT_ALARM`; after granting and returning, `Flux.permission("exact-alarm")` reads `granted`, the `SCHEDULE_EXACT_ALARM_PERMISSION_STATE_CHANGED` broadcast re-arms the records exactly, and a fire lands within a second of `at` (Doze aside).
- A fire while the device is dozing (`setAndAllowWhileIdle` deferral) and the 9 s budget with a real handler.
- Desktop: `solidrt --windowless` on a packed app whose entry sets an alarm one second out and subscribes late: the fire lands in the run; the same app started again after a missed `at` gets the fire at start with the original `at`.

## Findings

Taken during the work, where the code asked more than the steps said:

- **The fires go back to the queue when no host takes them.** `deliver`
  answers `NoHost` with the wake's fires put back in ore's queue
  (`ore::alarm::requeue`), so the receiver's `deliver` (which took them)
  loses nothing when the run follows, the sink's fires wait for the next
  host, and an Android run with no background entry leaves them for the
  window's next start.
- **`open` signals the sink when fires wait.** That is how the first host
  of the process gets the missed fires: under the GUI host they go to
  `GuiState.pending` and the background queue like any wake; under a
  windowless run the sink finds no host, the fires go back, and
  `windowless_host::run` takes them into its wake after `storage::enter`.
- **Only the desktop `--windowless` run registers its engine.** Android's
  windowless run keeps `own_platform: false`: a broadcast during a run is
  refused and redelivered there, so it never lands in a run whose entry no
  longer listens. A fire the desktop run's engine gets with no `alarm`
  listener goes back to the queue.
- **A second report of one fire is no second fire.** `Schedule::fired`
  acts only on a record due at `now` (`now` is at least the intent's
  `at`), so `nativeDeliver` and `nativeRun` handling the same intent
  record it once.
- **The schedule's dir is the client's root** (`Storage::client_dir`):
  for a packed app that is `pref_dir(app_id)`, on Android the files dir;
  a dev client keeps its alarms in its own client tree, not the user's
  pref dir.
- **`with_activity_and_helpers` in ore's android.rs**: the exact-alarm
  request calls a static helper with the activity, which needs the helper
  class too.
- **An excluded `exact-alarm` never asks**: flux sets such an alarm
  inexact, as its record then says.

Review fixes, 2026-12-07:

- **An exact set that waits on the permission arms inexact first.** It is
  stored (exact as asked) and armed inexact at once, and the flux hold ends
  there; the answer re-reads the record by id (the latest set wins, a clear
  meanwhile answers `Failed`) and re-arms it exact on a grant. A process
  that ends first never settles that promise; the alarm is safe.
- **Fires queued into an engine are guarded.** An engine that ends before
  it runs the closure drops it; a guard puts the fires back in ore's queue
  (the `--windowless` engine, and the GUI's engine when it is the fires'
  only carrier, no background entry).
- **A `--windowless` run drains at its top level's end** the fires that
  came in meanwhile, when the entry listens for `alarm`.
- **The file is held to `set`'s rules.** `decode` refuses a record with an
  empty id, an `at` before the epoch or a repeat not above zero (the
  `.broken` path); `next_at` saturates.
- **`permission::refresh`** reads the exact-alarm state afresh in `rearm`,
  so the permission-change broadcast updates it without a foreground.
- **Only the GUI and windowless hosts open the schedule**; the test and
  render hosts keep their alarms record-only. The temp file carries the
  process id; two processes of one app share the file last-writer-wins.
- **`alarmRequestExact` starts the screen without `resolveActivity`**,
  which package visibility filters on API 30+.

Second review round, 2026-12-07:

- **The GUI host's end requeues the fires no engine got**: every queued
  wake's, and every pending wake's not also queued (deduped by fire list).
  A background run cut before its top level ended (`run_engine` tracks
  it) requeues its own fires. A repeated fire beats a lost one.
- **A GUI engine that a reload ended keeps its fires in `pending`** for
  the next engine (no background entry); ore's queue only once the host
  has ended, and for the no-host and `--windowless` cases.
- **The lattice schedule tests serialize on the platform lease** and open
  a temp schedule that is closed (`ore::alarm::close`, doc-hidden) and
  removed when dropped; no dir is left behind.
- **A top level that throws requeues its fires** (`run_engine`'s
  `!top_level_ran` path): each later trigger retries them, and under the
  GUI host the window gets one more `alarm` notification per attempt. One
  repeat per trigger, bounded by triggers, never a loop on its own.
- **A cut run with a pending top-level await no longer aborts at
  teardown**: the entry's completion handler captured the module as a Rust
  value, which QuickJS's `JS_FreeRuntime` assertion caught when the
  evaluation was dropped mid-await. The namespace now reaches `on_ready` as
  a JS-bound argument (`flux/src/engine.rs`, `attach_entry_handlers`), and
  `flux/tests/engine.rs` keeps the case.

On-device round, 2026-12-07 (a Pixel 7 on API 37, a Samsung on API 31):

- **A run that never reaches its engine requeues its fires** (the yield
  to a starting activity, a platform, storage or thread failure): one
  guard (`Unstarted`) in `windowless_host::run`, dropped after the fires
  went back and before the lease, so the starting GUI host finds them.
- **A second `open` of the open schedule signals the sink when fires
  wait**: the receiver and the activity share one process, so the
  activity's open is a no-op that would otherwise leave them unseen.
- **The window's engine takes wakes once its entry's top level ran**
  (`gui_engine_ready`, the entry evaluated with `eval_module_or`): before,
  a replayed wake and its fires were emitted plain ahead of the entry and
  reached no subscriber. Test engines keep taking them at build.
- Device facts, no change needed: a force-stop cancels the app's OS
  alarms, and the next start re-arms them from the schedule file; Android
  serializes manifest-receiver broadcasts, so a second alarm broadcast
  waits for the running receiver and the redelivery path stays a safety
  net; BOOT_COMPLETED on a PIN-locked phone waits for the first unlock;
  revoking SCHEDULE_EXACT_ALARM kills the process.

Final round, 2026-12-07:

- **The receiver opens the schedule quietly** (`ore::alarm::open_quiet`,
  in `nativeDeliver` and `android_windowless`): every trigger arm takes the
  whole queue into its own wake, so earlier requeued fires ride that wake
  instead of a second delivery (two runs for one broadcast under a GUI host
  with a background entry). The activity's `storage::enter` still signals.
- **A known repeat**: a wake that arrives while the GUI engine is not ready,
  with a background entry, sits in both `pending` and `queue`; if the host
  ends before the next engine's top level, the pending copy's fires are
  requeued and the next host repeats a fire the run already handled (rare,
  one repeat; a repeat beats a loss).
- **Tablet round (Android 12)**: the "not started: a window is starting"
  path is not reachable by timing there (its trigger is Android 15+ sending
  BOOT_COMPLETED to a stopped app at launch); the yield and refusal paths
  deliver once; the redelivery landed 5 s after the refusal because
  AlarmManager batches it; SDL's first-launch configuration-change exit was
  seen once and is unrelated.
