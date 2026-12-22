//! `Intl.DateTimeFormat`: dates and times in the Gregorian calendar, in
//! every zone of the tz database or at a fixed offset, from the component
//! options (ECMA-402's option bag, through ICU4X's field bag) or from
//! `dateStyle` and `timeStyle`; `format` and `formatToParts`.
//!
//! ICU4X 2.4 formats semantic skeletons, not every combination of
//! components: a bag that is none is widened to the nearest one (`{minute}`
//! gives `10:04 AM`, mixed text widths take one length), and
//! `resolved_fields` reports what is rendered, the observable of that.

use icu_calendar::Gregorian;
use icu_datetime::fieldbag::field;
use icu_datetime::fieldbag::DateTimeFieldBag;
use icu_datetime::fieldsets::builder::{DateFields, FieldSetBuilder, ZoneStyle};
use icu_datetime::fieldsets::enums::CompositeFieldSet;
use icu_datetime::options::{Length, TimePrecision};
use icu_datetime::{DateTimeFormatterPreferences, FixedCalendarDateTimeFormatter};
use icu_locale_core::preferences::extensions::unicode::keywords::HourCycle as IcuHourCycle;
use icu_time::zone::iana::IanaParser;
use icu_time::zone::{models, UtcOffset, ZoneNameTimestamp};
use icu_time::{TimeZoneInfo, ZonedDateTime};

use super::parts::{push, text_of, Spans, LITERAL};
use super::provider::Provider;
use super::zone::{self, Zone};
use super::{data_error, data_locale, IntlError, Part};

/// The milliseconds of a second.
const MS_PER_SECOND: i64 = 1000;

/// The largest offset ICU4X formats: 18 hours, in seconds.
const ICU_OFFSET_MAX_SECONDS: i32 = 18 * 3600;
/// The seconds of a minute and the minutes of an hour, for an offset name.
const SECONDS_PER_MINUTE: i32 = 60;
const MINUTES_PER_HOUR: i32 = 60;
/// en-US's localized GMT format (CLDR `gmtFormat` "GMT{0}"), for an
/// offset past what ICU4X names.
const GMT_PREFIX: &str = "GMT";
/// The part type of a zone name.
const ZONE_NAME_PART: &str = "timeZoneName";
/// CLDR 49 writes a narrow no-break space before AM and PM; the reference
/// engines (Node 26 and Bun 1.4 on ICU) write a plain space, and code that
/// parses or compares their output expects it. The date output here does
/// the same.
const NARROW_NO_BREAK_SPACE: char = '\u{202F}';

/// `text` with the narrow no-break space as a plain space.
fn spaced(text: &str) -> std::borrow::Cow<'_, str> {
  if text.contains(NARROW_NO_BREAK_SPACE) {
    std::borrow::Cow::Owned(text.replace(NARROW_NO_BREAK_SPACE, " "))
  } else {
    std::borrow::Cow::Borrowed(text)
  }
}

/// A numeric component's width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Digits {
  Numeric,
  TwoDigit,
}

/// A text component's width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Width {
  Narrow,
  Short,
  Long,
}

/// The ECMA-402 names of each option value type here: `from_name` reads
/// the name an option takes, `as_str` gives the one `resolvedOptions()`
/// reports.
macro_rules! names {
  ($type:ident { $($variant:ident => $name:literal),* $(,)? }) => {
    impl $type {
      pub fn from_name(name: &str) -> Option<$type> {
        match name {
          $($name => Some($type::$variant),)*
          _ => None,
        }
      }

      pub fn as_str(self) -> &'static str {
        match self {
          $($type::$variant => $name,)*
        }
      }
    }
  };
}

names!(Digits { Numeric => "numeric", TwoDigit => "2-digit" });
names!(Width { Narrow => "narrow", Short => "short", Long => "long" });
names!(MonthStyle { Numeric => "numeric", TwoDigit => "2-digit", Narrow => "narrow", Short => "short", Long => "long" });
names!(ZoneName {
  Short => "short",
  Long => "long",
  ShortOffset => "shortOffset",
  LongOffset => "longOffset",
  ShortGeneric => "shortGeneric",
  LongGeneric => "longGeneric",
});
names!(Style { Full => "full", Long => "long", Medium => "medium", Short => "short" });

