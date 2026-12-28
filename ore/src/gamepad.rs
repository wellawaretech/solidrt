//! The gamepads: one connected pad's state as a snapshot reports it, the
//! commands a synthetic pad is driven by, and the pads themselves
//! (`Gamepads`): SDL's gamepads and joysticks in stable slots, opened from
//! the platform (`Platform::gamepads`), read by the pump once per wait
//! (`Gamepads::update`) and fed by its events, with the synthetic pads the
//! dev tools seat beside them.

use sdl3::event::Event as SdlEvent;
use sdl3::gamepad::{Axis, Button, Gamepad};
use sdl3::joystick::{HatState, Joystick, JoystickId};
// GamepadSubsystem is only exported at the crate root (sdl3::gamepad::* is private)
use sdl3::{GamepadSubsystem, JoystickSubsystem};

/// One connected gamepad's current state. `buttons` holds the names of the
/// currently-pressed buttons (SDL3 positional names: "south", "dpadUp", ...);
/// `axes` holds every axis as (name, value) with sticks in -1..1 and triggers
/// in 0..1. `mapped` is false for joysticks without an SDL controller-database
/// entry: those still report, but their names are positional guesses following
/// the W3C standard-mapping button/axis order, not device-verified.
#[derive(Clone)]
pub struct GamepadState {
  pub id: u32,
  pub name: String,
  pub buttons: Vec<&'static str>,
  pub axes: Vec<(&'static str, f32)>,
  pub mapped: bool,
}

/// What the dev tools ask of the pad owner. Names are the static button and
/// axis vocabulary a pad reports, checked by the sender against the pad
/// owner's static names.
#[derive(Clone, Debug, PartialEq)]
pub enum GamepadCommand {
  /// Seat a synthetic pad: in `slot`, or the lowest free one as SDL's do.
  Connect {
    slot: Option<usize>,
    name: String,
  },
  /// Hold this state until the next Set: level, as a physical pad's is.
  Set {
    slot: usize,
    buttons: Vec<&'static str>,
    axes: Vec<(&'static str, f32)>,
  },
  Disconnect {
    slot: usize,
  },
}

// Semantic names for the JS-facing snapshot. SDL's own string names are the
// controller-mapping-format ones ("a", "dpup", ...), which conflate position
// and label; these follow SDL3's positional enum instead.
fn button_name(b: Button) -> &'static str {
  match b {
    Button::South => "south",
    Button::East => "east",
    Button::West => "west",
    Button::North => "north",
    Button::Back => "back",
    Button::Guide => "guide",
    Button::Start => "start",
    Button::LeftStick => "leftStick",
    Button::RightStick => "rightStick",
    Button::LeftShoulder => "leftShoulder",
    Button::RightShoulder => "rightShoulder",
    Button::DPadUp => "dpadUp",
    Button::DPadDown => "dpadDown",
    Button::DPadLeft => "dpadLeft",
    Button::DPadRight => "dpadRight",
    Button::Misc1 => "misc1",
    Button::Misc2 => "misc2",
    Button::Misc3 => "misc3",
    Button::Misc4 => "misc4",
    Button::Misc5 => "misc5",
    Button::Misc6 => "misc6",
    Button::RightPaddle1 => "rightPaddle1",
    Button::LeftPaddle1 => "leftPaddle1",
    Button::RightPaddle2 => "rightPaddle2",
    Button::LeftPaddle2 => "leftPaddle2",
    Button::Touchpad => "touchpad",
  }
}

const BUTTONS: [Button; 15] = [
  Button::South,
  Button::East,
  Button::West,
  Button::North,
  Button::Back,
  Button::Guide,
  Button::Start,
  Button::LeftStick,
  Button::RightStick,
  Button::LeftShoulder,
  Button::RightShoulder,
  Button::DPadUp,
  Button::DPadDown,
  Button::DPadLeft,
  Button::DPadRight,
];

const AXES: [(Axis, &str); 6] = [
  (Axis::LeftX, "leftX"),
  (Axis::LeftY, "leftY"),
  (Axis::RightX, "rightX"),
  (Axis::RightY, "rightY"),
  (Axis::TriggerLeft, "leftTrigger"),
  (Axis::TriggerRight, "rightTrigger"),
];

// Names for raw (unmapped) joystick buttons, by index in W3C standard-mapping
// order. These are positional guesses (the standard layout is what browsers
// remap *into*, not natural HID order), but a single guessed vocabulary means
// consumers never need a raw-vs-mapped code path; `mapped: false` on the
// snapshot discloses the uncertainty.
const RAW_BUTTONS: [&str; 17] = [
  "south",
  "east",
  "west",
  "north",
  "leftShoulder",
  "rightShoulder",
  "leftTrigger",
  "rightTrigger",
  "back",
  "start",
  "leftStick",
  "rightStick",
  "dpadUp",
  "dpadDown",
  "dpadLeft",
  "dpadRight",
  "guide",
];

// Overflow names for raw button indices past the standard layout.
const RAW_EXTRA_BUTTONS: [&str; 15] = [
  "button17", "button18", "button19", "button20", "button21", "button22", "button23", "button24", "button25",
  "button26", "button27", "button28", "button29", "button30", "button31",
];

fn raw_button_name(index: u32) -> Option<&'static str> {
  let i = index as usize;
  RAW_BUTTONS.get(i).or_else(|| RAW_EXTRA_BUTTONS.get(i - RAW_BUTTONS.len())).copied()
}

