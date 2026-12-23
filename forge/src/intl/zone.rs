//! Time zones: an identifier resolved against the tz database (`resolve`),
//! the default zone, whose offsets are the C library's as the engine's
//! `Date` reads them (`default_zone`, over `ore::timezone`), and the offset
//! at an instant.
//!
//! The rules are jiff's, on the platform's tz database: the zoneinfo
//! directory on Linux and macOS, the concatenated tzdata file on Android,
//! and the bundled database where jiff finds no system one (Windows, iOS,
//! a host without tz data). `UTC` and its aliases need none. The
//! database opens on the first lookup.
//!
//! Each default zone reads the platform's name and the C library's
//! offsets again; the check of the name against the offsets, and the
//! lookup of a name, are made again only when those inputs change (a
//! memo of the last one each).

use std::sync::{Mutex, PoisonError};

use icu_time::zone::iana::{IanaParser, IanaParserExtended};
use icu_time::TimeZone;

use super::provider::Provider;
use super::{data_error, IntlError};

/// The identifier ECMA-402 names the universal zone by: the default where
/// the platform names no zone, and the primary identifier of `Etc/UTC`.
pub const UTC: &str = "UTC";
/// The identifiers ECMA-402 makes aliases of `UTC`.
const UTC_ALIASES: &[&str] = &["Etc/UTC", "Etc/GMT", "GMT"];
/// The seconds of a minute and the minutes of an hour: an offset
/// identifier, and `Date`'s offset, are whole minutes.
const SECONDS_PER_MINUTE: i32 = 60;
const MINUTES_PER_HOUR: i32 = 60;
/// The largest hour of an offset identifier (`+23:59`).
const OFFSET_HOURS_MAX: i32 = 23;
/// The digits of each field of an offset identifier (`+01:00`).
const OFFSET_FIELD_DIGITS: usize = 2;
/// The Gregorian calendar's cycle, in milliseconds: 400 years, 146,097
/// days, after which dates, weekdays and the yearly rules repeat. An
/// instant past jiff's range (years -9999 to 9999) takes the offset of the
/// instant whole cycles nearer, inside the range.
const GREGORIAN_CYCLE_MS: i64 = 146_097 * 86_400_000;
/// The milliseconds of a second.
const MS_PER_SECOND: i64 = 1000;
/// Half a year, in milliseconds: the default zone's name is checked
/// against the C library's offsets now and this far either side, so a
/// zone with daylight saving time shows both of its offsets.
const HALF_YEAR_MS: i64 = 182 * 86_400_000;
/// The instants the default zone's name is checked at: now and half a
/// year either side. On Windows now alone: there the C library's offset,
/// as the engine's `Date` reads it (`GetTimeZoneInformation`), is the
/// present one for every date
/// (okf/upstream/quickjs-ng-windows-date-offset-ignores-the-date.md), so
/// half a year away a zone with daylight saving time never matches its
/// rules, and the present instant is the one where `Date` is right.
#[cfg(not(windows))]
const SAMPLES: usize = 3;
#[cfg(windows)]
const SAMPLES: usize = 1;

fn samples(now_ms: i64) -> [i64; SAMPLES] {
  #[cfg(not(windows))]
  {
    [now_ms, now_ms - HALF_YEAR_MS, now_ms + HALF_YEAR_MS]
  }
  #[cfg(windows)]
  {
    [now_ms]
  }
}

/// A memo of one entry: the last key and the value made for it, made
/// again when the key changes. The value is made outside the lock.
pub(crate) struct Last<K, V>(Mutex<Option<(K, V)>>);

impl<K: PartialEq, V: Clone> Last<K, V> {
  pub(crate) const fn new() -> Last<K, V> {
    Last(Mutex::new(None))
  }

  pub(crate) fn get_or(&self, key: K, make: impl FnOnce(&K) -> V) -> V {
    if let Some((last, value)) = &*self.0.lock().unwrap_or_else(PoisonError::into_inner) {
      if *last == key {
        return value.clone();
      }
    }
    let value = make(&key);
    *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some((key, value.clone()));
    value
  }
}