/// The month's styles: a number or a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonthStyle {
  Numeric,
  TwoDigit,
  Narrow,
  Short,
  Long,
}

/// ECMA-402's `timeZoneName` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoneName {
  Short,
  Long,
  ShortOffset,
  LongOffset,
  ShortGeneric,
  LongGeneric,
}

/// The component options, `None` where an option is undefined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Components {
  pub weekday: Option<Width>,
  pub era: Option<Width>,
  pub year: Option<Digits>,
  pub month: Option<MonthStyle>,
  pub day: Option<Digits>,
  pub hour: Option<Digits>,
  pub minute: Option<Digits>,
  pub second: Option<Digits>,
  /// 1 to 3.
  pub fractional_second_digits: Option<u8>,
  pub time_zone_name: Option<ZoneName>,
}

impl Components {
  fn has_date(&self) -> bool {
    self.weekday.is_some() || self.year.is_some() || self.month.is_some() || self.day.is_some()
  }

  fn has_time(&self) -> bool {
    self.hour.is_some() || self.minute.is_some() || self.second.is_some() || self.fractional_second_digits.is_some()
  }
}

/// `dateStyle` and `timeStyle` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
  Full,
  Long,
  Medium,
  Short,
}

/// What a format shows: the components, or the styles (at least one set).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fields {
  Components(Components),
  Styles { date: Option<Style>, time: Option<Style> },
}

/// The hour cycles this build formats: `h24` is left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HourCycle {
  H11,
  H12,
  H23,
}

impl HourCycle {
  pub fn from_name(name: &str) -> Option<HourCycle> {
    Some(match name {
      "h11" => HourCycle::H11,
      "h12" => HourCycle::H12,
      "h23" => HourCycle::H23,
      _ => return None,
    })
  }

  pub fn as_str(self) -> &'static str {
    match self {
      HourCycle::H11 => "h11",
      HourCycle::H12 => "h12",
      HourCycle::H23 => "h23",
    }
  }

  fn icu(self) -> IcuHourCycle {
    match self {
      HourCycle::H11 => IcuHourCycle::H11,
      HourCycle::H12 => IcuHourCycle::H12,
      HourCycle::H23 => IcuHourCycle::H23,
    }
  }
}

/// The en-US hour cycles: the locale's own, and the 12-hour and 24-hour
/// ones `hour12` picks.
const LOCALE_HOUR_CYCLE: HourCycle = HourCycle::H12;
const LOCALE_HOUR_CYCLE_12: HourCycle = HourCycle::H12;
const LOCALE_HOUR_CYCLE_24: HourCycle = HourCycle::H23;

/// The options of an `Intl.DateTimeFormat`, as its constructor read them.
#[derive(Debug, Clone)]
pub struct DateTimeOptions {
  pub fields: Fields,
  /// The hour cycle ResolveLocale gave (`hourCycle` or `-u-hc`); `None`
  /// for the locale's.
  pub hour_cycle: Option<HourCycle>,
  /// The `hour12` option.
  pub hour12: Option<bool>,
  pub zone: Zone,
}

/// The components a format renders, as `resolvedOptions()` reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Resolved {
  /// The rendered components; all `None` for a format of styles, whose
  /// components ECMA-402 does not report.
  pub components: Components,
  /// The hour cycle, when the format shows an hour.
  pub hour_cycle: Option<HourCycle>,
}

/// An `Intl.DateTimeFormat`.
pub struct DateTimeFormatter {
  zone: Zone,
  resolved: Resolved,
  /// `dateStyle` and `timeStyle`, for a format of styles.
  styles: (Option<Style>, Option<Style>),
  formatter: FixedCalendarDateTimeFormatter<Gregorian, CompositeFieldSet>,
  parser: IanaParser,
}

impl std::fmt::Debug for DateTimeFormatter {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("DateTimeFormatter").field("zone", &self.zone).field("resolved", &self.resolved).finish()
  }
}

fn bag_width(width: Width) -> (field::Weekday, field::Era) {
  match width {
    Width::Narrow => (field::Weekday::Narrow, field::Era::Narrow),
    Width::Short => (field::Weekday::Short, field::Era::Short),
    Width::Long => (field::Weekday::Long, field::Era::Long),
  }
}