const RAW_AXES: [&str; 8] = ["leftX", "leftY", "rightX", "rightY", "axis4", "axis5", "axis6", "axis7"];

// Retro sticks and arcade adapters often report their d-pad as a hat rather
// than buttons; fold hat 0 into the dpad names so consumers see one shape.
fn hat_names(state: HatState) -> &'static [&'static str] {
  match state {
    HatState::Centered => &[],
    HatState::Up => &["dpadUp"],
    HatState::Down => &["dpadDown"],
    HatState::Left => &["dpadLeft"],
    HatState::Right => &["dpadRight"],
    HatState::RightUp => &["dpadRight", "dpadUp"],
    HatState::RightDown => &["dpadRight", "dpadDown"],
    HatState::LeftUp => &["dpadLeft", "dpadUp"],
    HatState::LeftDown => &["dpadLeft", "dpadDown"],
  }
}

fn axis_value(raw: i16) -> f32 {
  (raw as f32 / 32767.0).clamp(-1.0, 1.0)
}

/// The static button name a synthetic pad may hold (the mapped
/// vocabulary, `button_name`), or None for a name no pad reports.
pub fn synthetic_button_name(name: &str) -> Option<&'static str> {
  BUTTONS.iter().map(|&b| button_name(b)).find(|&n| n == name)
}

/// The static axis name a synthetic pad may hold (the mapped vocabulary,
/// `AXES`), or None.
pub fn synthetic_axis_name(name: &str) -> Option<&'static str> {
  AXES.iter().map(|&(_, n)| n).find(|&n| n == name)
}

// Instance ids for synthetic pads: far above anything SDL hands out, so a
// synthetic pad never aliases a physical one in slot_of.
const SYNTHETIC_ID_BASE: u32 = 1 << 30;

