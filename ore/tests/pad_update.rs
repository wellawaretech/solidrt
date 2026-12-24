//! The pads are read by ore, once per `Platform::wait` (`Gamepads::update`;
//! SDL's own update in its pump is off): a button set on SDL's virtual
//! joystick shows in the snapshot after one zero-timeout wait, and a press
//! released before the snapshot is taken still shows once (the press
//! latch), on a mapped pad and on a raw one (a virtual joystick that is no
//! gamepad, with a hat). While a pad is open a wait lasts at most one
//! refresh period. `harness = false`: SDL's video starts on the process's
//! main thread (on macOS it must), and a process holds one platform at a
//! time. The window is SDL's offscreen driver; the test prints the block
//! `open_window` chose for it.
//!
//! A press whose down and up both come out of one wait is made with an
//! `SDL_UpdateJoysticks` of the test's own between the two sets: SDL's
//! virtual driver sends only its state at each update
//! (src/joystick/virtual/SDL_virtualjoystick.c, `VIRTUAL_JoystickUpdate`),
//! so two sets before one update would be no press at all.

use std::time::{Duration, Instant};

use ore::display::DEFAULT_REFRESH_HZ;
use ore::gamepad::{GamepadState, Gamepads};
use ore::platform::{Platform, PlatformConfig};
use ore::window::{Display, Window, WindowConfig};
use sdl3::gamepad::Button;
use sdl3::joystick::{HatState, JoystickType, VirtualJoystickConnection, VirtualJoystickDescription};
// JoystickSubsystem is only exported at the crate root.
use sdl3::JoystickSubsystem;

/// The offscreen window's size; nothing is drawn into it.
const WINDOW_SIZE: u32 = 64;

/// The virtual pad's buttons: the first five of SDL's gamepad buttons, so
/// SDL's mapping for the virtual pad gives each the joystick button index
/// of its enum value.
const PAD_BUTTONS: [Button; 5] = [Button::South, Button::East, Button::West, Button::North, Button::Back];

/// SDL_GAMEPAD_BUTTON_SOUTH and SDL_GAMEPAD_BUTTON_BACK as the virtual
/// pad's joystick button indices (see `PAD_BUTTONS`).
const SOUTH_INDEX: u32 = 0;
const BACK_INDEX: u32 = 4;

/// The raw pad's buttons (a count; SDL keeps no mapping for a virtual
/// joystick that is no gamepad) and its one hat.
const RAW_BUTTONS: [Button; 2] = [Button::South, Button::East];
const RAW_HATS: u16 = 1;

/// The raw pad's first button, "south" in the raw vocabulary, and its hat.
const RAW_FIRST_INDEX: u32 = 0;
const RAW_HAT_INDEX: u32 = 0;

/// A timeout the pad cap must cut short: "short" is `LONG / 2`, far past
/// any refresh period.
const LONG: Duration = Duration::from_secs(10);

/// How many waits must run to the cap's end, with nothing to report,
/// before the cap counts as shown. More than one, so a wake that happens to
/// come at the cap's length with nothing to report cannot show it alone.
const CAPPED_WAITS: usize = 3;

/// The most waits the cap case runs: room for the availability probes'
/// changes, each of which ends a wait early.
const MAX_CAP_WAITS: usize = 100;

/// The most snapshots one settle takes: a latched press that was released
/// keeps the table dirty for one more, so two end it; one spare.
const MAX_SETTLE_SNAPSHOTS: usize = 3;

// ore's log lines on stderr, so the run shows the block the offscreen
// driver got (`[ore] pump block: ...`).
struct StderrLog;

impl log::Log for StderrLog {
  fn enabled(&self, metadata: &log::Metadata) -> bool {
    metadata.level() <= log::Level::Info && metadata.target().starts_with("ore")
  }

  fn log(&self, record: &log::Record) {
    if self.enabled(record.metadata()) {
      eprintln!("{} {}", record.level(), record.args());
    }
  }

  fn flush(&self) {}
}

static LOGGER: StderrLog = StderrLog;

/// The virtual pads' names: a pad plugged into the machine may sit in the
/// snapshot beside them.
const PAD_NAME: &str = "ore test pad";
const RAW_NAME: &str = "ore test raw pad";
const RAW_AGAIN_NAME: &str = "ore test raw pad again";

