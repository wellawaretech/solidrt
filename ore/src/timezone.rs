//! The local zone: its UTC offset at an instant as the JavaScript engine's
//! `Date` reads it (`local_offset_at`), and the zone's name as the platform
//! spells it, where it names one (`local_zone_name`).
//!
//! The offset is the C library's: `localtime_r`'s `tm_gmtoff` on Unix, the
//! call QuickJS-ng's `Date` makes (`getTimezoneOffset` in quickjs.c), with
//! its clamp of the instant to a 32-bit `time_t` where `time_t` has 32
//! bits; on Windows `GetTimeZoneInformation`, as QuickJS-ng reads it: the
//! bias of the present moment, whatever the date (its known limit,
//! okf/upstream/quickjs-ng-windows-date-offset-ignores-the-date.md). So
//! the local zone and `Date` agree for every `TZ` form, and across a
//! change of the system zone where the C library follows one: they read
//! the same thing. No `tzset` of our own: `localtime_r` initialises the
//! zone itself on glibc, macOS and bionic, as it does for the engine.
//!
//! The name is a best effort for display: `TZ` on Unix when it names a
//! zone or a zone file (the part after a `zoneinfo` component, through the
//! file's links, a leading `posix/` or `right/` dropped), else the
//! platform's own setting through `iana-time-zone` (the `/etc/localtime`
//! link or `/etc/timezone` on Linux, `CFTimeZoneCopySystem` on macOS and
//! iOS, `persist.sys.timezone` on Android, Windows' zone in IANA form).
//! The caller checks a name against the offsets before it uses it.
//!
//! The name follows a change exactly as far as the C library's offsets
//! do. glibc's `localtime_r` reads the zone once per process
//! (`tzset_internal` with `always` false) and never again, so on glibc the
//! name is read once and kept: read again, it could only drift from the
//! offsets. musl's `localtime_r` reads the zone again only when the `TZ`
//! value changes (`do_tzset` compares it with the last one; unset is
//! `/etc/localtime`, whose file it does not watch), so on musl the name is
//! read again only then. Elsewhere (macOS, iOS, Android, Windows) the
//! platform follows a change by itself, and so does the name: read again
//! on macOS and Windows when a cheap key of the setting changes (the
//! `/etc/localtime` link, Windows' zone key name), on every call on iOS
//! and Android. Where other code in the process makes the C library read
//! the zone again (a `tzset()` or a `localtime()` call on glibc), the
//! offsets move and the kept name does not; the caller's check of the
//! name against the offsets then names the zone by its offset.

/// The local zone's offset from UTC at `epoch_seconds`, in seconds east,
/// as the engine's `Date` reads it; 0 where the C library gives none.
pub fn local_offset_at(epoch_seconds: i64) -> i32 {
  #[cfg(unix)]
  {
    unix_offset(epoch_seconds)
  }
  #[cfg(windows)]
  {
    let _ = epoch_seconds;
    windows_offset()
  }
}

/// Whether `local_offset_at` follows its instant: true where the C library
/// gives the offset at the date asked for; false on Windows, where it is
/// the present offset for every date, as the engine's `Date` reads it
/// (okf/upstream/quickjs-ng-windows-date-offset-ignores-the-date.md).
pub fn offset_follows_date() -> bool {
  cfg!(unix)
}

#[cfg(unix)]
fn unix_offset(epoch_seconds: i64) -> i32 {
  // QuickJS-ng clamps the instant to the range of a 32-bit time_t where
  // time_t has 32 bits (armeabi-v7a); so does this, to read the same.
  let time = if std::mem::size_of::<libc::time_t>() == std::mem::size_of::<i32>() {
    epoch_seconds.clamp(i64::from(i32::MIN), i64::from(i32::MAX))
  } else {
    epoch_seconds
  };
  // In range by the clamp where time_t has 32 bits; the same type
  // elsewhere.
  let time = time as libc::time_t;
  // SAFETY: an all-zero `tm` is a valid value of the plain C struct.
  let mut tm: libc::tm = unsafe { std::mem::zeroed() };
  // SAFETY: both pointers are valid for the call; localtime_r is the
  // reentrant form and writes only `tm`.
  let result = unsafe { libc::localtime_r(&time, &mut tm) };
  if result.is_null() {
    return 0;
  }
  i32::try_from(tm.tm_gmtoff).unwrap_or(0)
}