// A synthetic pad's held state (see GamepadCommand).
struct SyntheticPad {
  id: u32,
  name: String,
  buttons: Vec<&'static str>,
  axes: Vec<(&'static str, f32)>,
}

// A connected pad: opened through SDL's gamepad API when the device has a
// controller-database mapping (semantic button positions are then reliable),
// or through the raw joystick API otherwise - SDL refuses to guess a layout
// it doesn't know, but for an app's purposes a plain 2-button stick is a pad.
//
// `raw_back` is for one gap in Android's auto-mapping. It is built from a
// hasKeys probe, so for a device that fails it for its Back key the mapping
// has no entry for raw button 4, though the press arrives as that button -
// the Android driver sends gamepad-button enum values as joystick button
// indices. For such a pad this holds a raw handle to the same device (SDL
// refcounts the open), and take_back_edge reads the button there. A mapping
// that names the button has its say: most give it "back", some of SDL's
// database the left stick's click (see `raw_back_unmapped`). None elsewhere,
// where raw indices are device-arbitrary. The other gap, a Back key that the
// auto-mapping calls "B", is closed before the open (see `back_as_back`).
//
// A synthetic pad (the dev tools' input injection) sits in the same slots
// with a held state, so the snapshot, the coalescing, the sticky replay
// and the back edge see no difference; it reports as mapped, its names
// being the mapped vocabulary. It has no events, so nothing of it is
// latched (see `PressLatch`).
enum Pad {
  Mapped { pad: Gamepad, raw_back: Option<Joystick> },
  Raw(Joystick),
  Synthetic(SyntheticPad),
}

// SDL_GAMEPAD_BUTTON_BACK: on the Android joystick driver, raw button
// indices are the gamepad-button enum values, for a pad whose mapping does
// not say otherwise.
const RAW_BACK_INDEX: u32 = 4;

/// `mapping` with the Back key as "back", or None when it needs no change.
/// Android only: for a device with a Back key and no B button, a TV remote,
/// SDL's auto-mapping binds the Back key to "b", for UI navigation by "b"
/// (SDL_CreateMappingForAndroidGamepad). Here the raw Back button is the back
/// trigger already (see `Gamepads::take_back_edge`), so one press would be a
/// back and an "east" too, and an app that goes back on "east" would go back
/// twice. The snapshot names the button for what it is.
#[cfg(any(target_os = "android", test))]
pub(crate) fn back_as_back(mapping: &str) -> Option<String> {
  let as_b = format!("b:b{RAW_BACK_INDEX}");
  let as_back = format!("back:b{RAW_BACK_INDEX}");
  if !mapping.split(',').any(|entry| entry == as_b) {
    return None;
  }
  let entries: Vec<&str> =
    mapping.split(',').map(|entry| if entry == as_b { as_back.as_str() } else { entry }).collect();
  Some(entries.join(","))
}

/// Whether `mapping` has no entry for the raw Back button. With one, the
/// mapping says what the button is, and it is not Back for every pad: SDL's
/// Android database has pads whose left stick clicks as that index.
#[cfg(any(target_os = "android", test))]
pub(crate) fn raw_back_unmapped(mapping: &str) -> bool {
  let raw = format!("b{RAW_BACK_INDEX}");
  !mapping.split(',').any(|entry| entry.split_once(':').is_some_and(|(_, source)| source == raw))
}

impl Pad {
  fn id(&self) -> u32 {
    match self {
      Pad::Mapped { pad, .. } => pad.id().ok().map_or(0, JoystickId::raw),
      Pad::Raw(joystick) => joystick.id().raw(),
      Pad::Synthetic(pad) => pad.id,
    }
  }

  fn is_synthetic(&self) -> bool {
    matches!(self, Pad::Synthetic(_))
  }

  fn state(&self) -> GamepadState {
    match self {
      Pad::Synthetic(pad) => GamepadState {
        id: pad.id,
        name: pad.name.clone(),
        buttons: pad.buttons.clone(),
        axes: pad.axes.clone(),
        mapped: true,
      },
      Pad::Mapped { pad, .. } => GamepadState {
        id: self.id(),
        name: pad.name().unwrap_or_default(),
        // The full truth, including "back": that button doubles as the
        // client-owned back trigger (see take_back_edge), but the snapshot
        // stays faithful - consumers get facts, the back event carries the
        // intent.
        buttons: BUTTONS.iter().copied().filter(|&b| pad.button(b)).map(button_name).collect(),
        axes: AXES.iter().map(|&(axis, name)| (name, axis_value(pad.axis(axis)))).collect(),
        mapped: true,
      },
      Pad::Raw(joystick) => {
        let mut buttons: Vec<&'static str> = Vec::new();
        let mut press = |name: &'static str| {
          if !buttons.contains(&name) {
            buttons.push(name);
          }
        };
        for i in 0..joystick.num_buttons() {
          if joystick.button(i).unwrap_or(false) {
            if let Some(name) = raw_button_name(i) {
              press(name);
            }
          }
        }
        if joystick.num_hats() > 0 {
          if let Ok(hat) = joystick.hat(0) {
            for name in hat_names(hat) {
              press(name);
            }
          }
        }
        let axes = (0..joystick.num_axes())
          .filter_map(|i| {
            let name = *RAW_AXES.get(i as usize)?;
            Some((name, axis_value(joystick.axis(i).unwrap_or(0))))
          })
          .collect();
        GamepadState { id: self.id(), name: joystick.name(), buttons, axes, mapped: false }
      }
    }
  }
}

