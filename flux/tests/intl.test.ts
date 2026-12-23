// The Intl global, en-US: getCanonicalLocales and DateTimeFormat against
// the output of a reference engine (Node 26.13.1 on ICU 78; where ICU4X
// writes another literal the test says why), each left-out option value's
// RangeError, the absence of every other constructor, the locale lookup,
// the patterns libraries use (the host zone name, named-zone offsets),
// and the toLocaleString family, which stays the engine's. A 12-hour time
// has a plain space before AM and PM, as Node and Bun write it. The
// test262 intl402 subset runs in intl402-*.test.ts.
import { expect, test } from "flux:test"
import { platform } from "flux:process"

// 2026-01-02T15:04:05.123Z: 10:04 in New York, standard time.
const WINTER = Date.UTC(2026, 0, 2, 15, 4, 5, 123)
// 2026-07-02T15:04:05Z: daylight saving time in the north.
const SUMMER = Date.UTC(2026, 6, 2, 15, 4, 5)
const NY = "America/New_York"

function ny(options: Intl.DateTimeFormatOptions, at = WINTER) {
  return new Intl.DateTimeFormat("en-US", { timeZone: NY, ...options }).format(at)
}

function zoneName(timeZone: string, timeZoneName: string, at: number) {
  let parts = new Intl.DateTimeFormat("en-US", {
    timeZone,
    timeZoneName,
    hour: "numeric",
  } as Intl.DateTimeFormatOptions).formatToParts(at)
  return parts.find((part) => part.type === "timeZoneName")?.value
}

function rangeError(run: () => unknown): string {
  try {
    run()
  } catch (error) {
    if (error instanceof RangeError) return error.message
    throw error
  }
  throw new Error("expected a RangeError")
}

test("Intl holds getCanonicalLocales and DateTimeFormat, and the build's capability", () => {
  expect(typeof Intl).toBe("object")
  expect(Object.prototype.toString.call(Intl)).toBe("[object Intl]")
  expect(Object.getOwnPropertyNames(Intl).sort()).toEqual(["DateTimeFormat", "getCanonicalLocales"])
  let descriptor = Object.getOwnPropertyDescriptor(Intl, "DateTimeFormat")!
  expect([descriptor.writable, descriptor.enumerable, descriptor.configurable]).toEqual([
    true,
    false,
    true,
  ])
  expect(Flux.capabilities.includes("intl")).toBe(true)
})

test("every other constructor, supportedValuesOf and the range methods are absent", () => {
  for (let name of [
    "Collator",
    "NumberFormat",
    "PluralRules",
    "ListFormat",
    "Locale",
    "Segmenter",
    "RelativeTimeFormat",
    "DisplayNames",
    "DurationFormat",
    "supportedValuesOf",
  ]) {
    expect(typeof (Intl as any)[name]).toBe("undefined")
  }
  let prototype = Intl.DateTimeFormat.prototype as any
  expect([typeof prototype.formatRange, typeof prototype.formatRangeToParts]).toEqual([
    "undefined",
    "undefined",
  ])
})

test("a left-out option value is a RangeError that names it", () => {
  const NOT_HERE = "is not in this build of Intl (en-US only)"
  expect(rangeError(() => new Intl.DateTimeFormat("en", { hourCycle: "h24" }))).toBe(
    `hourCycle "h24" ${NOT_HERE}`,
  )
  expect(rangeError(() => new Intl.DateTimeFormat("en", { dayPeriod: "short" }))).toBe(
    `dayPeriod "short" ${NOT_HERE}`,
  )
  // A calendar or numbering system the build lacks falls back, as the
  // standard does for one the locale does not support.
  let options = new Intl.DateTimeFormat("en", { calendar: "buddhist" }).resolvedOptions()
  expect([options.calendar, options.numberingSystem]).toEqual(["gregory", "latn"])
  expect(new Intl.DateTimeFormat("en-u-nu-arab").resolvedOptions().locale).toBe("en")
})

test("en-US and en are the available locales and another resolves to en-US", () => {
  expect(Intl.DateTimeFormat.supportedLocalesOf(["de"])).toEqual([])
  expect(Intl.DateTimeFormat.supportedLocalesOf(["de", "en-GB", "EN-us"])).toEqual([
    "en-GB",
    "en-US",
  ])
  expect(new Intl.DateTimeFormat("de").resolvedOptions().locale).toBe("en-US")
  expect(new Intl.DateTimeFormat("en").resolvedOptions().locale).toBe("en")
  expect(new Intl.DateTimeFormat().resolvedOptions().locale).toBe("en-US")
  expect(new Intl.DateTimeFormat("en-US-u-hc-h23").resolvedOptions().locale).toBe("en-US-u-hc-h23")
  expect(Intl.getCanonicalLocales(["EN-us", "en-US", "iw"])).toEqual(["en-US", "he"])
  expect(() => Intl.getCanonicalLocales("en_US")).toThrow(RangeError)
})