/// GetTimeZoneInformation's answer for daylight saving time
/// (TIME_ZONE_ID_DAYLIGHT, winnt.h), the case where QuickJS-ng adds the
/// daylight bias.
#[cfg(windows)]
const TIME_ZONE_ID_DAYLIGHT: u32 = 2;

#[cfg(windows)]
fn windows_offset() -> i32 {
  use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_ID_INVALID, TIME_ZONE_INFORMATION};
  /// The seconds of a minute: the bias is in minutes west.
  const SECONDS_PER_MINUTE: i32 = 60;
  // SAFETY: an all-zero TIME_ZONE_INFORMATION is a valid value of the
  // plain C struct, and the call writes only it.
  let mut info: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
  // SAFETY: `info` is valid for the call.
  let id = unsafe { GetTimeZoneInformation(&mut info) };
  if id == TIME_ZONE_ID_INVALID {
    return 0;
  }
  let bias = if id == TIME_ZONE_ID_DAYLIGHT { info.Bias + info.DaylightBias } else { info.Bias };
  -bias * SECONDS_PER_MINUTE
}

/// The local zone's name as the platform spells it, `None` where it names
/// none. A display hint: it may name a zone whose rules are not the C
/// library's (a stale `/etc/timezone`), which the caller checks.
pub fn local_zone_name() -> Option<String> {
  // glibc: read once, as its localtime_r reads the zone once.
  #[cfg(all(unix, target_env = "gnu"))]
  {
    static PINNED: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    PINNED.get_or_init(read_zone_name).clone()
  }
  // musl: read again when TZ changes, as its localtime_r does.
  #[cfg(all(unix, target_env = "musl"))]
  {
    static LAST: Keyed<Option<std::ffi::OsString>> = std::sync::Mutex::new(None);
    keyed(&LAST, Some(std::env::var_os("TZ")))
  }
  // macOS and Windows follow a change themselves, and their name read is
  // costly (a CoreFoundation reset and copy; a WinRT Calendar), so it is
  // made again only when a cheap key of the setting changes.
  #[cfg(any(target_os = "macos", windows))]
  {
    static LAST: Keyed<ZoneKey> = std::sync::Mutex::new(None);
    keyed(&LAST, zone_key())
  }
  // iOS and Android: read on every call (Android's is a property read).
  #[cfg(not(any(all(unix, any(target_env = "gnu", target_env = "musl")), target_os = "macos", windows)))]
  {
    read_zone_name()
  }
}

/// The last key of the zone setting and the name read for it.
#[cfg(any(all(unix, target_env = "musl"), target_os = "macos", windows))]
type Keyed<K> = std::sync::Mutex<Option<(K, Option<String>)>>;

/// The name, read again only when `key` differs from the last one; read
/// every time where there is no key.
#[cfg(any(all(unix, target_env = "musl"), target_os = "macos", windows))]
fn keyed<K: PartialEq>(last: &Keyed<K>, key: Option<K>) -> Option<String> {
  use std::sync::PoisonError;
  let Some(key) = key else {
    return read_zone_name();
  };
  if let Some((seen, name)) = &*last.lock().unwrap_or_else(PoisonError::into_inner) {
    if *seen == key {
      return name.clone();
    }
  }
  let name = read_zone_name();
  *last.lock().unwrap_or_else(PoisonError::into_inner) = Some((key, name.clone()));
  name
}

/// macOS: the system zone setting is the `/etc/localtime` link, which
/// CoreFoundation reads; with `TZ` set the name is `TZ`'s (no key).
#[cfg(target_os = "macos")]
type ZoneKey = std::path::PathBuf;