/// The last zone name looked up in ICU4X's identifier data and jiff's
/// database, and its zone.
static NAMED: Last<String, Option<Zone>> = Last::new();
/// The last default zone, by the platform's name and the C library's
/// offsets at the sample instants: a changed answer of either checks the
/// name again.
static DEFAULT: Last<(Option<String>, [i32; SAMPLES]), Zone> = Last::new();

/// A resolved time zone.
#[derive(Debug, Clone)]
pub struct Zone {
  identifier: String,
  rules: Rules,
}

#[derive(Debug, Clone)]
enum Rules {
  /// A zone of the database, which ICU4X's identifier data knows: its
  /// names are the zone's (`Eastern Standard Time`).
  Named(jiff::tz::TimeZone),
  /// The default zone: its offsets are the C library's
  /// (`ore::timezone::local_offset_at`), as the engine's `Date` reads
  /// them, in whole minutes as `Date` truncates them; `icu_named` when its
  /// identifier is a zone ICU4X names (its names are then the zone's,
  /// else offsets, `GMT+1`).
  Local { icu_named: bool },
  /// A fixed offset (`+01:00`), in seconds east of UTC.
  Offset(i32),
}

impl Zone {
  /// The identifier as `resolvedOptions().timeZone` reports it: a name in
  /// the database's own case (`asia/calcutta` gives `Asia/Calcutta`), or
  /// an offset identifier in its canonical form (`+01:00`).
  pub fn identifier(&self) -> &str {
    &self.identifier
  }

  /// The offset from UTC at `epoch_ms`, in seconds east.
  pub fn offset_seconds(&self, epoch_ms: i64) -> i32 {
    match &self.rules {
      Rules::Offset(seconds) => *seconds,
      Rules::Named(tz) => tz.to_offset(in_jiff_range(epoch_ms)).seconds(),
      Rules::Local { .. } => local_offset(epoch_ms, &ore::timezone::local_offset_at),
    }
  }

  /// The ICU4X zone the names are formatted for: its BCP 47 id, or the
  /// unknown zone for an offset identifier (whose name is the offset).
  pub(super) fn icu_zone(&self, parser: &IanaParser) -> TimeZone {
    match &self.rules {
      Rules::Offset(_) | Rules::Local { icu_named: false } => TimeZone::UNKNOWN,
      Rules::Named(_) | Rules::Local { icu_named: true } => parser.as_borrowed().parse(&self.identifier),
    }
  }
}

/// `epoch_ms` as a jiff instant: moved by whole Gregorian cycles into
/// jiff's range when it lies past it (ECMA-402's range reaches about
/// 275,000 years either side), so the rules of the same date in the cycle
/// apply.
fn in_jiff_range(epoch_ms: i64) -> jiff::Timestamp {
  let min = jiff::Timestamp::MIN.as_millisecond();
  let max = jiff::Timestamp::MAX.as_millisecond();
  let shifted = if epoch_ms < min {
    epoch_ms + (min - epoch_ms + GREGORIAN_CYCLE_MS - 1) / GREGORIAN_CYCLE_MS * GREGORIAN_CYCLE_MS
  } else if epoch_ms > max {
    epoch_ms - (epoch_ms - max + GREGORIAN_CYCLE_MS - 1) / GREGORIAN_CYCLE_MS * GREGORIAN_CYCLE_MS
  } else {
    epoch_ms
  };
  // In range by construction: the range is wider than one cycle.
  jiff::Timestamp::from_millisecond(shifted).unwrap_or(jiff::Timestamp::UNIX_EPOCH)
}

