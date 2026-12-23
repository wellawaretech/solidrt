---
title: Add the Intl global
description: The rest of ECMA-402 beyond the time-zone DateTimeFormat of the intl-en-us item - more locales, PluralRules, NumberFormat, ListFormat, Locale, formatRange, the redefined toLocale methods, Collator, Segmenter, the icu_experimental parts - with what a full en-US build of the stable parts taught on 2026-12-22 (measured needs, ICU4X 2.4 range defects, number and plural rules, robustness, test262) and its sizes; which parts ship, for which locales, is open.
created: 2026-12-19
---

# Add the Intl global

## Where it stands

- 2026-12-20, the maintainer: flux ships no full `Intl`. It was planned
  in [wave-flux-web-standards](../done/wave-flux-web-standards.md) and
  taken out before any code: the cost is megabytes in every app.
- 2026-12-22, the maintainer: a time-zone cut ships, en-US only (`en` on
  the same data), behind the `intl` cargo feature:
  [intl-en-us](../done/intl-en-us.md). It holds the `Intl` global,
  `Intl.getCanonicalLocales` and `Intl.DateTimeFormat` (`format`,
  `formatToParts`, `resolvedOptions`, `supportedLocalesOf`) over ICU4X
  with every IANA zone, and the host zone from the C library.
- The same day a wider en-US cut was built and reviewed four times (a
  fifth review was stopped when the cut was decided):
  `PluralRules`, decimal `NumberFormat`, `ListFormat`, `Locale`,
  `supportedValuesOf`, `formatRange` and the redefined `toLocale*`
  methods. The maintainer took those parts out again ("take out what we
  do not need now"): the item had been asked for as a minimal subset.
  What the build taught is recorded here, so the parts can come back
  without a second discovery.

This direction is everything beyond the shipped cut.

## What common libraries call

The shipped cut answers two patterns:

1. **The host zone name**, read once at init with
   `new Intl.DateTimeFormat().resolvedOptions().timeZone`.
2. **Named-zone conversion** by a date library:
   `new Intl.DateTimeFormat("en-US", { timeZone, timeZoneName:
   "longOffset", ... }).formatToParts(epochMs)`, and a `RangeError` for
   an unknown zone.

What reaches the left-out parts:

- A message-format i18n library typically holds a cache over every
  `Intl` constructor (`PluralRules`, `NumberFormat`, `DateTimeFormat`,
  `ListFormat`, `RelativeTimeFormat`, `DisplayNames`, `Locale`), built
  lazily, not at module evaluation. It uses them to format translated
  messages (plurals, numbers, dates, lists, relative times), and it
  checks a locale with `Locale` and `DisplayNames`. Its init alone needs
  only pattern 1 (and `resolvedOptions().locale` when no default locale
  is given); formatting a message reaches the other constructors.
- A date library reaches pattern 2 only when the app makes a named zone;
  with no named zone the path is not taken.
- `localeCompare` and `toLocaleLowerCase` work without `Intl`.

To find what an app needs, bundle it unminified with any `Intl`
polyfill stubbed out, list every `Intl` reference by the package it
comes from, and trace the paths it runs with a logging `Proxy` over
`Intl` under Node.

The reason given for the wider cut, and what is left of it: an app or
library that decides with one test, `if (typeof Intl === "undefined")
loadPolyfills()`, loads no polyfill once a partial `Intl` exists, and a
message-format library then fails on the first missing constructor.
FormatJS's own setup tests each constructor (`shouldPolyfill`) and is not
affected. How common the whole-`Intl` test is was not measured. The
shipped cut documents that its `Intl` has only `DateTimeFormat`.

## The case for and against

For: an app's date and number display and its translation layer (plural
forms, list joins, sorted names) stand on `Intl`; every other runtime an
app shares code with has it; the polyfill route is slow, large in JS and
wrong for collation.

Against: the cost is native size in every app that does not use it
(Measurements: the floor is code and locale-free data, not the locales);
and the en-US build of
the stable parts took four review rounds, most of them in parts nobody
had asked for (`formatRange`, number rounding).

## What would make it worth doing

