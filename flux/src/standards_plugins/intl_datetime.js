// ECMA-402's Intl.DateTimeFormat (the Gregorian calendar, every IANA zone
// and offset zones): format, formatToParts, resolvedOptions and
// supportedLocalesOf. A per-engine source (plugins/js_source.rs) built by
// intl.rs after intl.js, whose Intl object it adds its constructor to.
//
// Left out: formatRange and formatRangeToParts (absent), and, each a
// RangeError that names it, the dayPeriod option and the hourCycle "h24".
//
// A calendar other than "gregory" and a numberingSystem other than "latn"
// fall back to them, as ECMA-402 does for a value the locale does not
// support.
//
// deps: native, the natives over forge::intl (intl.rs); intl, the exports
// of intl.js.
export default ({ native, intl, intrinsics }) => {
  let {
    Intl,
    fixPrototype,
    defineValue,
    defineToStringTag,
    defineSupportedLocalesOf,
    lockPrototype,
    makeSlots,
    wellFormed,
    leftOut,
    coerceOptionsToObject,
    getOption,
    getNumberOption,
    checkType,
    canonicalizeLocaleList,
    resolveLocale,
    readLocaleMatcher,
  } = intl
  let {
    mathAbs,
    mathTrunc,
    numberIsFinite,
    RangeErrorConstructor,
    TypeErrorConstructor,
    toNumber,
    defineMembers,
    toString,
    put,
    record,
  } = intrinsics

  // ECMA-402's TimeClip bound: 100,000,000 days either side of the epoch.
  const TIME_CLIP_MS = 8.64e15
  // The digits fractionalSecondDigits takes.
  const FRACTIONAL_SECOND_DIGITS_MAX = 3

  let now = intrinsics.dateNow

  // The component options in ECMA-402's Table 16 order, with their values.
  let textWidths = ["narrow", "short", "long"]
  let numberWidths = ["2-digit", "numeric"]
  let componentOptions = [
    ["weekday", textWidths],
    ["era", textWidths],
    ["year", numberWidths],
    ["month", ["2-digit", "numeric", "narrow", "short", "long"]],
    ["day", numberWidths],
    ["dayPeriod", textWidths],
    ["hour", numberWidths],
    ["minute", numberWidths],
    ["second", numberWidths],
    ["fractionalSecondDigits", undefined],
    ["timeZoneName", ["short", "long", "shortOffset", "longOffset", "shortGeneric", "longGeneric"]],
  ]
  let styleValues = ["full", "long", "medium", "short"]

  // TimeClip, or the RangeError of a value it gives NaN for.
  function timeClip(value) {
    let x = toNumber(value)
    if (!numberIsFinite(x) || mathAbs(x) > TIME_CLIP_MS)
      throw new RangeErrorConstructor("Invalid time value")
    return mathTrunc(x) + 0
  }

  let dateSlots = makeSlots()

  function slotsOf(format, name) {
    if (!dateSlots.has(format)) {
      throw new TypeErrorConstructor(
        `Intl.DateTimeFormat.prototype.${name} called on an incompatible receiver`,
      )
    }
    return dateSlots.get(format)
  }

  // CreateDateTimeFormat with the constructor's required "any" and
  // defaults "date" (forge fills the defaults in).
  function createDateTimeFormat(target, locales, options) {
    let requested = canonicalizeLocaleList(locales)
    options = coerceOptionsToObject(options)
    readLocaleMatcher(options)
    let calendar = getOption(options, "calendar", "string", undefined, undefined)
    if (calendar !== undefined) checkType("calendar", calendar)
    let numberingSystem = getOption(options, "numberingSystem", "string", undefined, undefined)
    if (numberingSystem !== undefined) checkType("numberingSystem", numberingSystem)
    let hour12 = getOption(options, "hour12", "boolean", undefined, undefined)
    let hourCycle = getOption(
      options,
      "hourCycle",
      "string",
      ["h11", "h12", "h23", "h24"],
      undefined,
    )
    if (hour12 !== undefined) {
      hourCycle = null
    } else if (hourCycle === "h24") {
      throw leftOut("hourCycle", hourCycle)
    }
    let resolved = resolveLocale(
      requested,
      ["ca", "hc", "nu"],
      [calendar, hourCycle, numberingSystem],
    )
    let timeZone = options.timeZone
    if (timeZone !== undefined) {
      timeZone = toString(timeZone)
      if (!wellFormed(timeZone))
        throw new RangeErrorConstructor(`Invalid time zone specified: ${timeZone}`)
      timeZone = native.resolveTimeZone(timeZone)
    }
    let read = record()
    let explicit = false
    let dayPeriod
    for (let i = 0; i < componentOptions.length; i++) {
      let property = componentOptions[i][0]
      let values = componentOptions[i][1]
      let value =
        values === undefined
          ? getNumberOption(options, property, 1, FRACTIONAL_SECOND_DIGITS_MAX, undefined)
          : getOption(options, property, "string", values, undefined)
      if (value === undefined) continue
      if (property === "dayPeriod") dayPeriod = value
      else read[property] = value
      explicit = true
    }
    getOption(options, "formatMatcher", "string", ["basic", "best fit"], "best fit")
    let dateStyle = getOption(options, "dateStyle", "string", styleValues, undefined)
    let timeStyle = getOption(options, "timeStyle", "string", styleValues, undefined)
    if (dateStyle !== undefined || timeStyle !== undefined) {
      if (explicit)
        throw new TypeErrorConstructor("Can't set option dateStyle or timeStyle with other options")
    }
    // After the style checks: a dayPeriod beside a style is their error.
    if (dayPeriod !== undefined) throw leftOut("dayPeriod", dayPeriod)
    read.dateStyle = dateStyle
    read.timeStyle = timeStyle
    read.hourCycle = resolved.values[1] ?? undefined
    read.hour12 = hour12
    read.timeZone = timeZone
    let handle = native.newDateTimeFormat(read)
    let slots = {
      handle,
      locale: resolved.locale,
      calendar: resolved.values[0],
      numberingSystem: resolved.values[2],
      dateStyle,
      timeStyle,
      bound: undefined,
    }
    dateSlots.set(target, slots)
  }

  // Intl.DateTimeFormat: a function, callable without new as ECMA-402 has
  // it; the slots are stamped onto the object `new` made.
  function DateTimeFormat(locales = undefined, options = undefined) {
    if (new.target === undefined) return new DateTimeFormat(locales, options)
    createDateTimeFormat(this, locales, options)
    fixPrototype(this, new.target, DateTimeFormat.prototype)
  }
  lockPrototype(DateTimeFormat)

  function instant(date) {
    return timeClip(date === undefined ? now() : date)
  }

  defineMembers(DateTimeFormat.prototype, {
    get format() {
      let slots = slotsOf(this, "format")
      return (slots.bound ??= (date) => slots.handle.format(instant(date)))
    },
    formatToParts(date) {
      return slotsOf(this, "formatToParts").handle.formatToParts(instant(date))
    },
    resolvedOptions() {
      let slots = slotsOf(this, "resolvedOptions")
      let rendered = slots.handle.resolved()
      let result = {
        locale: slots.locale,
        calendar: slots.calendar,
        numberingSystem: slots.numberingSystem,
        timeZone: rendered.timeZone,
      }
      if (rendered.hourCycle != null) {
        put(result, "hourCycle", rendered.hourCycle)
        put(result, "hour12", rendered.hourCycle === "h11" || rendered.hourCycle === "h12")
      }
      for (let i = 0; i < componentOptions.length; i++) {
        let property = componentOptions[i][0]
        let value = rendered[property]
        if (value != null) put(result, property, value)
      }
      if (slots.dateStyle !== undefined) put(result, "dateStyle", slots.dateStyle)
      if (slots.timeStyle !== undefined) put(result, "timeStyle", slots.timeStyle)
      return result
    },
  })
  defineToStringTag(DateTimeFormat.prototype, "Intl.DateTimeFormat")
  defineSupportedLocalesOf(DateTimeFormat)
  defineValue(Intl, "DateTimeFormat", DateTimeFormat)

  return {}
}