/// The press latch: the button presses the pump's events reported since the
/// last read, so a press is never lost between two reads of the pads. The
/// pads are read once per wait, and a down and an up that come out of one
/// read leave the level "released"; the latch keeps the down. Two reads
/// take from it:
///
/// - the snapshot (`merge`): a slot's latched names join its level-read
///   buttons once, and the answer says whether one of them was not held at
///   the level any more, so the table stays dirty and the released state
///   follows in the next snapshot;
/// - the back edge (`back_edge`): a latched back press is an edge even when
///   the level is up again, or when the button was released and pressed
///   again between two reads; without one, the edge is the level's rise, as
///   for a back button already held when its pad connects.
///
/// The level and the events are two channels. SDL sets a button's level
/// before it queues its event, and on Android's own driver it does so on the
/// Java thread, so a read can find the level of a press whose down event comes
/// out of a later wait (and a pad that connects with back held reads it at
/// its open). So the latch keeps whether a back press is in progress: the
/// first back down event, or a rise of a physical pad's back level, starts
/// one; a back up event ends it. Only the down event that starts a press
/// is latched; a down event while one is in progress is that press's own, or
/// a second pad's in the same press, and is dropped. The press after a
/// release is latched and is a second edge however the drains split them.
///
/// The mute clears the presses (`clear`), and the table latches nothing
/// while muted; a back up event reaches the latch muted too. Axes are not
/// latched: they stay level-read.
#[derive(Default)]
pub(crate) struct PressLatch {
  // Per slot, the names pressed since the last snapshot, each once.
  pressed: Vec<Vec<&'static str>>,
  // A back press since the last back edge read.
  back: bool,
  // The back level at the last back edge read.
  back_down: bool,
  // A physical back press is in progress: started by its first down event
  // or by the rise of the physical level, ended by a back up event.
  back_in_progress: bool,
}

impl PressLatch {
  /// A down event of `name` on the pad in `slot`.
  pub(crate) fn press(&mut self, slot: usize, name: &'static str) {
    if slot >= self.pressed.len() {
      self.pressed.resize_with(slot + 1, Vec::new);
    }
    let names = &mut self.pressed[slot];
    if !names.contains(&name) {
      names.push(name);
    }
  }

  /// A down event of a pad's back button: latched when it starts a press,
  /// which is then in progress; dropped while one is in progress already
  /// (see the type).
  pub(crate) fn press_back(&mut self) {
    if !self.back_in_progress {
      self.back = true;
      self.back_in_progress = true;
    }
  }

  /// An up event of a pad's back button: the press is over, so the next
  /// down event starts a new press.
  pub(crate) fn release_back(&mut self) {
    self.back_in_progress = false;
  }

  /// The pad in `slot` is gone: its presses go with it.
  pub(crate) fn forget(&mut self, slot: usize) {
    if let Some(names) = self.pressed.get_mut(slot) {
      names.clear();
    }
  }

  /// Drop every press (the mute). The back level is kept, so a back button
  /// held across the mute is no edge when it lifts, and so is the press in
  /// progress, whose down events can still come and are its own.
  pub(crate) fn clear(&mut self) {
    self.pressed.iter_mut().for_each(Vec::clear);
    self.back = false;
  }