A measured need: an app or library
whose real paths call a left-out constructor, traced as above, or an
i18n library an app wants that the polyfill route makes too slow at
startup. Then the part comes back with the lessons below, one
constructor at a time, each with its own measurement.

## Other locales

Open: which locales ship beyond en-US, and what the default is. Until
then the data carries en-US alone (`en` is listed as available on the
same data), and `navigator.languages` does not change it. By the
standard's lookup an English variant resolves to `en` (`en-GB` gives
`resolvedOptions().locale` `"en"`, and `supportedLocalesOf(["en-GB"])`
is `["en-GB"]`, while the output is in US order); any other language
resolves to the default, `en-US`. A library that tests support for
`en-GB` that way gets `1/2/2026` for 2 January.

The case looked at on 2026-12-22, en-GB against en-US (read from Bun and
Node, both on ICU, one instant):

| | en-US | en-GB |
|---|---|---|
| `toLocaleString()` | `1/2/2026, 4:04:05 PM` | `02/01/2026, 16:04:05` |
| `dateStyle: "medium"` | `Jan 2, 2026` | `2 Jan 2026` |
| `dateStyle: "full"` | `Friday, January 2, 2026 at 4:04 PM` | `Friday, 2 January 2026 at 16:04` |
| default hour cycle | `h12` | `h23` (`4:04 pm` when 12-hour is asked) |
| short zone name, New York | `EST` | `GMT-5` |
| short zone name, Amsterdam | `GMT+1` | `CET` |
| `ListFormat` | `a, b, and c` | `a, b and c` |
| compact number | `1.2M` | `1.2m` |
| first day of the week | Sunday | Monday |

The same in both: plural rules, decimal numbers (`1,234,567.891`) and
long zone names.

What one locale other than en-US alone breaks: code that asks for
`"en-US"` by name (libraries do, for output they can parse) gets the
other locale by the lookup. The common zone-conversion idiom
`new Date(d.toLocaleString("en-US", { timeZone }))` then parses
`02/01/2026` as February 1, with no error, and `Invalid Date` from day
13 on. Tests and snapshots written on Node or a browser assume en-US.

The shape recommended when more locales come: carry en-US beside each
added locale, so a request by name is honoured; take the default from
the first of `navigator.languages` that the data carries, and en-US
where none is (what the other runtimes fall back to). In CLDR, en-GB
inherits from en-001 and en, so an English variant is a small delta;
other languages cost about 58 KB each on average (Measurements).

## What the en-US build of the other stable parts taught (2026-12-22)

Built over ICU4X 2.4 stable components with baked en-US data, reviewed
four times against Node 26.13.1 (ICU 78.3, CLDR 48) and a vendored
test262 subset, then taken out before it was committed, so the code is
not in the tree's history; what follows is what it found.

### The shape that worked

- **Placement.** The ECMA-402 rules (option tables, rounding, locale
  lookup, the range collapse) in `forge::intl` over plain values; the
  marshal and the option reading in `flux/src/standards_plugins/`
  (`intl.rs` and per-constructor JS sources); the host zone in ore.
- **Option reading in JS, in the standard's order.** A test262 run
  through a `Proxy` checks the order of every `Get`; the JS sources read
  the options as ECMA-402 lists them and hand forge a null-prototype
  record.
- **Results built with data properties.** rquickjs builds an array from
  a `Vec` with `set`, which reaches a setter an app put on
  `Array.prototype` (test262 `supportedLocalesOf-taint-Array.js`).
  Every array and object handed to JS is built with defined properties.
- **Captured built-ins.** The JS sources read every built-in through
  the helper captured at engine start (`intrinsics.js`), use index
  loops over their own arrays and no spread or destructuring, so an app
  that replaces `Array.prototype[Symbol.iterator]`, `Object.assign`,
  `Math.floor` or a getter on `Object.prototype` does not change a
  result. An app's own iterable is still read with its own iterator, as
  the standard says. The other standards sources:
  [standards-js-captured-intrinsics](../backlog/standards-js-captured-intrinsics.md).
- **Lone surrogates.** A tag, key, zone, currency or unit with a lone
  surrogate is a `RangeError`; a numeric string with one is `NaN`; a
  list item keeps it as given. Done in the JS sources, where the string
  is still UTF-16.