test("DateTimeFormat matches the reference for en-US", () => {
  expect(ny({})).toBe("1/2/2026")
  expect(ny({ dateStyle: "full" })).toBe("Friday, January 2, 2026")
  expect(
    ny({
      year: "numeric",
      month: "numeric",
      day: "numeric",
      hour: "numeric",
      minute: "numeric",
      second: "numeric",
    }),
  ).toBe(`1/2/2026, 10:04:05 AM`)
  expect(ny({ era: "short", year: "numeric", month: "short", day: "numeric" })).toBe(
    "Jan 2, 2026 AD",
  )
  expect(ny({ year: "2-digit", month: "2-digit", day: "2-digit" })).toBe("01/02/26")
  expect(
    ny({ hour: "numeric", minute: "numeric", second: "numeric", fractionalSecondDigits: 3 }),
  ).toBe(`10:04:05.123 AM`)
  // ICU4X glues a weekday and a time with a comma (ICU4C: "Fri 10 AM").
  expect(ny({ weekday: "short", hour: "numeric" })).toBe(`Fri, 10 AM`)
  expect(ny({ dateStyle: "full", timeStyle: "full" })).toBe(
    `Friday, January 2, 2026 at 10:04:05 AM Eastern Standard Time`,
  )
  expect(ny({ dateStyle: "long", timeStyle: "long" })).toBe(`January 2, 2026 at 10:04:05 AM EST`)
  expect(ny({ dateStyle: "medium", timeStyle: "medium" })).toBe(`Jan 2, 2026, 10:04:05 AM`)
  expect(ny({ dateStyle: "short", timeStyle: "short" })).toBe(`1/2/26, 10:04 AM`)
  expect(ny({ hour: "numeric", minute: "numeric", hourCycle: "h23" })).toBe("10:04")
  expect(
    new Intl.DateTimeFormat("en-US", {
      timeZone: "UTC",
      hour: "numeric",
      minute: "numeric",
      hourCycle: "h11",
    }).format(Date.UTC(2026, 0, 2, 0, 5)),
  ).toBe(`0:05 AM`)
  expect(ny({ hour: "numeric", hour12: false })).toBe("10")
})

test("zone names follow the zone and the instant", () => {
  let names: [string, string][] = [
    ["short", "EST"],
    ["long", "Eastern Standard Time"],
    ["shortOffset", "GMT-5"],
    ["longOffset", "GMT-05:00"],
    ["shortGeneric", "ET"],
    ["longGeneric", "Eastern Time"],
  ]
  for (let [style, name] of names) expect(zoneName(NY, style, WINTER)).toBe(name)
  expect(zoneName(NY, "short", SUMMER)).toBe("EDT")
  expect(zoneName("Asia/Kolkata", "shortOffset", WINTER)).toBe("GMT+5:30")
  expect(zoneName("Asia/Kolkata", "long", WINTER)).toBe("India Standard Time")
  expect(zoneName("Australia/Lord_Howe", "shortOffset", WINTER)).toBe("GMT+11")
  expect(zoneName("Australia/Lord_Howe", "shortOffset", SUMMER)).toBe("GMT+10:30")
  // ICU4X names the short specific zone at offset zero GMT+0 (ICU4C: GMT).
  expect(zoneName("Europe/London", "short", WINTER)).toBe("GMT+0")
})

test("resolvedOptions reports the rendered fields and the zone as given", () => {
  let options = new Intl.DateTimeFormat("en-US", {
    minute: "numeric",
    timeZone: "asia/calcutta",
  }).resolvedOptions()
  // ICU4X widens a minute alone to the hour and minute it renders.
  expect([options.hour, options.minute, options.hourCycle, options.hour12]).toEqual([
    "numeric",
    "2-digit",
    "h12",
    true,
  ])
  expect(options.timeZone).toBe("Asia/Calcutta")
  expect(new Intl.DateTimeFormat("en", { timeZone: "+0530" }).resolvedOptions().timeZone).toBe(
    "+05:30",
  )
  // The 23-hour clock writes a numeric hour with two digits, and reports
  // it so (Node 26.13.1).
  for (let options of [{ hourCycle: "h23" }, { hour12: false }] as const) {
    let format = new Intl.DateTimeFormat("en-US", { timeZone: "UTC", hour: "numeric", ...options })
    expect([format.resolvedOptions().hour, format.format(Date.UTC(2026, 0, 1, 3))]).toEqual([
      "2-digit",
      "03",
    ])
  }
  // A two-digit year is written, and reported, only beside a numeric
  // month (Node 26.13.1 writes "26" and "Jan 26").
  let years = [
    { year: "2-digit" },
    { year: "2-digit", month: "short" },
    { year: "2-digit", month: "numeric" },
  ]
  expect(
    years.map((options) => {
      let format = new Intl.DateTimeFormat("en-US", {
        timeZone: "UTC",
        ...options,
      } as Intl.DateTimeFormatOptions)
      return [format.resolvedOptions().year, format.format(Date.UTC(2026, 0, 2))]
    }),
  ).toEqual([
    ["numeric", "2026"],
    ["numeric", "Jan 2026"],
    ["2-digit", "1/26"],
  ])
  let styled = new Intl.DateTimeFormat("en", { dateStyle: "short" }).resolvedOptions()
  expect([styled.dateStyle, styled.year, styled.hourCycle]).toEqual(["short", undefined, undefined])
})