  /// Add the presses latched for `slot` to `buttons`, the slot's
  /// level-read buttons, and drop them from the latch. True when one of
  /// them was not in `buttons`: a press already released, whose released
  /// state the next snapshot must carry.
  pub(crate) fn merge(&mut self, slot: usize, buttons: &mut Vec<&'static str>) -> bool {
    let Some(names) = self.pressed.get_mut(slot) else {
      return false;
    };
    let mut released = false;
    for name in names.drain(..) {
      if !buttons.contains(&name) {
        buttons.push(name);
        released = true;
      }
    }
    released
  }

  /// The back edge for the back levels read now, of the physical pads
  /// (`physical`) and of the synthetic ones (`synthetic`, which have no
  /// events): a latched back press, or the rise of the two levels together
  /// since the last read. Takes the latched press; a physical rise with
  /// nothing latched starts a press in progress (see the type).
  pub(crate) fn back_edge(&mut self, physical: bool, synthetic: bool) -> bool {
    let down = physical || synthetic;
    let latched = std::mem::take(&mut self.back);
    let rose = down && !self.back_down;
    if rose && !latched && physical {
      self.back_in_progress = true;
    }
    self.back_down = down;
    latched || rose
  }
}

// Opened pads in stable slots (web Gamepad API style): a pad keeps its
// index for its whole connection, disconnecting leaves a hole, and the next
// connect fills the lowest free slot. Stable indices are what lets a game
// keep "player 2" attached to the same physical pad across the session.
//
// SDL reads the pads only when it is asked to: the platform turns SDL's own
// update in its pump off and calls `update` once per wait, after the block
// and before the drain, so the events an update pushes come out of the same
// wait (see `Platform::init` and `Platform::wait`).
//
// Everything is driven by the Joy* event family: gamepad events are
// synthesized from joystick events (SDL_GamepadEventWatcher), so joystick
// events cover mapped and unmapped devices alike, and SDL emits Added events
// for already-connected devices when the subsystem initializes, so
// open-on-Added covers initial population too. The snapshot reads each
// pad's level when it is taken, with the button presses the events
// reported since the last snapshot latched on top (`PressLatch`): a down
// and an up that come out of one update are one pressed snapshot, then a
// released one.
//
// The slots do not need SDL to hold synthetic pads: a table made with
// `synthetic` has no subsystems and seats those alone, which is what a host
// with no device loop (a stepped test host) drives its pads through, with
// the same commands, snapshot and back edge.
pub struct Gamepads {
  // SDL's pad and joystick subsystems; None on a table of synthetic pads.
  sdl: Option<(GamepadSubsystem, JoystickSubsystem)>,
  slots: Vec<Option<Pad>>,
  dirty: bool,
  // The button presses since the last snapshot and back edge read, the
  // back level as last read, and whether a back press is in progress.
  latch: PressLatch,
  // The dev-tool user-input mute (an agent measuring or testing; the
  // embedder's loop sets it, see set_muted). Pad state is level-read, so the mute cannot drop events the
  // way the key/pointer path does: instead, entering it emits one neutral
  // state (every pad still listed, nothing pressed, sticks at rest) - the
  // pad version of "releases still pass" - and nothing more until it lifts,
  // when the real state goes out again. Entering it clears the latch, and
  // nothing is latched while it holds. No back edge while muted. Synthetic
  // pads are the dev tools' own input and pass through the mute, as the
  // injected key and pointer events do.
  muted: bool,
  // Instance ids handed to synthetic pads, from SYNTHETIC_ID_BASE up.
  next_synthetic_id: u32,
}

impl Gamepads {
  /// A table that seats synthetic pads only (see the struct).
  pub fn synthetic() -> Gamepads {
    Gamepads {
      sdl: None,
      slots: Vec::new(),
      dirty: false,
      latch: PressLatch::default(),
      muted: false,
      next_synthetic_id: SYNTHETIC_ID_BASE,
    }
  }

  #[cfg(feature = "window")]
  pub(crate) fn new(sdl: &sdl3::Sdl) -> Option<Gamepads> {
    let gamepad = match sdl.gamepad() {
      Ok(subsystem) => subsystem,
      Err(e) => {
        log::warn!("[ore] gamepad subsystem unavailable: {e}");
        return None;
      }
    };
    let joystick = match sdl.joystick() {
      Ok(subsystem) => subsystem,
      Err(e) => {
        log::warn!("[ore] joystick subsystem unavailable: {e}");
        return None;
      }
    };
    Some(Gamepads {
      sdl: Some((gamepad, joystick)),
      slots: Vec::new(),
      dirty: false,
      latch: PressLatch::default(),
      muted: false,
      next_synthetic_id: SYNTHETIC_ID_BASE,
    })
  }