/// The offset in seconds of an offset identifier (ECMA-402's
/// IsTimeZoneOffsetString with minute precision: `+01`, `+0100`,
/// `+01:00`, `-05:30`); `None` for any other text. The minus sign U+2212
/// is not accepted, as Temporal's grammar has it.
fn parse_offset(text: &str) -> Option<i32> {
  // Every byte is a sign, a digit or a colon: the slicing below is on
  // ASCII.
  if !text.is_ascii() {
    return None;
  }
  let bytes = text.as_bytes();
  let sign = match bytes.first()? {
    b'+' => 1,
    b'-' => -1,
    _ => return None,
  };
  let rest = &text[1..];
  let digits = |s: &str| s.len() == OFFSET_FIELD_DIGITS && s.bytes().all(|b| b.is_ascii_digit());
  let (hours, minutes) = match rest.len() {
    2 => (rest, "00"),
    4 => (&rest[..2], &rest[2..]),
    5 if rest.as_bytes()[2] == b':' => (&rest[..2], &rest[3..]),
    _ => return None,
  };
  if !digits(hours) || !digits(minutes) {
    return None;
  }
  let hours: i32 = hours.parse().ok()?;
  let minutes: i32 = minutes.parse().ok()?;
  if hours > OFFSET_HOURS_MAX || minutes >= MINUTES_PER_HOUR {
    return None;
  }
  Some(sign * (hours * MINUTES_PER_HOUR + minutes) * SECONDS_PER_MINUTE)
}

/// ECMA-402's FormatOffsetTimeZoneIdentifier: `+01:00`, `-05:30`; zero is
/// `+00:00`.
fn offset_identifier(seconds: i32) -> String {
  let sign = if seconds < 0 { '-' } else { '+' };
  let minutes = seconds.abs() / SECONDS_PER_MINUTE;
  format!("{sign}{:02}:{:02}", minutes / MINUTES_PER_HOUR, minutes % MINUTES_PER_HOUR)
}

fn unknown_zone(identifier: &str) -> IntlError {
  IntlError::range(format!("Invalid time zone specified: {identifier}"))
}

/// The zone `identifier` names: an offset identifier, `UTC` or a name
/// ICU4X's IANA identifier data makes an alias of it (`Etc/UTC`, `GMT`,
/// `Zulu`), or a name both ICU4X's IANA identifier data and the tz
/// database know, matched without regard to case. A file the platform's
/// database holds beside the zones (`posixrules`, `Factory`) or
/// `Etc/Unknown` is no zone.
pub fn resolve(identifier: &str) -> Result<Zone, IntlError> {
  // An explicit identifier has its own rules, whatever the local zone's
  // are: jiff's for a name, a fixed offset for an offset. The default
  // zone's identifier always resolves (a name it reports passed `named`,
  // `UTC` needs no database, an offset up to 23:59 parses) and gives its
  // offsets where its check passed.
  if let Some(seconds) = parse_offset(identifier) {
    return Ok(Zone { identifier: offset_identifier(seconds), rules: Rules::Offset(seconds) });
  }
  if let Some(zone) = named(identifier) {
    return Ok(zone);
  }
  // The default zone's own offset identifier past 23:59 (a POSIX rule
  // string allows hour 24, `TZ=XXX-24:59`, and glibc reads it): no other
  // zone has it, so it is the default zone, with the C library's rules.
  let local = default_zone();
  if matches!(local.rules, Rules::Local { icu_named: false }) && local.identifier == identifier {
    return Ok(local);
  }
  Err(unknown_zone(identifier))
}

fn named(identifier: &str) -> Option<Zone> {
  if !identifier.is_ascii() {
    return None;
  }
  NAMED.get_or(identifier.to_string(), |identifier| named_uncached(identifier))
}

fn named_uncached(identifier: &str) -> Option<Zone> {
  let parser = IanaParserExtended::try_new_unstable(&Provider).ok()?;
  let parsed = parser.as_borrowed().parse(identifier);
  if parsed.time_zone == TimeZone::UNKNOWN {
    return None;
  }
  // UTC and its aliases need no database: jiff's own UTC, so they resolve
  // on a host without one (the default zone there is `UTC`).
  if primary_of(parsed.canonical) == UTC {
    return Some(Zone { identifier: parsed.normalized.to_string(), rules: Rules::Named(jiff::tz::TimeZone::UTC) });
  }
  let tz = jiff::tz::db().get(identifier).ok()?;
  let name = tz.iana_name().unwrap_or(identifier).to_string();
  Some(Zone { identifier: name, rules: Rules::Named(tz) })
}

