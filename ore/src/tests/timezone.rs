// ore::timezone: the name a `TZ` value gives, and the host's own offset and
// name. Every test compiles on every OS; the `TZ` forms are Unix's.

use crate::timezone::{local_offset_at, local_zone_name, offset_follows_date};

/// 2026-01-02T12:00:00Z, in epoch seconds.
const WINTER_SECONDS: i64 = 1_767_355_200;
/// Half a year after WINTER_SECONDS, in seconds: the other side of a
/// daylight saving change.
const SUMMER_SECONDS: i64 = WINTER_SECONDS + 182 * 86_400;
/// The largest offset a zone has had: 26 hours either side bounds it.
const OFFSET_BOUND_SECONDS: i32 = 26 * 3600;

#[cfg(unix)]
mod tz {
  use std::path::{Path, PathBuf};

  use crate::timezone::tz_name;

  fn no_links(_: &Path) -> Option<PathBuf> {
    None
  }

  fn name(value: &str) -> Option<String> {
    tz_name(value, &no_links)
  }

  #[test]
  fn an_empty_tz_is_utc() {
    assert_eq!(name("").as_deref(), Some("UTC"));
    assert_eq!(name(":").as_deref(), Some("UTC"));
  }

  #[test]
  fn a_tz_name_or_rule_is_returned_as_it_is() {
    assert_eq!(name("Europe/Amsterdam").as_deref(), Some("Europe/Amsterdam"));
    assert_eq!(name(":Asia/Tokyo").as_deref(), Some("Asia/Tokyo"));
    assert_eq!(name("CET-1CEST").as_deref(), Some("CET-1CEST"));
  }

  #[test]
  fn a_tz_path_names_the_zone_after_zoneinfo_without_posix_or_right() {
    assert_eq!(name("/usr/share/zoneinfo/Europe/Amsterdam").as_deref(), Some("Europe/Amsterdam"));
    assert_eq!(name("/usr/share/zoneinfo/posix/Europe/Amsterdam").as_deref(), Some("Europe/Amsterdam"));
    assert_eq!(name("/usr/share/zoneinfo/right/Asia/Tokyo").as_deref(), Some("Asia/Tokyo"));
    assert_eq!(name("/usr/share/zoneinfo/"), None);
    assert_eq!(name("/opt/zone"), None);
  }

  #[test]
  fn a_tz_path_follows_its_links_to_a_zoneinfo_name() {
    let links = |path: &Path| -> Option<PathBuf> {
      match path.to_str()? {
        "/etc/localtime" => Some(PathBuf::from("/usr/share/zoneinfo/Asia/Tokyo")),
        "/opt/loop" => Some(PathBuf::from("/opt/loop")),
        _ => None,
      }
    };
    assert_eq!(tz_name("/etc/localtime", &links).as_deref(), Some("Asia/Tokyo"));
    assert_eq!(tz_name("/opt/loop", &links), None);
  }
}

#[test]
fn the_host_offset_is_bounded_and_the_name_is_a_name() {
  let offset = local_offset_at(WINTER_SECONDS);
  assert!(offset.abs() <= OFFSET_BOUND_SECONDS, "{offset}");
  if let Some(name) = local_zone_name() {
    assert!(!name.is_empty(), "{name:?}");
  }
}

// Windows reads the present offset for every date, and says so; Unix reads
// the offset at the date asked for.
#[test]
fn the_offset_follows_the_date_except_on_windows() {
  assert_eq!(offset_follows_date(), !cfg!(windows));
  if !offset_follows_date() {
    assert_eq!(local_offset_at(WINTER_SECONDS), local_offset_at(SUMMER_SECONDS));
  }
}