fn bag_of(components: &Components) -> DateTimeFieldBag {
  let mut bag = DateTimeFieldBag::default();
  bag.weekday = components.weekday.map(|w| bag_width(w).0);
  bag.era = components.era.map(|w| bag_width(w).1);
  bag.year = components.year.map(|d| match d {
    Digits::Numeric => field::Year::Numeric,
    Digits::TwoDigit => field::Year::TwoDigit,
  });
  bag.month = components.month.map(|m| match m {
    MonthStyle::Numeric => field::Month::Numeric,
    MonthStyle::TwoDigit => field::Month::TwoDigit,
    MonthStyle::Narrow => field::Month::Narrow,
    MonthStyle::Short => field::Month::Short,
    MonthStyle::Long => field::Month::Long,
  });
  bag.day = components.day.map(|d| match d {
    Digits::Numeric => field::Day::Numeric,
    Digits::TwoDigit => field::Day::TwoDigit,
  });
  bag.hour = components.hour.map(|d| match d {
    Digits::Numeric => field::Hour::Numeric,
    Digits::TwoDigit => field::Hour::TwoDigit,
  });
  bag.minute = components.minute.map(|d| match d {
    Digits::Numeric => field::Minute::Numeric,
    Digits::TwoDigit => field::Minute::TwoDigit,
  });
  bag.second = components.second.map(|d| match d {
    Digits::Numeric => field::Second::Numeric,
    Digits::TwoDigit => field::Second::TwoDigit,
  });
  bag.fractional_second_digits = components.fractional_second_digits.map(|digits| match digits {
    1 => field::FractionalSecondDigits::F1,
    2 => field::FractionalSecondDigits::F2,
    _ => field::FractionalSecondDigits::F3,
  });
  bag.time_zone_name = components.time_zone_name.map(|name| match name {
    ZoneName::Short => field::TimeZoneName::ShortSpecific,
    ZoneName::Long => field::TimeZoneName::LongSpecific,
    ZoneName::ShortOffset => field::TimeZoneName::ShortOffset,
    ZoneName::LongOffset => field::TimeZoneName::LongOffset,
    ZoneName::ShortGeneric => field::TimeZoneName::ShortGeneric,
    ZoneName::LongGeneric => field::TimeZoneName::LongGeneric,
  });
  bag
}

/// The components a resolved bag renders. ICU4X reports a minute and a
/// second as numeric; CLDR's time patterns write both with two digits
/// (`mm`, `ss`), which is what ECMA-402 reports.
fn components_of(bag: &DateTimeFieldBag) -> Components {
  Components {
    weekday: bag.weekday.map(|w| match w {
      field::Weekday::Narrow => Width::Narrow,
      field::Weekday::Long => Width::Long,
      _ => Width::Short,
    }),
    era: bag.era.map(|e| match e {
      field::Era::Narrow => Width::Narrow,
      field::Era::Long => Width::Long,
      _ => Width::Short,
    }),
    // ICU4X writes a two-digit year only beside a numeric month (`1/2/26`);
    // with a text month or alone it writes the full year (`Jan 2026`).
    year: bag.year.map(|y| match (y, bag.month) {
      (field::Year::TwoDigit, Some(field::Month::Numeric | field::Month::TwoDigit)) => Digits::TwoDigit,
      _ => Digits::Numeric,
    }),
    month: bag.month.map(|m| match m {
      field::Month::Numeric => MonthStyle::Numeric,
      field::Month::TwoDigit => MonthStyle::TwoDigit,
      field::Month::Narrow => MonthStyle::Narrow,
      field::Month::Long => MonthStyle::Long,
      _ => MonthStyle::Short,
    }),
    day: bag.day.map(|d| match d {
      field::Day::TwoDigit => Digits::TwoDigit,
      _ => Digits::Numeric,
    }),
    hour: bag.hour.map(|h| match h {
      field::Hour::TwoDigit => Digits::TwoDigit,
      _ => Digits::Numeric,
    }),
    minute: bag.minute.map(|_| Digits::TwoDigit),
    second: bag.second.map(|_| Digits::TwoDigit),
    fractional_second_digits: bag.fractional_second_digits.map(|digits| match digits {
      field::FractionalSecondDigits::F1 => 1,
      field::FractionalSecondDigits::F2 => 2,
      _ => 3,
    }),
    time_zone_name: bag.time_zone_name.map(|name| match name {
      field::TimeZoneName::ShortSpecific => ZoneName::Short,
      field::TimeZoneName::LongSpecific => ZoneName::Long,
      field::TimeZoneName::ShortOffset => ZoneName::ShortOffset,
      field::TimeZoneName::LongOffset => ZoneName::LongOffset,
      field::TimeZoneName::ShortGeneric => ZoneName::ShortGeneric,
      _ => ZoneName::LongGeneric,
    }),
  }
}

