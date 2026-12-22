// forge::intl: the date formatter against literals (Node 26.13.1 on ICU
// 78 for en-US, where ICU4X agrees; a literal where ICU4X differs says
// why), the locale lookup, and the zone rules on both sides of a daylight
// saving change. A 12-hour time has a plain space
// before AM and PM, as Node writes it (CLDR's data has U+202F there).

use crate::intl::datetime::{
  DateTimeFormatter, DateTimeOptions, Digits, Fields, HourCycle, MonthStyle, Style, Width, ZoneName,
};
use crate::intl::locale::{canonicalize, check_type, resolve, supported_locales, KeyOption};
use crate::intl::zone::{self, default_zone_from};
use crate::intl::{datetime::Components, IntlError};

/// 2026-01-02T15:04:05.123Z: 10:04 in New York, standard time.
const WINTER: i64 = 1_767_366_245_123;
/// 2026-07-02T15:04:05Z: daylight saving time in the north, standard time
/// on Lord Howe Island.
const SUMMER: i64 = 1_783_004_645_000;
/// 2026-01-02T00:05:00Z: five past midnight in UTC.
const FIVE_PAST_MIDNIGHT: i64 = 1_767_312_300_000;
const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;

fn strings(list: &[&str]) -> Vec<String> {
  list.iter().map(|s| s.to_string()).collect()
}

// Locales.

#[test]
fn a_type_option_is_three_to_eight_letters_and_digits() {
  assert!(check_type("calendar", "gregory").is_ok());
  assert!(check_type("calendar", "islamic-civil").is_ok());
  for value in ["", "ab", "abcdefghi", "a_b", "gr\u{e9}gory"] {
    assert!(check_type("calendar", value).is_err(), "{value:?}");
  }
}

#[test]
fn a_tag_is_canonicalized_and_a_malformed_one_is_a_range_error() {
  assert_eq!(canonicalize("EN-latn-us").as_deref(), Ok("en-Latn-US"));
  assert_eq!(canonicalize("iw").as_deref(), Ok("he"));
  assert_eq!(canonicalize("en-u-kn-true").as_deref(), Ok("en-u-kn"));
  for bad in ["en_US", "de-1996-1996", "x-private", "root", "i-klingon", "en-u", "", "en-\u{e9}"] {
    assert!(matches!(canonicalize(bad), Err(IntlError::Range(_))), "{bad:?}");
  }
}

#[test]
fn en_and_en_us_are_available_and_another_locale_resolves_to_the_default() {
  let requested = strings(&["de", "en-GB", "en-US-u-hc-h23", "fr"]);
  assert_eq!(supported_locales(&requested), strings(&["en-GB", "en-US-u-hc-h23"]));
  assert_eq!(supported_locales(&strings(&["en"])), strings(&["en"]));
  assert_eq!(resolve(&strings(&["de"]), &[]).locale, "en-US");
  assert_eq!(resolve(&strings(&["en-GB"]), &[]).locale, "en");
  assert_eq!(resolve(&strings(&["de", "en"]), &[]).locale, "en");
  assert_eq!(resolve(&[], &[]).locale, "en-US");
}

#[test]
fn a_keyword_resolves_where_supported_and_an_option_overrides_it() {
  let requested = strings(&["en-US-u-hc-h23-nu-arab"]);
  let keys = [("ca", KeyOption::Undefined), ("hc", KeyOption::Undefined), ("nu", KeyOption::Undefined)];
  let r = resolve(&requested, &keys);
  assert_eq!(r.locale, "en-US-u-hc-h23");
  assert_eq!(r.values, vec![Some("gregory".to_string()), Some("h23".to_string()), Some("latn".to_string())]);

  let r = resolve(&requested, &[("hc", KeyOption::Null)]);
  assert_eq!((r.locale.as_str(), r.values[0].as_deref()), ("en-US", None));
  let r = resolve(&requested, &[("hc", KeyOption::Value("h11".into()))]);
  assert_eq!((r.locale.as_str(), r.values[0].as_deref()), ("en-US", Some("h11")));
  // h24 is left out: the keyword is an unsupported value and is dropped.
  let r = resolve(&strings(&["en-US-u-hc-h24"]), &[("hc", KeyOption::Undefined)]);
  assert_eq!((r.locale.as_str(), r.values[0].as_deref()), ("en-US", None));
}

// Zones.