/// The local zone's offset at `epoch_ms` by `offset_at` (the C library's,
/// in seconds east), in whole minutes toward zero, as QuickJS-ng's `Date`
/// takes it (`-tm_gmtoff / 60`): a zone file's sub-minute offset (local
/// mean time) is the same minute for both. The instant's second is
/// truncated toward zero, as QuickJS-ng's `time /= 1000` truncates it: in
/// the second before a change before 1970 both read the offset after it
/// (okf/upstream/quickjs-ng-windows-date-offset-ignores-the-date.md).
fn local_offset(epoch_ms: i64, offset_at: &dyn Fn(i64) -> i32) -> i32 {
  offset_at(epoch_ms / MS_PER_SECOND) / SECONDS_PER_MINUTE * SECONDS_PER_MINUTE
}

/// The zone ECMA-402's SystemTimeZoneIdentifier gives: the local zone,
/// whose offsets are the C library's (`Date`'s, so the two agree for
/// every `TZ` form and platform). Its name is the platform's
/// (`ore::timezone::local_zone_name`) when ICU4X's identifier data and the
/// tz database know it and its rules give the C library's offsets now and
/// half a year either side; else `UTC` when those offsets are all zero;
/// else the offset identifier of the offset now (`+01:00`), as ECMA-402
/// allows for a host zone that is no named zone.
pub fn default_zone() -> Zone {
  let name = ore::timezone::local_zone_name();
  let now = now_ms();
  let offsets = samples(now).map(|ms| local_offset(ms, &ore::timezone::local_offset_at));
  DEFAULT.get_or((name, offsets), |(name, _)| default_zone_from(name.as_deref(), &ore::timezone::local_offset_at, now))
}

/// The milliseconds since the epoch now.
fn now_ms() -> i64 {
  jiff::Timestamp::now().as_millisecond()
}

/// `default_zone` for the platform's name `name`, the C library's offsets
/// `offset_at` (seconds east at epoch seconds) and the instant `now_ms`.
/// The zone's offsets are read through ore when it formats, so a test's
/// `offset_at` decides the name only.
pub fn default_zone_from(name: Option<&str>, offset_at: &dyn Fn(i64) -> i32, now_ms: i64) -> Zone {
  let samples = samples(now_ms);
  let local = |ms: i64| local_offset(ms, offset_at);
  if let Some(zone) = name.and_then(named) {
    let minutes = |ms: i64| zone.offset_seconds(ms) / SECONDS_PER_MINUTE * SECONDS_PER_MINUTE;
    if samples.iter().all(|ms| minutes(*ms) == local(*ms)) {
      // ECMA-402's SystemTimeZoneIdentifier is a primary identifier:
      // `US/Eastern` is `America/New_York`, `Etc/UTC` is `UTC`.
      let identifier = primary(&zone.identifier).unwrap_or(zone.identifier);
      return Zone { identifier, rules: Rules::Local { icu_named: true } };
    }
  }
  if samples.iter().all(|ms| local(*ms) == 0) {
    return Zone { identifier: UTC.to_string(), rules: Rules::Local { icu_named: true } };
  }
  Zone { identifier: offset_identifier(local(now_ms)), rules: Rules::Local { icu_named: false } }
}

/// ECMA-402's primary identifier of an IANA canonical one: `UTC` for its
/// aliases, else the canonical identifier.
fn primary_of(canonical: &str) -> &str {
  if UTC_ALIASES.contains(&canonical) {
    UTC
  } else {
    canonical
  }
}

/// The primary identifier of a name ICU4X's IANA data knows (`US/Eastern`
/// gives `America/New_York`), `None` for a name it does not know.
fn primary(identifier: &str) -> Option<String> {
  let parser = IanaParserExtended::try_new_unstable(&Provider).ok()?;
  let parsed = parser.as_borrowed().parse(identifier);
  (parsed.time_zone != TimeZone::UNKNOWN).then(|| primary_of(parsed.canonical).to_string())
}

/// The IANA parser the date formatter names zones through.
pub(super) fn parser() -> Result<IanaParser, IntlError> {
  IanaParser::try_new_unstable(&Provider).map_err(|e| data_error("time zone identifier", e))
}