// The slot and state of the pad named `name` in a snapshot.
fn slot_of(snapshot: &[Option<GamepadState>], name: &str) -> Option<(usize, GamepadState)> {
  snapshot
    .iter()
    .enumerate()
    .find_map(|(slot, pad)| pad.as_ref().filter(|pad| pad.name == name).map(|pad| (slot, pad.clone())))
}

// The pad named `name` in a snapshot.
fn named(snapshot: Option<Vec<Option<GamepadState>>>, name: &str) -> GamepadState {
  let pads = snapshot.expect("a snapshot");
  slot_of(&pads, name).map(|(_, pad)| pad).unwrap_or_else(|| panic!("{name} is open"))
}

// The mapped virtual pad in a snapshot.
fn the_pad(snapshot: Option<Vec<Option<GamepadState>>>) -> GamepadState {
  named(snapshot, PAD_NAME)
}

fn gamepads(platform: &mut Platform) -> &mut Gamepads {
  platform.gamepads().expect("the gamepad subsystem")
}

// A zero-timeout wait, then every snapshot it left: the table starts the
// next case clean.
fn settle(platform: &mut Platform, window: &Window) {
  platform.wait(Duration::ZERO, window);
  for _ in 0..MAX_SETTLE_SNAPSHOTS {
    if gamepads(platform).take_snapshot_if_dirty().is_none() {
      return;
    }
  }
  panic!("the table stays dirty");
}

// A raw virtual pad (no gamepad, so SDL keeps no mapping for it), attached.
fn attach_raw(joysticks: &JoystickSubsystem, name: &str) -> VirtualJoystickConnection {
  let description = VirtualJoystickDescription::new()
    .name(name)
    .joystick_type(JoystickType::ArcadeStick)
    .with_buttons(RAW_BUTTONS)
    .num_hats(RAW_HATS);
  joysticks.attach_virtual_joystick(description).expect("the raw virtual pad")
}