#[test]
fn a_zone_name_resolves_without_regard_to_case() {
  assert_eq!(zone::resolve("america/new_york").expect("a zone").identifier(), "America/New_York");
  assert_eq!(zone::resolve("UTC").expect("UTC").identifier(), "UTC");
  let unknown = zone::resolve("Mars/Olympus_Mons").expect_err("an unknown zone");
  assert_eq!(unknown, IntlError::Range("Invalid time zone specified: Mars/Olympus_Mons".to_string()));
}

#[test]
fn an_offset_identifier_is_a_fixed_zone_in_canonical_form() {
  for (given, canonical, seconds) in
    [("+01:00", "+01:00", 3600), ("+0530", "+05:30", 19800), ("-08", "-08:00", -28800), ("-00:00", "+00:00", 0)]
  {
    let zone = zone::resolve(given).expect("an offset zone");
    assert_eq!((zone.identifier(), zone.offset_seconds(WINTER)), (canonical, seconds), "{given}");
  }
  for bad in ["+01:00:30", "+24:00", "+1:00", "\u{2212}01:00"] {
    assert!(zone::resolve(bad).is_err(), "{bad}");
  }
}

#[test]
fn offsets_follow_each_zone_across_its_change() {
  for (name, winter, summer) in [
    ("America/New_York", -5 * 3600, -4 * 3600),
    ("Europe/Amsterdam", 3600, 2 * 3600),
    ("Australia/Lord_Howe", 11 * 3600, 10 * 3600 + 1800),
    ("Asia/Kolkata", 5 * 3600 + 1800, 5 * 3600 + 1800),
  ] {
    let zone = zone::resolve(name).expect("a zone");
    assert_eq!((zone.offset_seconds(WINTER), zone.offset_seconds(SUMMER)), (winter, summer), "{name}");
  }
}

/// The C library's offsets of a fixed zone, for the default zone's name.
fn constant_offset(seconds: i32) -> impl Fn(i64) -> i32 {
  move |_| seconds
}

/// Amsterdam's offsets as the C library gives them, at epoch seconds.
fn amsterdam(epoch_seconds: i64) -> i32 {
  zone::resolve("Europe/Amsterdam").expect("Amsterdam").offset_seconds(epoch_seconds * 1000)
}

#[test]
fn the_default_zone_takes_the_platform_name_only_where_its_rules_are_libc_offsets() {
  let name = |platform: Option<&str>, offsets: &dyn Fn(i64) -> i32, at: i64| {
    default_zone_from(platform, offsets, at).identifier().to_string()
  };
  assert_eq!(name(Some("Europe/Amsterdam"), &amsterdam, WINTER), "Europe/Amsterdam");
  // A link or an alias is reported by its primary identifier, as
  // ECMA-402's SystemTimeZoneIdentifier asks (Node does the same).
  assert_eq!(name(Some("europe/amsterdam"), &amsterdam, WINTER), "Europe/Amsterdam");
  for (link, primary) in [
    ("Etc/UTC", "UTC"),
    ("Etc/GMT", "UTC"),
    ("Zulu", "UTC"),
    ("GB", "Europe/London"),
    ("US/Eastern", "America/New_York"),
    ("Asia/Calcutta", "Asia/Kolkata"),
  ] {
    let offsets = |seconds: i64| zone::resolve(primary).expect("a zone").offset_seconds(seconds * 1000);
    assert_eq!(name(Some(link), &offsets, WINTER), primary, "{link}");
  }
  // A stale name whose rules are not libc's (Tokyo's offset): an offset
  // name, the offsets libc's.
  assert_eq!(name(Some("Europe/Amsterdam"), &constant_offset(9 * 3600), WINTER), "+09:00");
  // No name, or one no data knows, with libc at zero: UTC.
  assert_eq!(name(None, &constant_offset(0), WINTER), "UTC");
  assert_eq!(name(Some("No/Such_Zone"), &constant_offset(0), WINTER), "UTC");
  // A rule libc follows and no database names (CET-1CEST): the offset now.
  assert_eq!(name(Some("CET-1CEST"), &amsterdam, WINTER), "+01:00");
  assert_eq!(name(Some("CET-1CEST"), &amsterdam, SUMMER), "+02:00");
  // A sub-minute offset (local mean time) is the minute toward zero, as
  // the engine's Date takes it.
  assert_eq!(name(None, &constant_offset(1050), WINTER), "+00:17");
  // The host's own default zone goes back in as a timeZone, with its own
  // rules (a name's, or a fixed offset), and the offset now agrees.
  let host = zone::default_zone();
  let back = zone::resolve(host.identifier()).expect("the default zone's identifier resolves");
  let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("the clock is after 1970");
  let now = i64::try_from(now.as_millis()).expect("milliseconds fit an i64");
  assert_eq!((back.identifier(), back.offset_seconds(now)), (host.identifier(), host.offset_seconds(now)));
}

