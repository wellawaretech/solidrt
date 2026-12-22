// ECMA-402's `Intl` global, en-US: `Intl.getCanonicalLocales` and
// `Intl.DateTimeFormat`. The constructor is plain JS (intl.js: the
// abstract operations, `getCanonicalLocales` and the `Intl` object;
// intl_datetime.js: `DateTimeFormat`), per-engine sources
// (plugins/js_source.rs) built here over natives that forward to
// forge::intl. The `toLocaleString` family keeps the engine's own
// methods. JS reads each option bag in the order ECMA-402 gives and
// hands the read values over as one plain object; a forge range error
// becomes a `RangeError`. ECMAScript built-ins, not Web IDL interfaces, so
// not built on webidl.js.
//
// Nothing of ICU4X or jiff runs at engine start: the sources only define
// the constructors, the data provider is a unit struct over statics, and
// the tz database opens on its first lookup.

use rquickjs::{Array, CatchResultExt, Ctx, Exception, Function, JsLifetime, Object, Value};

use forge::intl::datetime::{
  DateTimeFormatter, DateTimeOptions, Digits, Fields, HourCycle, MonthStyle, Style, Width, ZoneName,
};
use forge::intl::locale::{self, KeyOption};
use forge::intl::{zone, IntlError, Part};

use crate::plugins::js_source::{self, include_source, JsSource, SourceTag};
use crate::plugins::marshal::define_field;

struct IntlSource;
struct IntlDateTimeSource;

impl SourceTag for IntlSource {
  const SOURCE: JsSource = include_source!("intl");
}
impl SourceTag for IntlDateTimeSource {
  const SOURCE: JsSource = include_source!("intl_datetime");
}

const GLOBALS: &[&str] = &["Intl"];

/// A forge result as JS sees it: the value, or a `RangeError`.
fn ok<T>(ctx: &Ctx<'_>, result: Result<T, IntlError>) -> rquickjs::Result<T> {
  result.map_err(|IntlError::Range(message)| Exception::throw_range(ctx, &message))
}

/// A value of a read option bag; the sources only put strings, numbers,
/// booleans and `undefined` in one.
fn get<'js, T: rquickjs::FromJs<'js>>(options: &Object<'js>, key: &str) -> rquickjs::Result<Option<T>> {
  options.get::<_, Option<T>>(key)
}

/// A string option, `None` where undefined.
fn text(options: &Object<'_>, key: &str) -> rquickjs::Result<Option<String>> {
  get::<String>(options, key)
}

/// A string option the source has checked against its list; any other
/// value is a defect of the source, reported as a `TypeError`.
fn listed<T>(
  ctx: &Ctx<'_>,
  options: &Object<'_>,
  key: &str,
  parse: impl Fn(&str) -> Option<T>,
) -> rquickjs::Result<Option<T>> {
  match text(options, key)? {
    None => Ok(None),
    Some(value) => match parse(&value) {
      Some(parsed) => Ok(Some(parsed)),
      None => Err(Exception::throw_type(ctx, &format!("Intl: no {key} {value}"))),
    },
  }
}

/// An array of `items` as ECMA-402's CreateArrayFromList makes one: each
/// element an own data property, so a setter an app put on
/// `Array.prototype` is not reached (rquickjs's conversion of a `Vec`
/// sets the elements).
fn list<'js, T: rquickjs::IntoJs<'js>>(
  ctx: &Ctx<'js>,
  items: impl IntoIterator<Item = T>,
) -> rquickjs::Result<Array<'js>> {
  let array = Array::new(ctx.clone())?;
  for (index, item) in (0u32..).zip(items) {
    define_field(&array, index, item)?;
  }
  Ok(array)
}

fn parts_array<'js>(ctx: &Ctx<'js>, parts: Vec<Part>) -> rquickjs::Result<Array<'js>> {
  let array = Array::new(ctx.clone())?;
  for (index, part) in (0u32..).zip(parts) {
    let object = Object::new(ctx.clone())?;
    define_field(&object, "type", part.kind)?;
    define_field(&object, "value", part.value)?;
    define_field(&array, index, object)?;
  }
  Ok(array)
}