  /// Apply a synthetic-pad command (the dev tools' GamepadCommand). A slot that
  /// holds a physical pad, or none, is an error for Set and Disconnect;
  /// Connect into a taken slot is too. Any change marks the state dirty,
  /// so the next snapshot carries it.
  pub fn apply(&mut self, cmd: GamepadCommand) -> Result<(), String> {
    match cmd {
      GamepadCommand::Connect { slot, name } => {
        let slot = match slot {
          Some(i) => {
            if self.slots.get(i).is_some_and(Option::is_some) {
              return Err(format!("slot {i} is taken"));
            }
            i
          }
          None => self.slots.iter().position(Option::is_none).unwrap_or(self.slots.len()),
        };
        if slot >= self.slots.len() {
          self.slots.resize_with(slot + 1, || None);
        }
        let id = self.next_synthetic_id;
        self.next_synthetic_id += 1;
        log::info!("[ore] pad connected (synthetic): {name} in slot {slot}");
        self.slots[slot] = Some(Pad::Synthetic(SyntheticPad { id, name, buttons: Vec::new(), axes: Vec::new() }));
      }
      GamepadCommand::Set { slot, buttons, axes } => {
        let pad = self.synthetic_mut(slot)?;
        pad.buttons = buttons;
        pad.axes = axes;
      }
      GamepadCommand::Disconnect { slot } => {
        self.synthetic_mut(slot)?;
        self.slots[slot] = None;
      }
    }
    self.dirty = true;
    Ok(())
  }

  fn synthetic_mut(&mut self, slot: usize) -> Result<&mut SyntheticPad, String> {
    match self.slots.get_mut(slot) {
      Some(Some(Pad::Synthetic(pad))) => Ok(pad),
      Some(Some(_)) => Err(format!("slot {slot} holds a physical pad")),
      _ => Err(format!("slot {slot} holds no synthetic pad")),
    }
  }

  /// Read the pads: SDL's joystick update, which runs every pad driver's
  /// update and its device detection and pushes the pad events of what
  /// changed. The platform's wait calls it once per call (see the struct).
  /// Nothing on a table of synthetic pads.
  // Called by the pump, which waits behind the `window` feature.
  #[cfg_attr(not(feature = "window"), allow(dead_code))]
  pub(crate) fn update(&self) {
    if let Some((_, joystick)) = &self.sdl {
      joystick.update();
    }
  }

  /// Whether a pad SDL opened (not a synthetic one) is connected.
  #[cfg_attr(not(feature = "window"), allow(dead_code))]
  pub(crate) fn physical_open(&self) -> bool {
    self.slots.iter().flatten().any(|pad| !pad.is_synthetic())
  }