// Dates and times.

fn date_format(fields: Fields, zone: &str, hour_cycle: Option<HourCycle>) -> DateTimeFormatter {
  DateTimeFormatter::new(DateTimeOptions {
    fields,
    hour_cycle,
    hour12: None,
    zone: zone::resolve(zone).expect("a zone"),
  })
  .expect("a date format")
}

fn components(c: Components) -> Fields {
  Fields::Components(c)
}

fn styles(date: Option<Style>, time: Option<Style>) -> Fields {
  Fields::Styles { date, time }
}

const NUMERIC_TIME: Components = Components {
  hour: Some(Digits::Numeric),
  minute: Some(Digits::Numeric),
  second: Some(Digits::Numeric),
  weekday: None,
  era: None,
  year: None,
  month: None,
  day: None,
  fractional_second_digits: None,
  time_zone_name: None,
};

fn ny(fields: Fields) -> String {
  date_format(fields, "America/New_York", None).format(WINTER).expect("formatted")
}

#[test]
fn dates_and_times_match_the_reference_for_en_us() {
  assert_eq!(ny(components(Components::default())), "1/2/2026");
  let all = Components {
    year: Some(Digits::Numeric),
    month: Some(MonthStyle::Numeric),
    day: Some(Digits::Numeric),
    ..NUMERIC_TIME
  };
  assert_eq!(ny(components(all)), "1/2/2026, 10:04:05 AM");
  let era = Components {
    era: Some(Width::Short),
    year: Some(Digits::Numeric),
    month: Some(MonthStyle::Short),
    day: Some(Digits::Numeric),
    ..Components::default()
  };
  assert_eq!(ny(components(era)), "Jan 2, 2026 AD");
  let two_digit = Components {
    year: Some(Digits::TwoDigit),
    month: Some(MonthStyle::TwoDigit),
    day: Some(Digits::TwoDigit),
    ..Components::default()
  };
  assert_eq!(ny(components(two_digit)), "01/02/26");
  assert_eq!(ny(components(Components { fractional_second_digits: Some(3), ..NUMERIC_TIME })), "10:04:05.123 AM");
  let weekday_hour = Components { weekday: Some(Width::Short), hour: Some(Digits::Numeric), ..Components::default() };
  // ICU4X glues a weekday and a time with a comma (ICU4C: "Fri 10 AM").
  assert_eq!(ny(components(weekday_hour)), "Fri, 10 AM");
}

#[test]
fn date_and_time_styles_match_the_reference() {
  assert_eq!(ny(styles(Some(Style::Full), None)), "Friday, January 2, 2026");
  assert_eq!(
    ny(styles(Some(Style::Full), Some(Style::Full))),
    "Friday, January 2, 2026 at 10:04:05 AM Eastern Standard Time"
  );
  assert_eq!(ny(styles(Some(Style::Long), Some(Style::Long))), "January 2, 2026 at 10:04:05 AM EST");
  assert_eq!(ny(styles(Some(Style::Medium), Some(Style::Medium))), "Jan 2, 2026, 10:04:05 AM");
  assert_eq!(ny(styles(Some(Style::Short), Some(Style::Short))), "1/2/26, 10:04 AM");
}

fn zone_name(zone: &str, name: ZoneName, at: i64) -> String {
  let fields = components(Components {
    hour: Some(Digits::Numeric),
    minute: Some(Digits::Numeric),
    time_zone_name: Some(name),
    ..Components::default()
  });
  let parts = date_format(fields, zone, None).format_to_parts(at).expect("parts");
  parts.into_iter().find(|part| part.kind == "timeZoneName").expect("a zone name").value
}