/// An `Intl.DateTimeFormat`'s formatter. The instants come time-clipped
/// from intl_datetime.js, in epoch milliseconds.
#[derive(rquickjs::class::Trace, JsLifetime)]
#[rquickjs::class(rename = "DateTimeFormatHandle")]
pub(crate) struct DateTimeFormatHandle {
  #[qjs(skip_trace)]
  formatter: DateTimeFormatter,
}

/// A time-clipped instant (an integer within ECMA-402's range) as `i64`.
fn instant(ms: f64) -> i64 {
  // The source time-clipped it: an integer within 8.64e15, exact in i64.
  ms as i64
}

#[rquickjs::methods]
impl DateTimeFormatHandle {
  pub fn format(&self, ctx: Ctx<'_>, ms: f64) -> rquickjs::Result<String> {
    ok(&ctx, self.formatter.format(instant(ms)))
  }

  #[qjs(rename = "formatToParts")]
  pub fn format_to_parts<'js>(&self, ctx: Ctx<'js>, ms: f64) -> rquickjs::Result<Array<'js>> {
    let parts = ok(&ctx, self.formatter.format_to_parts(instant(ms)))?;
    parts_array(&ctx, parts)
  }

  /// What `resolvedOptions()` reports of the format: the time zone, the
  /// hour cycle where the format shows an hour, and the rendered
  /// components (none for a format of styles).
  pub fn resolved<'js>(&self, ctx: Ctx<'js>) -> rquickjs::Result<Object<'js>> {
    let resolved = self.formatter.resolved();
    let c = resolved.components;
    let object = Object::new(ctx.clone())?;
    define_field(&object, "timeZone", self.formatter.zone().identifier())?;
    define_field(&object, "hourCycle", resolved.hour_cycle.map(HourCycle::as_str))?;
    define_field(&object, "weekday", c.weekday.map(Width::as_str))?;
    define_field(&object, "era", c.era.map(Width::as_str))?;
    define_field(&object, "year", c.year.map(Digits::as_str))?;
    define_field(&object, "month", c.month.map(MonthStyle::as_str))?;
    define_field(&object, "day", c.day.map(Digits::as_str))?;
    // Left out of this build: never rendered, but an own field, so no
    // Object.prototype property reads through.
    define_field(&object, "dayPeriod", rquickjs::Undefined)?;
    define_field(&object, "hour", c.hour.map(Digits::as_str))?;
    define_field(&object, "minute", c.minute.map(Digits::as_str))?;
    define_field(&object, "second", c.second.map(Digits::as_str))?;
    define_field(&object, "fractionalSecondDigits", c.fractional_second_digits)?;
    define_field(&object, "timeZoneName", c.time_zone_name.map(ZoneName::as_str))?;
    Ok(object)
  }
}

/// The options intl_datetime.js read for a `DateTimeFormat`.
fn date_time_options(ctx: &Ctx<'_>, options: &Object<'_>) -> rquickjs::Result<DateTimeOptions> {
  let date_style = listed(ctx, options, "dateStyle", Style::from_name)?;
  let time_style = listed(ctx, options, "timeStyle", Style::from_name)?;
  let fields = if date_style.is_some() || time_style.is_some() {
    Fields::Styles { date: date_style, time: time_style }
  } else {
    Fields::Components(forge::intl::datetime::Components {
      weekday: listed(ctx, options, "weekday", Width::from_name)?,
      era: listed(ctx, options, "era", Width::from_name)?,
      year: listed(ctx, options, "year", Digits::from_name)?,
      month: listed(ctx, options, "month", MonthStyle::from_name)?,
      day: listed(ctx, options, "day", Digits::from_name)?,
      hour: listed(ctx, options, "hour", Digits::from_name)?,
      minute: listed(ctx, options, "minute", Digits::from_name)?,
      second: listed(ctx, options, "second", Digits::from_name)?,
      fractional_second_digits: get::<u8>(options, "fractionalSecondDigits")?,
      time_zone_name: listed(ctx, options, "timeZoneName", ZoneName::from_name)?,
    })
  };
  let zone = match text(options, "timeZone")? {
    Some(identifier) => ok(ctx, zone::resolve(&identifier))?,
    None => zone::default_zone(),
  };
  Ok(DateTimeOptions {
    fields,
    hour_cycle: listed(ctx, options, "hourCycle", HourCycle::from_name)?,
    hour12: get::<bool>(options, "hour12")?,
    zone,
  })
}

