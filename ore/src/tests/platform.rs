use crate::platform::link_from_drop;

#[test]
fn custom_scheme_is_a_link() {
  assert_eq!(link_from_drop("myapp://settings/theme").as_deref(), Some("myapp://settings/theme"));
  assert_eq!(link_from_drop("com.example.app:/item/42").as_deref(), Some("com.example.app:/item/42"));
  assert_eq!(link_from_drop("https://example.com/x").as_deref(), Some("https://example.com/x"));
}

#[test]
fn file_paths_are_not_links() {
  assert_eq!(link_from_drop("/home/user/file.txt"), None);
  assert_eq!(link_from_drop("C:\\Users\\file.txt"), None);
  assert_eq!(link_from_drop("file.txt"), None);
  assert_eq!(link_from_drop(""), None);
}

#[test]
fn malformed_schemes_are_not_links() {
  assert_eq!(link_from_drop("1abc://x"), None);
  assert_eq!(link_from_drop("my app://x"), None);
  assert_eq!(link_from_drop(":no-scheme"), None);
}

mod translate_app {
  use crate::event::PlatformEvent;
  use crate::platform::translate_app::translate;
  use sdl3::event::Event;

  #[test]
  fn quit_is_quit() {
    assert!(matches!(translate(&Event::Quit { timestamp: 0 }), Some(PlatformEvent::Quit)));
  }

  // SDL never queues its app events (they reach the lifecycle watch
  // only), so the pump translates none of them.
  #[test]
  fn app_transitions_are_not_translated() {
    assert!(translate(&Event::AppTerminating { timestamp: 0 }).is_none());
    assert!(translate(&Event::AppDidEnterBackground { timestamp: 0 }).is_none());
    assert!(translate(&Event::AppDidEnterForeground { timestamp: 0 }).is_none());
    assert!(translate(&Event::AppWillEnterForeground { timestamp: 0 }).is_none());
  }

  #[test]
  fn dropped_link_is_a_link_and_a_path_is_nothing() {
    let link = Event::DropFile { timestamp: 0, window_id: 0, filename: "myapp://settings".to_string() };
    assert!(matches!(translate(&link), Some(PlatformEvent::Link { link }) if link == "myapp://settings"));
    let path = Event::DropFile { timestamp: 0, window_id: 0, filename: "/home/user/file.txt".to_string() };
    assert!(translate(&path).is_none());
  }
}

// A window moved to another display may change the display facts. The
// event is built from SDL's raw one, as the pump receives it, so a binding
// that hands SDL's window-display event over as `Unknown` fails here.
#[cfg(feature = "window")]
#[test]
fn a_window_on_another_display_may_change_the_display_facts() {
  use crate::platform::display_facts_may_change;
  use sdl3::sys::events::{SDL_Event, SDL_EVENT_WINDOW_DISPLAY_CHANGED};
  // SAFETY: SDL_Event is a C union of plain integer structs, for which all
  // zeroes is a valid value of every member.
  let mut raw: SDL_Event = unsafe { std::mem::zeroed() };
  raw.window.r#type = SDL_EVENT_WINDOW_DISPLAY_CHANGED;
  // SAFETY: `raw` is a complete window event (its type set, the window and
  // data zero), the shape SDL hands the pump.
  let event = unsafe { sdl3::event::Event::from_ll(raw) };
  assert!(display_facts_may_change(&event), "{event:?}");
}