#[test]
fn zone_names_follow_the_zone_and_the_instant() {
  let names = [
    (ZoneName::Short, "EST"),
    (ZoneName::Long, "Eastern Standard Time"),
    (ZoneName::ShortOffset, "GMT-5"),
    (ZoneName::LongOffset, "GMT-05:00"),
    (ZoneName::ShortGeneric, "ET"),
    (ZoneName::LongGeneric, "Eastern Time"),
  ];
  for (name, expected) in names {
    assert_eq!(zone_name("America/New_York", name, WINTER), expected, "{name:?}");
  }
  assert_eq!(zone_name("America/New_York", ZoneName::Short, SUMMER), "EDT");
  assert_eq!(zone_name("Asia/Kolkata", ZoneName::ShortOffset, WINTER), "GMT+5:30");
  assert_eq!(zone_name("Asia/Kolkata", ZoneName::Long, WINTER), "India Standard Time");
  assert_eq!(zone_name("Australia/Lord_Howe", ZoneName::ShortOffset, WINTER), "GMT+11");
  assert_eq!(zone_name("Australia/Lord_Howe", ZoneName::ShortOffset, SUMMER), "GMT+10:30");
  assert_eq!(zone_name("+01:00", ZoneName::ShortOffset, WINTER), "GMT+1");
  // ICU4X names the short specific zone at offset zero GMT+0 (ICU4C: GMT).
  assert_eq!(zone_name("Europe/London", ZoneName::Short, WINTER), "GMT+0");
}

#[test]
fn the_hour_cycle_picks_the_clock() {
  let hour_minute =
    components(Components { hour: Some(Digits::Numeric), minute: Some(Digits::Numeric), ..Components::default() });
  let h23 = date_format(hour_minute, "America/New_York", Some(HourCycle::H23));
  assert_eq!(h23.format(WINTER).as_deref(), Ok("10:04"));
  assert_eq!(h23.resolved().hour_cycle, Some(HourCycle::H23));
  let h11 = date_format(hour_minute, "UTC", Some(HourCycle::H11));
  assert_eq!(h11.format(FIVE_PAST_MIDNIGHT).as_deref(), Ok("0:05 AM"));
  // No hour, no hour cycle.
  assert_eq!(date_format(components(Components::default()), "UTC", None).resolved().hour_cycle, None);
}

#[test]
fn parts_name_each_field_and_the_fraction_of_a_second() {
  let parts =
    date_format(components(Components { fractional_second_digits: Some(3), ..NUMERIC_TIME }), "America/New_York", None)
      .format_to_parts(WINTER)
      .expect("parts");
  let kinds: Vec<(&str, &str)> = parts.iter().map(|p| (p.kind, p.value.as_str())).collect();
  assert_eq!(
    kinds,
    vec![
      ("hour", "10"),
      ("literal", ":"),
      ("minute", "04"),
      ("literal", ":"),
      ("second", "05"),
      ("literal", "."),
      ("fractionalSecond", "123"),
      ("literal", " "),
      ("dayPeriod", "AM"),
    ]
  );
}

#[test]
fn a_bag_that_is_no_skeleton_is_widened_and_reports_what_it_renders() {
  let minute = date_format(
    components(Components { minute: Some(Digits::Numeric), ..Components::default() }),
    "America/New_York",
    None,
  );
  assert_eq!(minute.format(WINTER).as_deref(), Ok("10:04 AM"));
  let rendered = minute.resolved().components;
  assert_eq!((rendered.hour, rendered.minute), (Some(Digits::Numeric), Some(Digits::TwoDigit)));
}

// The fixes of the first review.

#[test]
fn an_offset_with_a_multibyte_character_is_no_offset_and_no_panic() {
  for text in ["+1\u{e9}2", "+\u{e9}", "-0\u{e9}:00", "+01:\u{e9}0", "\u{e9}+01:00"] {
    assert!(zone::resolve(text).is_err(), "{text:?}");
  }
}

#[test]
fn only_a_zone_the_identifier_data_knows_resolves() {
  for name in ["Etc/Unknown", "posixrules", "Factory", "localtime"] {
    assert!(zone::resolve(name).is_err(), "{name}");
  }
  assert!(zone::resolve("Asia/Calcutta").is_ok());
  // An offset past what ICU4X formats (18 hours) formats too, to 23:59:
  // the local time by the true offset, the name written in GMT form.
  let name = |zone: &str, style: ZoneName| {
    let fields = components(Components {
      hour: Some(Digits::Numeric),
      minute: Some(Digits::Numeric),
      time_zone_name: Some(style),
      ..Components::default()
    });
    date_format(fields, zone, None).format(0).expect("formatted")
  };
  assert_eq!(name("+23:59", ZoneName::Short), "11:59 PM GMT+23:59");
  assert_eq!(name("+23", ZoneName::LongOffset), "11:00 PM GMT+23:00");
  assert_eq!(name("-18:30", ZoneName::Short), "5:30 AM GMT-18:30");
}

