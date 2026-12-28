//! The OS layer: every facility the platform provides, one contract each.
//!
//! `ore` is the platform boundary (okf/design/platform-layering.md). It
//! wraps SDL where SDL reaches and our own native code (JNI, Win32,
//! Objective-C, D-Bus) where it stops; SDL is its implementation detail.
//! It depends on nothing of ours, and names no scripting-engine types: the
//! hosts (lattice) and the marshalling (flux `ore_plugins/`) call it.
//!
//! The app entry (`app_entry`: where a program's main function runs, behind
//! UIKit's on iOS). The platform (`platform`: SDL's init and the hints that precede it, on
//! the host's main thread, the event pump's waker, the lifecycle watch and
//! the gamepads), the events the pump hands upward (`event`), on Android
//! the touch side channel (`touch`), the display's vsync source
//! (`display_vsync`, Android's Choreographer), the video plane beneath the
//! window (`video_plane`, Android's), the video codecs (`video_codec`: the
//! platform's decoders and encoders, MediaCodec on Android, and the
//! video encoder fact), the held redraw and its answer
//! (`redraw`, Android's surface asks), and the window-free facilities: the
//! main-thread bridge, the links (opening one, the app's own scheme
//! registration and its single-instance hand-off), the locale, the share
//! sheet, OS signals with their default action back after the last
//! listener (`signal`), haptic feedback (`haptics`), wakes (`wake`: the app woken at
//! a time, its schedule file and the OS's or a timer's arm), notifications
//! (`notify`: what the OS shows the person, now or at a time), services on
//! the local network (`discovery`: announcing one, and a live view of the
//! ones there), the clipboard, Android's content
//! providers (`content`), a file's identity (`file_id`), making a file that was
//! not there (`file_new`), replacing a file by a rename (`file_replace`), a file only its owner reads (`file_private`),
//! the audio devices
//! (`audio`: the playback device, the converter, the recording device),
//! the camera (`camera`), the user folders, the power state, thread
//! placement, the clocks (`time`: SDL's ticks and the monotonic clock the
//! video codecs release on), the system time zone (`timezone`, with
//! whether its offset follows the date), the log sink, the terminal (`tty`:
//! whether stdin is one, its lines or raw-mode keys, raw mode, and line
//! writes that break correctly in it), a child's process group (`child`: a
//! process group with a lifeline guard on Unix, a job object on Windows),
//! the allocator's return threshold (`heap`), the crash line (`crash`),
//! each facility's
//! availability (`availability`: available, unavailable or unknown, and its
//! changes through the pump), and the platform vocabulary of input,
//! display, gamepad and lifecycle types. Its window
//! part, behind the `window` feature (what needs SDL's video subsystem),
//! holds the pump's wait itself (`Platform::wait`: its translation reads
//! the window), the window (`window`: opening it with the headless chain,
//! its commands, cursors, text input, input device presence and the
//! screen keyboard inset), the GL surface and its context-loss recreation
//! (`gl_surface`, with where the GL libraries are, the preload of one a
//! host carries and what a loss takes with it), the system theme, the file
//! dialogs with their session (`dialog`), and the cursor and text input
//! vocabulary. On Android it publishes the JavaVM and the application
//! context (from the activity, or from the windowless entry), is the JNI
//! way into the context and the activity (`android`), and holds the
//! activity's natives beside the facility each one reports to. The app
//! lifecycle (`lifecycle`) carries the budget the platform gives a
//! quitting app (`QUIT_BUDGET`).

#[cfg(target_os = "android")]
pub mod android;
pub mod app_entry;
pub mod audio;
pub mod availability;
pub mod camera;
pub mod child;
pub mod clipboard;
pub mod content;
pub mod crash;
#[cfg(feature = "window")]
pub mod cursor;
#[cfg(feature = "window")]
pub mod dialog;
pub mod discovery;
pub mod display;
pub mod display_vsync;
pub mod event;
pub mod file_id;
pub mod file_new;
pub mod file_private;
pub mod file_replace;
pub mod folders;
pub mod gamepad;
#[cfg(feature = "window")]
pub mod gl_surface;
pub mod haptics;
pub mod heap;
pub mod input;
pub mod lifecycle;
pub mod link;
pub mod locale;
pub mod logging;
pub mod main_thread;
pub mod notify;
pub mod permission;
pub mod platform;
pub mod wake;
// The portal introspection (zbus), where the dialog and link probes reach
// the xdg-desktop-portal.
#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "android", target_os = "ios")))]
mod portal;
pub mod power;
pub mod redraw;
pub mod share;
pub mod signal;
#[cfg(feature = "window")]
pub mod text_input;
#[cfg(feature = "window")]
pub mod theme;
pub mod threads;
pub mod time;
pub mod timezone;
#[cfg(target_os = "android")]
pub mod touch;
pub mod tty;
pub mod video_codec;
pub mod video_plane;
#[cfg(feature = "window")]
pub mod window;

#[cfg(test)]
mod tests;

/// SDL's last error on this thread, as text. `sdl3::get_error` panics on
/// a message that is not UTF-8; this one replaces the bad bytes.
pub(crate) fn sdl_error() -> String {
  // SAFETY: SDL_GetError never returns null; the string it points to is
  // SDL's thread-local buffer, valid until the next SDL call on this
  // thread, and copied out before that.
  unsafe { std::ffi::CStr::from_ptr(sdl3::sys::error::SDL_GetError()) }.to_string_lossy().into_owned()
}