  // Track connection changes, mark state dirty on any pad activity and
  // latch the button presses (see `PressLatch`): the gamepad button events
  // of a mapped pad, the joystick button and hat events of a raw one, and
  // the back button's up events of a mapped pad. The other payloads are
  // ignored: the snapshot re-reads current state from the open handles,
  // which cannot drift from SDL's view.
  // Fed by the pump, which waits behind the `window` feature.
  #[cfg_attr(not(feature = "window"), allow(dead_code))]
  pub(crate) fn handle_event(&mut self, e: &SdlEvent) {
    match e {
      SdlEvent::JoyDeviceAdded { which, .. } => {
        if self.slot_of(which.raw()).is_some() {
          return; // already open (SDL can re-announce)
        }
        let Some((gamepad, joystick)) = &mut self.sdl else {
          return;
        };
        let id = *which;
        #[cfg(target_os = "android")]
        let raw_back = {
          let mapping = gamepad.mapping_for_id(id).unwrap_or_default();
          match back_as_back(&mapping).map(|corrected| gamepad.set_mapping(id, &corrected)) {
            // The back edge must not go with it.
            Some(Err(e)) => {
              log::warn!("[ore] pad mapping not corrected, its back button reads as east: {e}");
              true
            }
            _ => raw_back_unmapped(&mapping),
          }
        };
        #[cfg(not(target_os = "android"))]
        let raw_back = false;
        let opened = if gamepad.is_gamepad(id) {
          let raw_back = if raw_back { joystick.open(id).ok() } else { None };
          gamepad.open(id).map(|pad| Pad::Mapped { pad, raw_back }).map_err(|e| e.to_string())
        } else {
          joystick.open(id).map(Pad::Raw).map_err(|e| e.to_string())
        };
        match opened {
          Ok(pad) => {
            let kind = match &pad {
              Pad::Mapped { .. } => "mapped",
              Pad::Raw(_) => "raw",
              Pad::Synthetic(_) => "synthetic",
            };
            log::info!("[ore] pad connected ({kind}): {}", pad.state().name);
            let free = self.slots.iter().position(|s| s.is_none());
            match free {
              Some(i) => self.slots[i] = Some(pad),
              None => self.slots.push(Some(pad)),
            }
            self.dirty = true;
          }
          Err(err) => log::warn!("[ore] pad open failed: {err}"),
        }
      }
      SdlEvent::JoyDeviceRemoved { which, .. } => {
        if let Some(i) = self.slot_of(which.raw()) {
          self.slots[i] = None;
          self.latch.forget(i);
          self.dirty = true;
        }
      }
      // Muted, activity is not news: the neutral state already went out,
      // and nothing is latched.
      SdlEvent::JoyButtonDown { which, button_idx, .. } if !self.muted => {
        self.dirty = true;
        let Some(slot) = self.slot_of(which.raw()) else { return };
        let index = u32::from(*button_idx);
        match &self.slots[slot] {
          Some(Pad::Raw(_)) => {
            if let Some(name) = raw_button_name(index) {
              self.latch.press(slot, name);
            }
          }
          // The back button that a pad's mapping lacks, for the back edge
          // only (see `Pad`); its other joystick buttons come as gamepad
          // events.
          Some(Pad::Mapped { raw_back: Some(_), .. }) if index == RAW_BACK_INDEX => self.latch.press_back(),
          _ => {}
        }
      }
      SdlEvent::JoyHatMotion { which, hat_idx, state, .. } if !self.muted => {
        self.dirty = true;
        let Some(slot) = self.slot_of(which.raw()) else { return };
        // Hat 0 only, the hat a raw pad's snapshot folds into the dpad.
        if *hat_idx == 0 && matches!(self.slots[slot], Some(Pad::Raw(_))) {
          for name in hat_names(*state) {
            self.latch.press(slot, name);
          }
        }
      }
      SdlEvent::GamepadButtonDown { which, button, .. } if !self.muted => {
        self.dirty = true;
        let Some(slot) = self.slot_of(which.raw()) else { return };
        if !matches!(self.slots[slot], Some(Pad::Mapped { .. })) {
          return;
        }
        // The buttons a mapped snapshot reports (BUTTONS), and the back edge.
        if BUTTONS.contains(button) {
          self.latch.press(slot, button_name(*button));
        }
        if *button == Button::Back {
          self.latch.press_back();
        }
      }
      // The back button's up events reach the latch muted too: each ends
      // the back press in progress (see `PressLatch`).
      SdlEvent::GamepadButtonUp { which, button: Button::Back, .. } => {
        if self.is_mapped(which.raw()) {
          self.latch.release_back();
        }
      }
      SdlEvent::JoyButtonUp { which, button_idx, .. } => {
        // The back button that a pad's mapping lacks (see the down arm).
        let slot = self.slot_of(which.raw()).and_then(|slot| self.slots[slot].as_ref());
        if u32::from(*button_idx) == RAW_BACK_INDEX && matches!(slot, Some(Pad::Mapped { raw_back: Some(_), .. })) {
          self.latch.release_back();
        }
        if !self.muted {
          self.dirty = true;
        }
      }
      SdlEvent::JoyAxisMotion { .. } if !self.muted => {
        self.dirty = true;
      }
      _ => {}
    }
  }