/// The field set of `dateStyle` and `timeStyle`.
fn styles_builder(date: Option<Style>, time: Option<Style>) -> FieldSetBuilder {
  let mut builder = FieldSetBuilder::new();
  if let Some(date) = date {
    let (fields, length) = match date {
      Style::Full => (DateFields::YMDE, Length::Long),
      Style::Long => (DateFields::YMD, Length::Long),
      Style::Medium => (DateFields::YMD, Length::Medium),
      Style::Short => (DateFields::YMD, Length::Short),
    };
    builder.date_fields = Some(fields);
    builder.length = Some(length);
  }
  if let Some(time) = time {
    let (precision, zone) = match time {
      Style::Full => (TimePrecision::Second, Some(ZoneStyle::SpecificLong)),
      Style::Long => (TimePrecision::Second, Some(ZoneStyle::SpecificShort)),
      Style::Medium => (TimePrecision::Second, None),
      Style::Short => (TimePrecision::Minute, None),
    };
    builder.time_precision = Some(precision);
    builder.zone_style = zone;
  }
  builder
}

/// ECMA-402's ToDateTimeOptions defaults for `new Intl.DateTimeFormat`
/// (required "any", defaults "date"): a format with no date and no time
/// component gets the date as numbers.
fn with_defaults(mut components: Components) -> Components {
  if !components.has_date() && !components.has_time() {
    components.year = Some(Digits::Numeric);
    components.month = Some(MonthStyle::Numeric);
    components.day = Some(Digits::Numeric);
  }
  components
}

/// The kind of an ICU4X date part: the innermost date field, and inside a
/// second its decimal pieces (ECMA-402's `fractionalSecond`).
fn datetime_kind(covering: &[writeable::Part]) -> &'static str {
  let Some(position) = covering.iter().position(|part| part.category == "datetime") else {
    return LITERAL;
  };
  let field = covering[position].value;
  if field == "second" {
    if let Some(inner) = covering[..position].iter().find(|part| part.category == "decimal") {
      return match inner.value {
        "decimal" => LITERAL,
        "fraction" => "fractionalSecond",
        _ => "second",
      };
    }
  }
  field
}

impl DateTimeFormatter {
  pub fn new(options: DateTimeOptions) -> Result<DateTimeFormatter, IntlError> {
    let styles = match options.fields {
      Fields::Styles { date, time } => (date, time),
      Fields::Components(_) => (None, None),
    };
    let (builder, components, has_hour) = match options.fields {
      Fields::Components(components) => {
        let components = with_defaults(components);
        let builder = bag_of(&components).to_field_set_builder();
        let rendered = components_of(&DateTimeFieldBag::from_field_set_builder(&builder));
        (builder, rendered, rendered.hour.is_some())
      }
      Fields::Styles { date, time } => (styles_builder(date, time), Components::default(), time.is_some()),
    };
    let hour_cycle = has_hour.then(|| match options.hour12 {
      Some(true) => LOCALE_HOUR_CYCLE_12,
      Some(false) => LOCALE_HOUR_CYCLE_24,
      None => options.hour_cycle.unwrap_or(LOCALE_HOUR_CYCLE),
    });
    // en-US's 24-hour patterns write the hour with two digits (`HH`:
    // `03:05`), and resolvedOptions() reports what is rendered.
    let mut components = components;
    if hour_cycle == Some(HourCycle::H23) && components.hour == Some(Digits::Numeric) {
      components.hour = Some(Digits::TwoDigit);
    }
    let set = builder
      .build_composite()
      .map_err(|e| IntlError::range(format!("Intl: no date format for these options ({e:?})")))?;
    let locale = data_locale();
    let mut prefs = DateTimeFormatterPreferences::from(&locale);
    prefs.hour_cycle = hour_cycle.map(HourCycle::icu);
    let formatter = FixedCalendarDateTimeFormatter::try_new_unstable(&Provider, prefs, set)
      .map_err(|e| data_error("date and time", e))?;
    Ok(DateTimeFormatter {
      zone: options.zone,
      resolved: Resolved { components, hour_cycle },
      styles,
      formatter,
      parser: zone::parser()?,
    })
  }