- **Left-out parts.** A left-out constructor is absent
  (`typeof Intl.Collator === "undefined"`), so a per-constructor
  polyfill can fill it; a left-out option value is a `RangeError` that
  names it. A static check that reports a use of a left-out constructor
  was tried three ways and split out:
  [check-left-out-intl-constructors](../backlog/check-left-out-intl-constructors.md).

### `NumberFormat` and `PluralRules`

- **ToRawPrecision** takes the rounding magnitude after rounding
  (`e - p + 1` with the rounded `e`). With the magnitude from before
  rounding, `roundingPriority` picks the wrong side when the rounding
  carries: Node gives `10.0` for
  `{maximumSignificantDigits: 2, minimumFractionDigits: 1,
  maximumFractionDigits: 1, roundingPriority: "morePrecision"}` on
  `9.99`, and `100.0` for three significant digits on `99.96`.
- **ToIntlMathematicalValue.** A string is an exact decimal; its
  magnitude is read from the text before any parse. Past the Number
  range it is an infinity; digits below what the options round at are
  cut, with one guard digit for a nonzero rest (`"0." + "9".repeat(1e6)`
  is `"1"`). A hex string past f64's bits is an infinity before any
  conversion (the conversion is quadratic).
- **BigInt.** `fixed_decimal` holds an `i16` magnitude, so a BigInt is
  exact up to 16,384 digits; past it the maintainer accepted a
  `RangeError` naming the limit (2026-12-22). Exact output past that
  needs a digit formatter of our own.
- **One owner of the digit limits.** `FRACTION_DIGITS_MAX` (100) and
  `SIGNIFICANT_DIGITS_MAX` (21) live in forge; the JS reads them.
- **What ICU4X 2.4 lacks for `NumberFormat`:** currency, percent and
  unit styles (only in `icu_experimental`), scientific and engineering
  notation, a number range pattern (`formatRange`), and the numbering
  systems other than `latn` in en-US. test262 lists 72 files on the
  left-out styles and notations and 14 on `formatRange`.