  // Whether the pad with instance id `id` is open as a mapped pad.
  fn is_mapped(&self, id: u32) -> bool {
    self.slot_of(id).is_some_and(|slot| matches!(self.slots[slot], Some(Pad::Mapped { .. })))
  }

  // One snapshot per main-loop iteration, however many pad events arrived:
  // analog sticks can emit several motion events per frame and each JS emit
  // crosses the runtime boundary. Each pad's level, with its presses
  // latched since the last snapshot on top (see `PressLatch`); when one of
  // those was already released, the table stays dirty, so the next
  // snapshot carries the release.
  pub fn take_snapshot_if_dirty(&mut self) -> Option<Vec<Option<GamepadState>>> {
    if !self.dirty {
      return None;
    }
    let mut pads = self.snapshot();
    let mut released = false;
    for (slot, state) in pads.iter_mut().enumerate() {
      if let Some(pad) = state {
        released |= self.latch.merge(slot, &mut pad.buttons);
      }
    }
    self.dirty = released;
    if self.muted {
      for (state, slot) in pads.iter_mut().zip(&self.slots) {
        let Some(pad) = state else { continue };
        if slot.as_ref().is_some_and(Pad::is_synthetic) {
          continue;
        }
        pad.buttons.clear();
        for axis in &mut pad.axes {
          axis.1 = 0.0;
        }
      }
    }
    Some(pads)
  }

  /// Apply the user-input mute (see `muted`). A change in either direction
  /// marks the state dirty: entering sends the neutral state, leaving the
  /// real one. Entering clears the latched presses.
  pub fn set_muted(&mut self, muted: bool) {
    if muted != self.muted {
      self.muted = muted;
      self.dirty = true;
      if muted {
        self.latch.clear();
      }
    }
  }

  /// Every slot's pad state now, a None hole for a free slot.
  pub fn snapshot(&self) -> Vec<Option<GamepadState>> {
    self.slots.iter().map(|slot| slot.as_ref().map(Pad::state)).collect()
  }

  /// The gamepad "back" (select) button is a client-owned back trigger, the
  /// pad-side sibling of AC_BACK on the key path: a press edge on any mapped
  /// pad becomes the embedder's back request. The snapshot still lists the
  /// button (see Pad::state): consumers get the facts, the back event
  /// carries the intent. Mapped pads only: on a raw HID pad "back" is a
  /// positional guess, too uncertain to hang an exit-the-app intent on.
  /// The edge is a back press latched since the last call (see
  /// `PressLatch`), so a press shorter than one read of the pads is still
  /// one request, or the rise of the back level, read now; holding is one
  /// request, and a press the rise reported is not one again when its down
  /// event comes out of a later wait. On Android the back button of a pad
  /// whose mapping lacks it counts too (see the Pad doc comment). Muted, no
  /// physical press is an edge; a synthetic one is.
  pub fn take_back_edge(&mut self) -> bool {
    let physical = self.slots.iter().flatten().any(|p| match p {
      Pad::Mapped { pad, raw_back } => {
        pad.button(Button::Back)
          || raw_back.as_ref().is_some_and(|joystick| joystick.button(RAW_BACK_INDEX).unwrap_or(false))
      }
      Pad::Raw(_) | Pad::Synthetic(_) => false,
    });
    // A synthetic back is the dev tools' own request and passes the mute.
    let synthetic = self.slots.iter().flatten().any(|p| match p {
      Pad::Synthetic(pad) => pad.buttons.contains(&"back"),
      _ => false,
    });
    // Level tracking continues while muted, so a press held across the mute
    // is still one request, never an edge on the way out.
    let edge = self.latch.back_edge(physical, synthetic);
    edge && (!self.muted || synthetic)
  }

  fn slot_of(&self, id: u32) -> Option<usize> {
    self.slots.iter().position(|s| s.as_ref().is_some_and(|p| p.id() == id))
  }
}