fn main() {
  log::set_logger(&LOGGER).expect("the first logger");
  log::set_max_level(log::LevelFilter::Info);
  // SDL drops a pad's down events while a window is open and none has the
  // keyboard focus; the hidden offscreen window never has it.
  sdl3::hint::set("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");

  let mut platform =
    Platform::init(PlatformConfig { app_id: "ore.pad-update-test", headless: true }).expect("the platform starts");
  let window = platform
    .open_window(WindowConfig {
      title: "pad update",
      width: WINDOW_SIZE,
      height: WINDOW_SIZE,
      display: Display::Offscreen,
      backbuffer_samples: 0,
    })
    .expect("the offscreen window");
  gamepads(&mut platform);

  // A second reference on SDL (it counts them) for the virtual pads, which
  // the test drives through handles of its own.
  let sdl = sdl3::init().expect("SDL");
  let joysticks = sdl.joystick().expect("the joystick subsystem");
  let description =
    VirtualJoystickDescription::new().name(PAD_NAME).joystick_type(JoystickType::Gamepad).with_buttons(PAD_BUTTONS);
  let connection = joysticks.attach_virtual_joystick(description).expect("the virtual pad");
  let pad = joysticks.open(connection.id()).expect("a handle on the virtual pad");

  // The table opens the pad from its Added event.
  platform.wait(Duration::ZERO, &window);
  let opened = the_pad(gamepads(&mut platform).take_snapshot_if_dirty());
  assert!(opened.mapped, "SDL maps the virtual gamepad");
  assert!(opened.buttons.is_empty(), "nothing is pressed yet");
  println!("test the table opens the virtual pad ... ok");

  // A button set on the pad: one zero-timeout wait reads it.
  pad.set_virtual_button(SOUTH_INDEX, true).expect("south down");
  platform.wait(Duration::ZERO, &window);
  let pressed = the_pad(gamepads(&mut platform).take_snapshot_if_dirty());
  assert_eq!(pressed.buttons, vec!["south"], "the wait read the pad");
  pad.set_virtual_button(SOUTH_INDEX, false).expect("south up");
  platform.wait(Duration::ZERO, &window);
  let released = the_pad(gamepads(&mut platform).take_snapshot_if_dirty());
  assert!(released.buttons.is_empty(), "the release is read too");
  println!("test a zero-timeout wait reads the pad ... ok");

  // Back pressed in one wait and released in the next, before a snapshot:
  // the latch keeps the press for one snapshot and one back edge.
  pad.set_virtual_button(BACK_INDEX, true).expect("back down");
  platform.wait(Duration::ZERO, &window);
  pad.set_virtual_button(BACK_INDEX, false).expect("back up");
  platform.wait(Duration::ZERO, &window);
  let pads = gamepads(&mut platform);
  let latched = the_pad(pads.take_snapshot_if_dirty());
  assert_eq!(latched.buttons, vec!["back"], "the released press shows once");
  assert!(pads.take_back_edge(), "the released press is a back request");
  let after = the_pad(pads.take_snapshot_if_dirty());
  assert!(after.buttons.is_empty(), "the release follows in the next snapshot");
  assert!(!pads.take_back_edge(), "one request");
  // No third snapshot for the press (another pad may still send one).
  if let Some(snapshot) = pads.take_snapshot_if_dirty() {
    assert!(the_pad(Some(snapshot)).buttons.is_empty(), "nothing more");
  }
  println!("test a press released between two snapshots shows once ... ok");

  // SDL sets a button's level before it queues its event: a back edge
  // read between the two finds the press by its level, and the down event
  // that comes out of the next wait is the same press.
  pad.set_virtual_button(BACK_INDEX, true).expect("back down");
  joysticks.update();
  assert!(gamepads(&mut platform).take_back_edge(), "the level shows the press");
  platform.wait(Duration::ZERO, &window);
  assert!(!gamepads(&mut platform).take_back_edge(), "its late down event is no second request");
  pad.set_virtual_button(BACK_INDEX, false).expect("back up");
  platform.wait(Duration::ZERO, &window);
  assert!(!gamepads(&mut platform).take_back_edge());
  // Pressed again and released before the next read: the up came out of
  // the last wait, so the latch takes this press, and it is a request.
  pad.set_virtual_button(BACK_INDEX, true).expect("back down again");
  platform.wait(Duration::ZERO, &window);
  pad.set_virtual_button(BACK_INDEX, false).expect("back up again");
  platform.wait(Duration::ZERO, &window);
  assert!(gamepads(&mut platform).take_back_edge(), "the next press is a request");
  settle(&mut platform, &window);
  assert!(!gamepads(&mut platform).take_back_edge());
  println!("test a back level read before its down event is one request ... ok");

  // A raw pad: the joystick button and hat events feed the latch.
  let raw_connection = attach_raw(&joysticks, RAW_NAME);
  let raw = joysticks.open(raw_connection.id()).expect("a handle on the raw pad");
  platform.wait(Duration::ZERO, &window);
  let snapshot = gamepads(&mut platform).take_snapshot_if_dirty().expect("a snapshot");
  let (raw_slot, opened) = slot_of(&snapshot, RAW_NAME).expect("the raw pad is open");
  assert!(!opened.mapped, "SDL keeps no mapping for a virtual joystick that is no gamepad");
  assert!(opened.buttons.is_empty(), "nothing is pressed yet");
  println!("test the table opens a raw pad ... ok");

  raw.set_virtual_button(RAW_FIRST_INDEX, true).expect("raw down");
  joysticks.update();
  raw.set_virtual_button(RAW_FIRST_INDEX, false).expect("raw up");
  platform.wait(Duration::ZERO, &window);
  let pads = gamepads(&mut platform);
  assert_eq!(named(pads.take_snapshot_if_dirty(), RAW_NAME).buttons, vec!["south"], "the press shows once");
  assert!(named(pads.take_snapshot_if_dirty(), RAW_NAME).buttons.is_empty(), "the release follows");
  settle(&mut platform, &window);
  println!("test a raw press and release inside one wait shows once ... ok");

  raw.set_virtual_hat(RAW_HAT_INDEX, HatState::Up).expect("hat up");
  platform.wait(Duration::ZERO, &window);
  assert_eq!(
    named(gamepads(&mut platform).take_snapshot_if_dirty(), RAW_NAME).buttons,
    vec!["dpadUp"],
    "hat 0 by level"
  );
  raw.set_virtual_hat(RAW_HAT_INDEX, HatState::Centered).expect("hat centered");
  platform.wait(Duration::ZERO, &window);
  assert!(named(gamepads(&mut platform).take_snapshot_if_dirty(), RAW_NAME).buttons.is_empty());
  raw.set_virtual_hat(RAW_HAT_INDEX, HatState::RightUp).expect("hat right and up");
  joysticks.update();
  raw.set_virtual_hat(RAW_HAT_INDEX, HatState::Centered).expect("hat centered again");
  platform.wait(Duration::ZERO, &window);
  let pads = gamepads(&mut platform);
  assert_eq!(
    named(pads.take_snapshot_if_dirty(), RAW_NAME).buttons,
    vec!["dpadRight", "dpadUp"],
    "a hat press inside one wait shows once"
  );
  assert!(named(pads.take_snapshot_if_dirty(), RAW_NAME).buttons.is_empty(), "the release follows");
  settle(&mut platform, &window);
  println!("test hat 0 shows as the dpad names ... ok");

  // Muted, nothing is latched: the press and release inside the mute are
  // gone when it lifts. No snapshot inside the mute, which would take a
  // latched press out unseen.
  gamepads(&mut platform).set_muted(true);
  raw.set_virtual_button(RAW_FIRST_INDEX, true).expect("raw down");
  joysticks.update();
  raw.set_virtual_button(RAW_FIRST_INDEX, false).expect("raw up");
  platform.wait(Duration::ZERO, &window);
  let pads = gamepads(&mut platform);
  pads.set_muted(false);
  assert!(named(pads.take_snapshot_if_dirty(), RAW_NAME).buttons.is_empty(), "nothing was latched while muted");
  settle(&mut platform, &window);
  println!("test nothing is latched while muted ... ok");

  // A pad removed with a press latched takes it along: a pad attached
  // after it into the same slot does not inherit it.
  raw.set_virtual_button(RAW_FIRST_INDEX, true).expect("raw down");
  platform.wait(Duration::ZERO, &window);
  drop(raw);
  drop(raw_connection);
  platform.wait(Duration::ZERO, &window);
  let again_connection = attach_raw(&joysticks, RAW_AGAIN_NAME);
  platform.wait(Duration::ZERO, &window);
  let snapshot = gamepads(&mut platform).take_snapshot_if_dirty().expect("a snapshot");
  assert!(slot_of(&snapshot, RAW_NAME).is_none(), "the raw pad is gone");
  let (again_slot, again) = slot_of(&snapshot, RAW_AGAIN_NAME).expect("the next raw pad is open");
  assert_eq!(again_slot, raw_slot, "the next pad takes the free slot");
  assert!(again.buttons.is_empty(), "the press latched for the pad that left is gone with it");
  settle(&mut platform, &window);
  println!("test a pad removed with a press latched leaves none to its slot ... ok");

  // While a pad is open a wait lasts at most one refresh period. Other
  // wakes end some waits early (the availability probes `open_window`
  // started settle on threads of their own, each with a change that comes
  // out of the wait it ends), so the case counts the waits that returned
  // nothing and ran at least one refresh period: those ended by the cap,
  // which with no cap would each last `LONG`.
  let period = Duration::from_secs_f64(1.0 / f64::from(window.refresh_rate().unwrap_or(DEFAULT_REFRESH_HZ)));
  let mut capped = 0;
  for _ in 0..MAX_CAP_WAITS {
    let start = Instant::now();
    let events = platform.wait(LONG, &window);
    let took = start.elapsed();
    assert!(took < LONG / 2, "the open pad did not cap the wait: it took {took:?}");
    if events.is_empty() && took >= period {
      capped += 1;
      if capped == CAPPED_WAITS {
        break;
      }
    }
  }
  assert_eq!(capped, CAPPED_WAITS, "too few waits ran to the cap");
  println!("test an open pad caps the wait ... ok");

  drop(again_connection);
  drop(pad);
  drop(connection);
  drop(window);
}