- **`PluralRules`** reads `notation` and `compactDisplay` too (a compact
  operand takes the compact exponent: `1M` is 1 with exponent 6), and
  `select` takes an exact string. ECMA-402's ResolvePluralRange gives
  the start's category when both ends format alike: cardinal
  `selectRange(1, 1)` is `one` where Node gives `other`; ordinal
  `selectRange(1, 2)` is `two` (UTS 35, the end's category) where Node
  gives `other`.
- Kept divergence: `roundingIncrement: 5` with `minimumFractionDigits:
  2` is valid by the ECMA-402 text; Node throws.

### `Locale` and `getCanonicalLocales`

- ICU4X 2.4 rejects a language subtag of 5 to 8 letters (`posix`), which
  BCP 47 allows; `und` maximizes and minimizes to itself (ICU4X's own
  test asserts it); `-u-` and `-t-` keyword value aliases are kept
  (`ca-islamicc`, ICU4C `islamic-civil`).
- `new Intl.Locale(tag, null)` must be a `TypeError`: ToString of the
  tag, then CoerceOptionsToObject, then the tag check.
- `Locale`'s info methods (`getCalendars`, `getWeekInfo`, ...) were
  left out (test262 lists them as a feature).
- `CanonicalizeLocaleList` deduplicates through a record: a linear scan
  of the seen tags is quadratic (29 s for 40,000 tags on a release
  `flux`; Node is quadratic too, 2.3 s).

### The redefined `toLocale*` methods

ECMA-402 redefines `toLocaleString` on `Date`, `Number`, `BigInt`,
`Array` and typed arrays, and `toLocaleDateString` and
`toLocaleTimeString`, over its formatters. QuickJS-ng's prototype
methods are writable, so no engine fork is needed. Found:

- QuickJS-ng's `Array.prototype.toLocaleString` does not pass `locales`
  and `options` on to the elements, so `Array` and `%TypedArray%` need
  redefining too.
- A detached typed array, or a view on a resizable buffer shrunk below
  its offset, is a `TypeError` (ValidateTypedArray).
- A cyclic array overflows the stack where V8 detects the cycle.
- With an `Intl` present but these methods not redefined (the shipped
  cut), `d.toLocaleString("en-US", { timeZone })` keeps QuickJS-ng's
  behaviour and ignores its options. A library that assumes ECMA-402
  there gets the host zone.

### `formatRange`

The part that came back in three review rounds.

- **The quarter-hour trap.** ICU4X quantizes each end's
  `ZoneNameTimestamp` to 15 minutes, and `resolve_difference` compares
  the zone (`has_same_zone`, `format/input.rs:160`). Two instants given
  their own timestamps are then different zones whenever they fall in
  different quarter hours, and ICU4X writes both ends in full; in the
  same quarter hour it takes the interval path. This alone explained
  "seconds dropped only within a quarter hour" and "the day period at
  both ends from 3:15 on". Give both ends one zone info when zone and
  offset are equal.
- **With one timestamp**, ICU4X 2.4 gives Node's forms where its range
  patterns work: `Jan 2 - 7, 2026`, `Jan 2 - Feb 11, 2026`,
  `3:04 - 4:04 PM`, `3 - 4 PM`, `Jan 2, 2026, 3:04 - 4:04 PM` (the
  glue is U+2009 U+2013 U+2009).
- **ICU4X 2.4 range defects** (plain `icu_datetime` 2.4.0 with
  `icu_datetime_data` 2.4.1, en-US, UTC, debug and release; the same
  through baked CLDR 49 data):
  - A date, a time and a zone name: the date-time glue of a
    `FormattedTimeRangeMixed` has a third placeholder with a zone
    (`{1}, {0} {2}`), and `write_glue_pattern` writes only `{0}` and
    `{1}`. Debug panics at `range/write.rs:235` ("Unexpected placeholder
    index in glue pattern"); release writes
    `"Jan 2, 2026, 3:04 - 4:04 PM "`, the zone missing and a space left.
  - Names the range pattern needs are not loaded. A long date without a
    time, a day with its weekday, and a month alone panic in debug at
    `range/write.rs:160` (`NamesNotLoaded(... Month(Format), length:
    Three)`) and write placeholders in release: `"M01 2 - 7, 2026"`,
    `"Fri, M01/2 - Wed, M01/7"`, `"M01 - M02"`. Node:
    `January 2 - 7, 2026`. Reachable from JS with an offset off the
    quarter hour (`timeZone: "+05:21"`) across local midnight, before
    the one-timestamp fix.
  - The zone name and the seconds are not written in a range
    (`3:04 - 4:04 PM` for a format with a zone; `3:04 - 3:05 PM` for
    15:04:05 to 15:05:05).
  - A weekday with a time writes minutes without padding
    (`"Friday 3:4 PM - Friday 4:4 PM"`), and a short date writes the year
    in full (`1/2/2026 - 1/7/2026`, Node `1/2/26 - 1/7/26`).
  - Not checked: a newer ICU4X release, other locales. These were an
    unfiled upstream note while flux used ranges; nothing was filed.
- **What forge did.** An allowlist of the field-set shapes ICU4X writes
  correctly at every distance (a debug-build test drove every shape
  through ranges at eight distances, where an assertion fails it); every
  other shape written by forge: on one local day, the date once and then
  the time range (Node's form); otherwise the two full formats joined by
  the glue. Parts relabelled with ECMA-402's sources (a field only one
  end shows, the separator and a trailing day period are `shared`).
- **The collapse rule.** ECMA-402 collapses by comparing the date
  fields from the era down to the smallest field the format shows, not
  the formatted strings: a string comparison writes `{hour, minute}`
  over five days as one time.
- **What still differed from Node** after all of it: a long or full
  date without a time wrote both full dates (`January 2, 2026 - January
  7, 2026`, Node `January 2 - 7, 2026`); a range with a zone name wrote
  both full times (`3:04 PM UTC - 4:04 PM UTC`, Node `3:04 - 4:04 PM
  UTC`); where a larger, hidden field differs, ICU4X writes the shown
  fields (`11 PM - 12 AM`) and Node adds the dates; on one day, ICU4C
  shortens a long zone name and drops an offset name, where forge kept
  the name the format asks for.

### test262 (intl402)

952 files vendored at commit 3bdf15a6 (1.41 MB as JSON, packed per
group by a script that reads a local checkout; nothing fetched at build
time), one engine per file, an expected-failures list checked both
ways (a listed file that passes fails the run).

- The harness's `testWithIntlConstructors` starts with `Collator`; with
  `Collator` absent, 24 files failed before reaching any shipped
  constructor (the first review's rerun of the 24 with `Collator` taken
  out). Taking it out of the list (one patched line, recorded in the
  data README) made 21 pass; 2 more failed on the `Array.prototype`
  setter defect above and passed once it was fixed; 1 constructs
  `Collator` itself.
- With all the stable parts: 176 not run by a listed feature (Temporal,
  the locale info methods, other calendars' eras, cross-realm, the
  normative-optional legacy constructors, `dayPeriod`,
  RelativeTimeFormat, DisplayNames); of the 776 run, 623 passed and 153
  were listed: other locales (28), left-out styles and notations (72),
  `NumberFormat` `formatRange` (14), one file that constructs
  `Collator`, other calendars (9) and numbering systems (5), `h24` (3),
  and the ICU4X divergences (21).
- The seven groups took 6 s of test host time on a debug `flux`.

### Other ICU4X 2.4 divergences from ICU4C (en-US)

These hold for the shipped `DateTimeFormat` too, and are in flux-types'
README there:

- A weekday with a time is glued with a comma (`Fri, 10 AM`; ICU4C
  `Fri 10 AM`), a date with a zone name with a space
  (`1/2/2026 GMT-05:00`; ICU4C `1/2/2026, GMT-05:00`).
- The long offset at zero is `GMT+00:00` (ICU4C `GMT`).
- A short date of a year far from now writes it in full (`5/1/1886`;
  ICU4C `5/1/86`); a year before 1000 gets an era (`999 AD`), and no
  ICU4X year style removes it.
- A lone `{ minute }` widens to the nearest skeleton (`10:04 AM`).
- `hourCycle: "h24"` and the `dayPeriod` option are not carried.

### Sizes of the en-US stable build

Measured 2026-12-22 on linux x86-64 (`release` profile, stripped), each
binary with and without the `intl` feature as it was then (the stable
parts above, all en-US data):

| build | without `intl` | with `intl` | `intl` adds |
|---|---|---|---|
| `flux` (`make -C flux flux`) | 60,741,320 | 61,957,672 | +1,216,352 (+2.0%) |
| runtime (`make runtime`, `solidrt`) | 80,088,328 | 81,249,384 | +1,161,056 (+1.4%) |

Per call on that build (release): a reused `DateTimeFormat.format`
about 2.6 us, a reused `NumberFormat.format` about 1.4 us,
`(x).toLocaleString()` about 1.2 to 1.3 us; engine start +0.57 ms for the
JS sources built at start. The shipped cut's own size is in
[intl-en-us](../done/intl-en-us.md).

## The shape of the rest

The data seam, the ore time zone fact, `jiff` and the placement landed
with [intl-en-us](../done/intl-en-us.md). What this direction adds
builds on them:

- **One part at a time, on a measured need** (above), each with its
  test262 group and a release measurement.
- **An opt-in build feature** for what costs megabytes (more locales,
  `Collator`, `Segmenter`): `intl-*` cargo features at forge, flux and
  lattice, in the [module-feature-flags](../backlog/module-feature-flags.md)
  shape, off in the stock runtime; an app that wants one builds a custom
  runtime with it. Without it, the constructor is absent. The dev client
  carries every feature, so it has to tell an app that uses a part its
  packed runtime will not have; otherwise the app works in dev and fails
  packed.
- **ICU4X, as Boa uses it.** All of ECMA-402 that ICU4X backs; a part it
  does not back throws a `RangeError` naming the option, never ignored.
  Currency, percent, unit, relative time, display names and durations
  exist only in the pre-release `icu_experimental`, which the dependency
  rule forbids without a recorded exception.
- **One data seam.** One forge module names the data provider; the
  formatters are built through it with the `try_new_unstable`
  constructors, without the ICU crates' `compiled_data`, so the locale
  set is a data choice (a baked set, a blob at pack time) and not an API
  change. Every requested locale resolves by the standard's lookup, and
  `resolvedOptions().locale` and `supportedLocalesOf` show what was used.
- **The default locale** is the first of `navigator.languages` the data
  carries.

## Prior art

- **ECMA-402** (the 2025 edition) is the contract: `Intl.getCanonicalLocales`,
  `Intl.supportedValuesOf`, `Locale`, `Collator`, `NumberFormat`,
  `PluralRules`, `DateTimeFormat`, `ListFormat`, `RelativeTimeFormat`,
  `DisplayNames`, `Segmenter`, `DurationFormat`, and the ECMA-262 methods it
  redefines (`toLocaleString` on Number, BigInt, Date, Array and typed
  arrays, `toLocaleDateString`, `toLocaleTimeString`, `localeCompare`,
  `toLocaleLowerCase`, `toLocaleUpperCase`).
- **V8 (Chrome, Node, Deno) and SpiderMonkey** sit on ICU4C with the whole
  CLDR set in one data file (about 10 MB in Chrome), time zone rules
  included, updated with the engine. Shared shape: all locales, data beside
  the engine, one build flag that leaves Intl out (`typeof Intl` is then
  `"undefined"` and the `toLocale*` methods keep their ECMA-262 behaviour).
- **Hermes** has no ICU of its own: it calls the platform's (android.icu
  through JNI, Foundation on Apple) and is partial and different per
  platform. Rejected shape: one app would format differently per OS, and
  Linux and Windows have no such platform library to lean on.
- **Boa** is the one engine on ICU4X. Read 2026-12-20 (its engine manifest
  and `builtins/intl`): the stable `icu_*` crates with their `unstable`
  cargo features on, `fixed_decimal`, `sys-locale`, `iana-time-zone`, a
  separate time zone provider crate, and seven constructors: Locale,
  Collator, ListFormat, NumberFormat, PluralRules, DateTimeFormat,
  Segmenter. No RelativeTimeFormat, DisplayNames or DurationFormat: those
  need `icu_experimental`, which it does not depend on.
- **ICU4X's own ECMA-402 adapter** exists (`icu4x_ecma402` 0.9.0 over
  `ecma402_traits`) but is a small, old side crate that does not track
  ICU4X 2.x. Not used.