#[test]
fn an_instant_past_the_rules_range_takes_the_offset_whole_cycles_nearer() {
  // 400 Gregorian years.
  const CYCLE_MS: i64 = 146_097 * DAY_MS;
  let new_york = zone::resolve("America/New_York").expect("a zone");
  // Year 12026 in July is daylight saving time, as in 2026.
  assert_eq!(new_york.offset_seconds(SUMMER + 25 * CYCLE_MS), -4 * 3600);
  assert_eq!(new_york.offset_seconds(WINTER + 25 * CYCLE_MS), -5 * 3600);
  // Before the range: the offset of the same date whole cycles later.
  assert_eq!(new_york.offset_seconds(WINTER - 35 * CYCLE_MS), new_york.offset_seconds(WINTER - 30 * CYCLE_MS));
}

#[test]
fn a_12_hour_time_has_a_plain_space_before_am_and_pm() {
  let hour = components(Components { hour: Some(Digits::Numeric), ..Components::default() });
  let text = date_format(hour, "America/New_York", None).format(WINTER).expect("formatted");
  assert_eq!(text.as_bytes(), b"10 AM");
}

// The fixes of the later reviews.

#[test]
fn the_default_zone_memo_makes_its_value_again_only_when_the_key_changes() {
  let memo: zone::Last<(Option<String>, [i32; 3]), u32> = zone::Last::new();
  let made = std::cell::Cell::new(0);
  let make = |_: &(Option<String>, [i32; 3])| {
    made.set(made.get() + 1);
    made.get()
  };
  let amsterdam = || (Some("Europe/Amsterdam".to_string()), [3600, 7200, 7200]);
  assert_eq!(memo.get_or(amsterdam(), make), 1);
  assert_eq!(memo.get_or(amsterdam(), make), 1);
  // A changed offset of the C library, then a changed name: made again.
  assert_eq!(memo.get_or((Some("Europe/Amsterdam".to_string()), [32400, 32400, 32400]), make), 2);
  assert_eq!(memo.get_or((Some("Asia/Tokyo".to_string()), [32400, 32400, 32400]), make), 3);
  assert_eq!(memo.get_or(amsterdam(), make), 4);
}

#[test]
fn a_24_hour_clock_reports_the_two_digit_hour_it_writes() {
  // Node 26.13.1: hour "2-digit" where the 23-hour clock writes `03`.
  let hour = |hour_cycle| {
    let format =
      date_format(components(Components { hour: Some(Digits::Numeric), ..Components::default() }), "UTC", hour_cycle);
    (format.resolved().components.hour, format.format(3 * HOUR_MS + 5 * 60_000).expect("formatted"))
  };
  assert_eq!(hour(Some(HourCycle::H23)), (Some(Digits::TwoDigit), "03".to_string()));
  assert_eq!(hour(Some(HourCycle::H12)), (Some(Digits::Numeric), "3 AM".to_string()));
  assert_eq!(hour(Some(HourCycle::H11)), (Some(Digits::Numeric), "3 AM".to_string()));
}

#[test]
fn a_two_digit_year_is_reported_only_where_it_is_written() {
  // ICU4X writes the full year beside a text month or alone (Node 26.13.1
  // writes `Jan 26` and `26`), and resolvedOptions() reports what it writes.
  let year = |month: Option<MonthStyle>| {
    let format =
      date_format(components(Components { year: Some(Digits::TwoDigit), month, ..Components::default() }), "UTC", None);
    (format.resolved().components.year, format.format(0).expect("formatted"))
  };
  assert_eq!(year(Some(MonthStyle::Numeric)), (Some(Digits::TwoDigit), "1/70".to_string()));
  assert_eq!(year(Some(MonthStyle::Short)), (Some(Digits::Numeric), "Jan 1970".to_string()));
  assert_eq!(year(None), (Some(Digits::Numeric), "1970".to_string()));
}