test("formatToParts names each field and the fraction of a second", () => {
  let parts = new Intl.DateTimeFormat("en-US", {
    timeZone: NY,
    hour: "numeric",
    minute: "numeric",
    second: "numeric",
    fractionalSecondDigits: 3,
  }).formatToParts(WINTER)
  expect(parts.map((part) => part.type)).toEqual([
    "hour",
    "literal",
    "minute",
    "literal",
    "second",
    "literal",
    "fractionalSecond",
    "literal",
    "dayPeriod",
  ])
  expect(() => new Intl.DateTimeFormat("en-US").format(NaN)).toThrow(RangeError)
})

test("the host zone has a name, and Intl and Date agree on it", () => {
  // sol test runs flux tests with TZ=UTC; Windows reads no TZ (neither ore
  // nor the engine's Date), so there the zone is the system's.
  let zone = new Intl.DateTimeFormat().resolvedOptions().timeZone
  if (platform !== "win32") expect(zone).toBe("UTC")
  // The present moment: on Windows the engine's Date takes the offset of
  // now for every date (okf/upstream/quickjs-ng-windows-date-offset-ignores-the-date.md).
  let now = new Date()
  let parts = new Intl.DateTimeFormat("en-US", {
    hour: "numeric",
    minute: "numeric",
    hourCycle: "h23",
  }).formatToParts(now)
  let field = (type: string) => Number(parts.find((part) => part.type === type)?.value)
  expect([field("hour"), field("minute")]).toEqual([now.getHours(), now.getMinutes()])
})

test("named-zone offsets come from formatToParts, an unknown zone is a RangeError", () => {
  // What a date library does to learn a zone's offset at an instant.
  function offsetOf(timeZone: string, at: number) {
    let parts = new Intl.DateTimeFormat("en-US", {
      timeZone,
      timeZoneName: "longOffset",
    }).formatToParts(at)
    return parts.find((part) => part.type === "timeZoneName")!.value
  }
  expect([offsetOf("Europe/Amsterdam", WINTER), offsetOf("Europe/Amsterdam", SUMMER)]).toEqual([
    "GMT+01:00",
    "GMT+02:00",
  ])
  expect([offsetOf(NY, WINTER), offsetOf(NY, SUMMER)]).toEqual(["GMT-05:00", "GMT-04:00"])
  // ICU4X writes the long offset zero in full (ICU4C: "GMT").
  expect(offsetOf("UTC", WINTER)).toBe("GMT+00:00")
  function isValidZone(timeZone: string) {
    try {
      new Intl.DateTimeFormat("en-US", { timeZone })
      return true
    } catch (error) {
      if (error instanceof RangeError) return false
      throw error
    }
  }
  expect([isValidZone("Asia/Tokyo"), isValidZone("Not/AZone")]).toEqual([true, false])
})

test("the toLocaleString family keeps the engine's own methods", () => {
  // QuickJS-ng's: the locales and options, timeZone included, are not
  // read; the host zone and the engine's own format.
  let at = new Date(WINTER)
  expect(at.toLocaleString("en-US", { timeZone: NY })).toBe(at.toLocaleString())
  expect((1234.5).toLocaleString("en-US")).toBe("1234.5")
  expect([1234, 5].toLocaleString("en")).toBe("1234,5")
})

test("an Array.prototype setter does not reach the arrays Intl makes", () => {
  Object.defineProperty(Array.prototype, "0", {
    set() {
      throw new Error("the setter ran")
    },
    configurable: true,
  })
  try {
    expect(Intl.DateTimeFormat.supportedLocalesOf(["en"])).toEqual(["en"])
    expect(Intl.getCanonicalLocales(["en"])).toEqual(["en"])
    expect(new Intl.DateTimeFormat().resolvedOptions().calendar).toBe("gregory")
    expect(new Intl.DateTimeFormat("en", { timeZone: "UTC" }).formatToParts(0)[0]?.type).toBe(
      "month",
    )
  } finally {
    delete (Array.prototype as any)[0]
  }
})