- **ICU4X 2.4** (current on crates.io 2026-12-20: `icu` 2.4.0, some
  components 2.4.1). What it gives, read from the 2.4 sources:
  - stable: locale parsing, canonicalization, likely subtags, fallback
    (`icu_locale`), plural rules, decimal formatting, list formatting,
    collation, grapheme/word/sentence segmentation, date and time
    formatting in every CLDR calendar with time zone names, case mapping;
    the `fieldbag::DateTimeFieldBag` (behind `unstable`) made for the
    ECMA-402 option bag;
  - behind the `unstable` cargo feature of a stable crate: plural ranges
    (`selectRange`), `CompactDecimalFormatter` (notation `compact`),
    `DateRangeFormatter` (`formatRange`, with the defects above);
  - only in `icu_experimental` 0.7.0 ("pre-release components, all code
    unstable"): currency, percent and unit formatting, relative time,
    display names, duration formatting;
  - not there (read in the 2.4.0 and 0.7.0 sources): a scientific or
    engineering formatter (`fixed_decimal` has a `ScientificDecimal`
    type, but `icu_decimal` has no formatter for it and `DecimalSymbols`
    carries no exponent symbol); a number range pattern (`icu_decimal`
    has none; only `icu_plurals` has ranges); unit names outside the
    five categories area, duration, length, mass and volume
    (`icu_experimental::measure::category`), so no byte, temperature or
    degree; display names other than region, script, variant, language
    and locale (`displaynames.rs`); a flexible day period field in the
    field set builder (`icu_datetime::builder`); an `h24` hour cycle;
    a year style without an era for years before 1000;
  - ICU4X is not a time zone database: its own offset calculator is
    deprecated since 2.1 as "a bad approximation of a time zone
    database". It formats a zone's names; the offset at an instant must
    come from outside (`jiff`, or the C library for the host zone).

## Measurements

A throwaway crate outside the repository (2026-12-20, linux-x64-gnu, rustc
1.100.1, fat LTO, one codegen unit, stripped: the `release-opt` settings),
ICU4X 2.4 with `compiled_data`, each formatter called with a locale from
argv so nothing folds away. The baseline is the same binary with the `url`
crate only (it already links ICU4X's normalizer and properties).

| build | binary | over baseline |
|---|---|---|
| baseline (`url` only) | 0.53 MB | |
| + locale (canonicalize, likely subtags, fallback) | 0.71 MB | +0.17 MB |
| + plurals (with ranges) | 0.74 MB | +0.21 MB |
| + decimal (with compact) | 0.80 MB | +0.27 MB |
| + list | 0.86 MB | +0.33 MB |
| + case mapping | 0.74 MB | +0.21 MB |
| + collator | 1.92 MB | +1.39 MB |
| + segmenter (grapheme, word with dictionary and LSTM, sentence) | 2.94 MB | +2.41 MB |
| + datetime (every calendar, zone names) | 5.28 MB | +4.75 MB |
| all stable components, 186 locales | 9.15 MB | **+8.62 MB** |
| experimental parts alone (relative time, display names, currency, percent) | 6.87 MB | +6.34 MB |
| everything, 186 locales (ICU4X's `recommended` set, what `compiled_data` is) | 15.22 MB | **+14.69 MB** |
| everything, ten locales (en de fr es it nl pt ja zh ko, own baked data) | 5.65 MB | +5.12 MB |
| everything, `en` only | 4.45 MB | +3.92 MB |
| stable only, ten locales | 4.90 MB | +4.37 MB |
| stable only, `en` only | 4.19 MB | +3.66 MB |

(Each single-component row includes the locale row.) What the table says:

- The floor is about 3.9 MB: code plus the data no locale owns (the
  collation root, the CJK dictionary and the LSTM models of the word
  segmenter, the zone identifiers). The 186 locales are the other 10.8 MB,
  about 58 KB a locale on average.
- The everything build compresses to 4.74 MB with zstd -19, so the full
  set is about +4.5 MB on the wire and +14.7 MB on disk.
- The small sets were built with ICU4X's own mechanism for custom compiled
  data: `icu4x-datagen --format baked -l <locales>` writes a data
  directory, and the `icu_*_data` crates compile that in when
  `ICU4X_DATA_DIR` names it at build time. No code of ours is involved.
- As a blob for the runtime provider (`icu_provider_blob`), the same data
  is 14.95 MB for 186 locales, 5.36 MB for the ten, 0.79 MB with none
  (zstd -19: 4.39, 2.35 and 0.28 MB). The baked form is not larger than
  the blob, and needs no deserialization.
- The time zone database: `jiff` 1.1.1 reading the system database adds
  about 0.35 MB over an empty binary; the bundled copy (`jiff-tzdb`) adds
  0.25 MB more.

Android and iOS: the data is the same bytes on every architecture, so each
ABI's `libmain.so` (arm64-v8a, armeabi-v7a, x86_64) and the iOS executable
grow by the same +14.7 MB unpacked, about +4.5 to 5 MB in a compressed APK
or IPA per ABI. Not built for those targets here; the crates are plain Rust
with no per-target code, so the desktop figure is taken as the estimate.

Against the runtime (about 40 MB at `release-opt`,
[runtime-optimization](../horizon/runtime-optimization.md)): +37% for the
full set with the experimental parts, +22% for the stable components only.

One ICU4X in the tree: resolving with `url` =2.5.8 beside the 2.4
components moved `icu_normalizer`, `icu_properties`, `icu_collections`,
`icu_provider` and `icu_locale_core` from 2.2.0 to 2.4.0 and left one copy
of each. `idna_adapter` 1.2.2 asks `icu_normalizer` and `icu_properties`
"2.2", a caret requirement that 2.4.0 meets; `icu_experimental` 0.7.0
asks both "~2.4.0". So one copy is possible, and a later bump of the
ICU4X pins must move `icu_experimental` in the same change.