  /// The zone the format is in.
  pub fn zone(&self) -> &Zone {
    &self.zone
  }

  /// What `resolvedOptions()` reports of the components and the hour.
  pub fn resolved(&self) -> &Resolved {
    &self.resolved
  }

  fn zoned(&self, epoch_ms: i64) -> Result<ZonedDateTime<Gregorian, TimeZoneInfo<models::AtTime>>, IntlError> {
    let seconds = self.zone.offset_seconds(epoch_ms);
    // ICU4X takes offsets up to 18 hours; an offset zone of ECMA-402 goes
    // to 23:59. Past it, ICU4X gets the clamped offset and the local time
    // the true one gives; the zone's name is written by `offset_name`.
    let clamped = seconds.clamp(-ICU_OFFSET_MAX_SECONDS, ICU_OFFSET_MAX_SECONDS);
    let offset = UtcOffset::try_from_seconds(clamped).map_err(|_| {
      IntlError::range(format!("Intl: the offset {seconds} s of {} is out of range", self.zone.identifier()))
    })?;
    let shifted = epoch_ms + i64::from(seconds - clamped) * MS_PER_SECOND;
    let local = ZonedDateTime::from_epoch_milliseconds_and_utc_offset(shifted, offset);
    let info = self
      .zone
      .icu_zone(&self.parser)
      .with_offset(Some(offset))
      .with_zone_name_timestamp(ZoneNameTimestamp::from_epoch_seconds(epoch_ms.div_euclid(MS_PER_SECOND)));
    Ok(ZonedDateTime { date: local.date.to_calendar(Gregorian), time: local.time, zone: info })
  }

  /// `format` of an instant the caller has time-clipped, in epoch
  /// milliseconds.
  pub fn format(&self, epoch_ms: i64) -> Result<String, IntlError> {
    Ok(text_of(&self.format_to_parts(epoch_ms)?))
  }

  /// `formatToParts`.
  pub fn format_to_parts(&self, epoch_ms: i64) -> Result<Vec<Part>, IntlError> {
    let zoned = self.zoned(epoch_ms)?;
    let spans = Spans::of(&self.formatter.format(&zoned));
    let mut parts = Vec::new();
    for (text, covering) in spans.segments() {
      push(&mut parts, datetime_kind(&covering), &spaced(text));
    }
    if let Some(name) = self.offset_name(epoch_ms) {
      for part in parts.iter_mut().filter(|part| part.kind == ZONE_NAME_PART) {
        part.value.clone_from(&name);
      }
    }
    Ok(parts)
  }

  /// The zone name of an offset past what ICU4X formats (18 hours), as
  /// en-US's localized GMT format writes it: `GMT+23` short, `GMT+23:00`
  /// long; `None` for any offset ICU4X names itself.
  fn offset_name(&self, epoch_ms: i64) -> Option<String> {
    let seconds = self.zone.offset_seconds(epoch_ms);
    if seconds.abs() <= ICU_OFFSET_MAX_SECONDS {
      return None;
    }
    let long = matches!(
      (self.resolved.components.time_zone_name, self.styles.1),
      (Some(ZoneName::Long | ZoneName::LongOffset | ZoneName::LongGeneric), _) | (_, Some(Style::Full))
    );
    let sign = if seconds < 0 { '-' } else { '+' };
    let minutes = seconds.abs() / SECONDS_PER_MINUTE;
    let (hours, minutes) = (minutes / MINUTES_PER_HOUR, minutes % MINUTES_PER_HOUR);
    Some(if long {
      format!("{GMT_PREFIX}{sign}{hours:02}:{minutes:02}")
    } else if minutes == 0 {
      format!("{GMT_PREFIX}{sign}{hours}")
    } else {
      format!("{GMT_PREFIX}{sign}{hours}:{minutes:02}")
    })
  }
}
