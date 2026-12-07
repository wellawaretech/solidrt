//! The window-free part of the pump's translation, shared by both pumps
//! (`Platform::wait` with a window, `Platform::wait_windowless` without):
//! the app's quit and a dropped link, which need
//! no window to mean something, and the queued facts (availability and
//! permission changes) every wait drains.

use std::time::Instant;

use crate::event::PlatformEvent;

/// Quit to Quit; a DropFile whose payload is a link (`link_from_drop`) to
/// Link (SDL's drop path doubles as its URL delivery). Everything else
/// None. The app lifecycle is not here: SDL delivers its app events
/// (TERMINATING, WILL/DID_ENTER_BACKGROUND, WILL/DID_ENTER_FOREGROUND) to
/// event watchers only and never queues them, so they reach the embedder
/// through the lifecycle watch (`crate::lifecycle::Lifecycle`).
pub(crate) fn translate(sdl_event: &sdl3::event::Event) -> Option<PlatformEvent> {
  use sdl3::event::Event as SdlEvent;
  match sdl_event {
    SdlEvent::Quit { .. } => Some(PlatformEvent::Quit),
    SdlEvent::DropFile { filename, .. } => super::link_from_drop(filename).map(|link| PlatformEvent::Link { link }),
    _ => None,
  }
}

/// The queued availability and permission changes, oldest first, each
/// stamped `now`.
pub(crate) fn drain_facts(now: Instant) -> Vec<(PlatformEvent, Instant)> {
  let availability =
    crate::availability::drain().into_iter().map(|(facility, state)| PlatformEvent::Availability { facility, state });
  let permissions =
    crate::permission::drain().into_iter().map(|(permission, state)| PlatformEvent::Permission { permission, state });
  availability.chain(permissions).map(|e| (e, now)).collect()
}