test("a lone surrogate is an invalid tag or zone", () => {
  expect(() => new Intl.DateTimeFormat("en", { timeZone: "\ud800" })).toThrow(RangeError)
  expect(() => Intl.getCanonicalLocales("en-\ud800")).toThrow(RangeError)
  expect(() => new Intl.DateTimeFormat("en", { calendar: "\ud800abc" })).toThrow(RangeError)
})

test("a zone file that is no zone is no time zone", () => {
  for (let name of ["Etc/Unknown", "posixrules", "Factory"]) {
    expect(() => new Intl.DateTimeFormat("en", { timeZone: name })).toThrow(RangeError)
  }
})

test("an app that replaces intrinsics changes nothing Intl does", () => {
  // The results are taken while the intrinsics are replaced, and compared
  // after they are back: expect itself calls some of them.
  let saved = {
    get: Object.getOwnPropertyDescriptor(Object.prototype, "get"),
    set: Object.getOwnPropertyDescriptor(Object.prototype, "set"),
    iterator: Array.prototype[Symbol.iterator],
    assign: Object.assign,
    defineProperty: Object.defineProperty,
    call: Function.prototype.call,
    isNaN: Number.isNaN,
    floor: Math.floor,
  }
  let results: unknown[] = []
  try {
    ;(Object.prototype as any).get = function () {
      return 1
    }
    ;(Object.prototype as any).set = function () {}
    Array.prototype[Symbol.iterator] = function () {
      throw new Error("iterator")
    }
    Object.assign = () => {
      throw new Error("assign")
    }
    Object.defineProperty = () => {
      throw new Error("defineProperty")
    }
    Function.prototype.call = () => {
      throw new Error("call")
    }
    Number.isNaN = () => true
    Math.floor = () => 7
    results = [
      Intl.getCanonicalLocales(["en", "EN-us"]).length,
      new Intl.DateTimeFormat("en", { timeZone: "UTC" }).format(0),
      new Intl.DateTimeFormat("en", {
        timeZone: "UTC",
        fractionalSecondDigits: 2,
      } as any).resolvedOptions().fractionalSecondDigits,
      new Intl.DateTimeFormat().resolvedOptions().timeZone,
    ]
  } finally {
    if (saved.get) Object.defineProperty(Object.prototype, "get", saved.get)
    else delete (Object.prototype as any).get
    if (saved.set) Object.defineProperty(Object.prototype, "set", saved.set)
    else delete (Object.prototype as any).set
    Array.prototype[Symbol.iterator] = saved.iterator
    Object.assign = saved.assign
    Object.defineProperty = saved.defineProperty
    Function.prototype.call = saved.call
    Number.isNaN = saved.isNaN
    Math.floor = saved.floor
  }
  expect(results).toEqual([2, "1/1/1970", 2, new Intl.DateTimeFormat().resolvedOptions().timeZone])
})

test("a BigInt where ToNumber is asked for is a TypeError", () => {
  expect(() => new Intl.DateTimeFormat("en", { timeZone: "UTC" }).format(5n as any)).toThrow(
    TypeError,
  )
})

test("a constructor whose new.target has no prototype object gives its own", () => {
  let target = function () {} as any
  target.prototype = null
  let made = Reflect.construct(Intl.DateTimeFormat, [], target)
  expect(Object.getPrototypeOf(made) === Intl.DateTimeFormat.prototype).toBe(true)
})

test("a long locale list is canonicalized in one pass", () => {
  let tags: string[] = []
  for (let i = 0; i < 40_000; i++) tags.push(`en-x-${i.toString(36).padStart(4, "0")}`)
  tags.push("en-x-0000")
  expect(Intl.getCanonicalLocales(tags).length).toBe(40_000)
  expect(Intl.DateTimeFormat.supportedLocalesOf(tags).length).toBe(40_000)
})

test("an offset zone formats up to 23:59, past what ICU4X names (as Node does)", () => {
  expect(new Intl.DateTimeFormat("en", { timeZone: "+18:00", timeStyle: "short" }).format(0)).toBe(
    "6:00 PM",
  )
  let format = (timeZone: string, timeZoneName: "short" | "longOffset") =>
    new Intl.DateTimeFormat("en-US", {
      timeZone,
      hour: "numeric",
      minute: "numeric",
      timeZoneName,
    }).format(0)
  expect([
    format("+23:59", "short"),
    format("+23", "longOffset"),
    format("-18:30", "short"),
  ]).toEqual(["11:59 PM GMT+23:59", "11:00 PM GMT+23:00", "5:30 AM GMT-18:30"])
  expect(new Intl.DateTimeFormat("en", { timeZone: "+2300" }).resolvedOptions().timeZone).toBe(
    "+23:00",
  )
})