/// The native side the two sources are built over.
fn natives<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
  let natives = Object::new(ctx.clone())?;
  let set = |name: &str, function: Function<'js>| define_field(&natives, name, function);
  set("canonicalize", Function::new(ctx.clone(), |ctx: Ctx<'_>, tag: String| ok(&ctx, locale::canonicalize(&tag)))?)?;
  set(
    "supportedLocales",
    Function::new(ctx.clone(), |ctx: Ctx<'js>, requested: Vec<String>| {
      list(&ctx, locale::supported_locales(&requested))
    })?,
  )?;
  set(
    "resolve",
    Function::new(
      ctx.clone(),
      |ctx: Ctx<'js>,
       requested: Vec<String>,
       keys: Vec<String>,
       values: Vec<Value<'js>>|
       -> rquickjs::Result<Object<'js>> {
        let mut options = Vec::new();
        for (key, value) in keys.iter().zip(values) {
          let option = if value.is_undefined() {
            KeyOption::Undefined
          } else if value.is_null() {
            KeyOption::Null
          } else {
            KeyOption::Value(value.get::<String>()?)
          };
          options.push((key.as_str(), option));
        }
        let resolution = locale::resolve(&requested, &options);
        let object = Object::new(ctx.clone())?;
        define_field(&object, "locale", resolution.locale)?;
        define_field(&object, "values", list(&ctx, resolution.values)?)?;
        Ok(object)
      },
    )?,
  )?;
  set(
    "checkType",
    Function::new(ctx.clone(), |ctx: Ctx<'_>, option: String, value: String| {
      ok(&ctx, locale::check_type(&option, &value))
    })?,
  )?;
  set(
    "resolveTimeZone",
    Function::new(ctx.clone(), |ctx: Ctx<'_>, identifier: String| {
      ok(&ctx, zone::resolve(&identifier)).map(|zone| zone.identifier().to_string())
    })?,
  )?;
  set(
    "newDateTimeFormat",
    Function::new(ctx.clone(), |ctx: Ctx<'js>, options: Object<'js>| {
      let options = date_time_options(&ctx, &options)?;
      Ok::<_, rquickjs::Error>(DateTimeFormatHandle { formatter: ok(&ctx, DateTimeFormatter::new(options))? })
    })?,
  )?;
  Ok(natives)
}

/// Build the two sources and install `Intl`; intl_datetime.js adds
/// `DateTimeFormat` to the `Intl` object of intl.js.
pub(crate) fn init_intl(ctx: &Ctx<'_>) {
  let native = natives(ctx).expect("intl natives");
  let intrinsics = crate::standards_plugins::intrinsics::exports(ctx).catch(ctx).expect("the intrinsics");
  let deps = Object::new(ctx.clone()).expect("intl deps");
  define_field(&deps, "native", native.clone()).expect("intl deps native");
  define_field(&deps, "intrinsics", intrinsics.clone()).expect("intl deps intrinsics");
  let exports = js_source::build(ctx, &IntlSource::SOURCE, (deps,)).catch(ctx).expect("build intl.js");
  let deps = Object::new(ctx.clone()).expect("intl deps");
  define_field(&deps, "native", native.clone()).expect("intl deps native");
  define_field(&deps, "intrinsics", intrinsics).expect("intl deps intrinsics");
  define_field(&deps, "intl", exports.clone()).expect("intl deps intl");
  js_source::build(ctx, &IntlDateTimeSource::SOURCE, (deps,)).catch(ctx).expect("build intl_datetime.js");
  js_source::install_globals(ctx, &exports, GLOBALS).catch(ctx).expect("install the Intl global");
}