#[cfg(target_os = "macos")]
fn zone_key() -> Option<ZoneKey> {
  if std::env::var_os("TZ").is_some() {
    return None;
  }
  std::fs::read_link("/etc/localtime").ok()
}

/// Windows: the zone's key name (`W. Europe Standard Time`), which changes
/// with the setting.
#[cfg(windows)]
type ZoneKey = [u16; WINDOWS_KEY_NAME_LEN];

/// The UTF-16 units of `DYNAMIC_TIME_ZONE_INFORMATION::TimeZoneKeyName`.
#[cfg(windows)]
const WINDOWS_KEY_NAME_LEN: usize = 128;

#[cfg(windows)]
fn zone_key() -> Option<ZoneKey> {
  use windows_sys::Win32::System::Time::{
    GetDynamicTimeZoneInformation, DYNAMIC_TIME_ZONE_INFORMATION, TIME_ZONE_ID_INVALID,
  };
  // SAFETY: an all-zero DYNAMIC_TIME_ZONE_INFORMATION is a valid value of
  // the plain C struct, and the call writes only it.
  let mut info: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
  // SAFETY: `info` is valid for the call.
  let id = unsafe { GetDynamicTimeZoneInformation(&mut info) };
  (id != TIME_ZONE_ID_INVALID).then_some(info.TimeZoneKeyName)
}

/// The platform's zone name, read now.
fn read_zone_name() -> Option<String> {
  #[cfg(unix)]
  if let Some(value) = std::env::var_os("TZ") {
    return tz_name(value.to_str()?, &|path| std::fs::read_link(path).ok());
  }
  iana_time_zone::get_timezone().ok()
}

/// The universal zone, which an empty `TZ` selects.
#[cfg(unix)]
const UTC: &str = "UTC";

/// The directory component of a zone database path: the zone's name is
/// the path after it (`/usr/share/zoneinfo/Europe/Amsterdam`).
#[cfg(unix)]
const ZONEINFO_COMPONENT: &str = "zoneinfo";

/// The subdirectories of a zone database that hold the same zones again
/// (without and with leap seconds); a name inside them is the zone's own.
#[cfg(unix)]
const ZONE_VARIANT_DIRS: &[&str] = &["posix/", "right/"];

/// The most symbolic links followed from a `TZ` path to its zone file.
#[cfg(unix)]
const LINK_HOPS_MAX: usize = 8;

/// The zone a path names: the part after its `zoneinfo` component, a
/// leading `posix/` or `right/` dropped.
#[cfg(unix)]
fn zone_of_path(path: &str) -> Option<String> {
  let mut components = path.split('/');
  if !components.by_ref().any(|component| component == ZONEINFO_COMPONENT) {
    return None;
  }
  let name = components.collect::<Vec<_>>().join("/");
  let name = ZONE_VARIANT_DIRS.iter().find_map(|dir| name.strip_prefix(dir)).unwrap_or(&name).to_string();
  (!name.is_empty()).then_some(name)
}

/// The name a `TZ` value gives: empty is UTC; a path names the zone after
/// its `zoneinfo` component, through its links (`read_link` reads one);
/// any other value is returned as it is (a name or a rule string, which
/// the caller checks). A leading `:` is dropped.
#[cfg(unix)]
pub(crate) fn tz_name(
  value: &str,
  read_link: &dyn Fn(&std::path::Path) -> Option<std::path::PathBuf>,
) -> Option<String> {
  let value = value.strip_prefix(':').unwrap_or(value);
  if value.is_empty() {
    return Some(UTC.to_string());
  }
  if !value.starts_with('/') {
    return Some(value.to_string());
  }
  let mut path = std::path::PathBuf::from(value);
  for _ in 0..=LINK_HOPS_MAX {
    if let Some(name) = path.to_str().and_then(zone_of_path) {
      return Some(name);
    }
    let target = read_link(&path)?;
    path = match path.parent() {
      Some(parent) if target.is_relative() => parent.join(target),
      _ => target,
    };
  }
  None
}
