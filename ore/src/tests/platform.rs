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
  fn quit_and_terminating_are_quit() {
    assert!(matches!(translate(&Event::Quit { timestamp: 0 }), Some(PlatformEvent::Quit)));
    assert!(matches!(translate(&Event::AppTerminating { timestamp: 0 }), Some(PlatformEvent::Quit)));
  }

  #[test]
  fn app_transitions_are_visibility() {
    assert!(matches!(
      translate(&Event::AppDidEnterBackground { timestamp: 0 }),
      Some(PlatformEvent::Visibility { visible: false })
    ));
    assert!(matches!(
      translate(&Event::AppDidEnterForeground { timestamp: 0 }),
      Some(PlatformEvent::Visibility { visible: true })
    ));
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
