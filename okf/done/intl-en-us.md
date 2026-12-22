---
title: Add an en-US Intl to flux
description: flux has no Intl, so code cannot learn the host's IANA time zone or convert between named zones without a 1.4 MB polyfill; ship an en-US Intl with getCanonicalLocales and DateTimeFormat (every IANA zone, the host zone from the C library) over ICU4X and jiff's zone rules, and leave the rest on the intl horizon (cut to that scope by the maintainer, decided question 8).
created: 2026-12-22
completed: 2026-12-23
---

# Add an en-US Intl to flux

## Symptom

`typeof Intl` is `"undefined"` on flux. Two common patterns cannot work
without a polyfill:

1. **The host zone name.** i18n and date libraries read it once at
   init with `new Intl.DateTimeFormat().resolvedOptions().timeZone`.
   `Date` knows the host offset (DST included), but nothing gives the
   zone's name.
2. **Named-zone conversion.** Date libraries build
   `new Intl.DateTimeFormat("en-US", { timeZone, timeZoneName:
   "longOffset", ... })`, read offsets with `formatToParts(epochMs)`, and
   test a zone name by catching the `RangeError` of an unknown zone.
   This needs tz data, which a stub cannot fake.

The polyfill route (FormatJS, English data, the golden tz set) is 1.4 MB
minified, parsed at startup, with its arithmetic in JS on every call.

## Decisions (2026-12-22)

- **One locale: en-US.** It is the default locale and the only one the
  data carries. A request for any other locale resolves to `en-US` by
  the standard's lookup: `resolvedOptions().locale` is `"en-US"` and
  `supportedLocalesOf(["de"])` is `[]`. `en` is available beside it, on
  the same data (decided question 2 of the plan). `navigator.languages` does not
  change the default. More locales, and a default that follows the
  device, are decisions of the [intl](../horizon/intl.md) horizon.
- **The cut** (as cut by the maintainer, decided question 8):

  | Ships | Left out (on the horizon) |
  |---|---|
  | `Intl.getCanonicalLocales` | other locales, `Intl.supportedValuesOf` |
  | `DateTimeFormat`: the Gregorian calendar, every IANA zone and offset zones, `dateStyle`/`timeStyle`, the component options, `hourCycle`/`hour12`, every `timeZoneName` value; `format`, `formatToParts`, `resolvedOptions`, `supportedLocalesOf` | `formatRange`, `formatRangeToParts`; other calendars (a `calendar` option falls back to `gregory`, as the standard does for an unsupported calendar), `dayPeriod`, `hourCycle: "h24"` |
  | | `Locale`, `PluralRules`, `NumberFormat`, `ListFormat`, `Collator`, `Segmenter`, `RelativeTimeFormat`, `DisplayNames`, `DurationFormat` |
  | | the redefined `toLocale*` methods: `Date`, `Number`, `BigInt`, `Array` and the typed arrays keep QuickJS-ng's own (they ignore `locales` and `options`), as do `localeCompare`, `toLocaleLowerCase`, `toLocaleUpperCase` |

  The plan first shipped the stable en-US parts (`PluralRules`, decimal
  `NumberFormat`, `ListFormat`, `Locale`, `supportedValuesOf`,
  `formatRange`, the redefined `toLocale*` methods); they were built,
  reviewed and taken out again. What they taught is in the
  [intl](../horizon/intl.md) horizon note.

- **A left-out option throws.** An option value the standard accepts
  but this build does not carry (`style: "currency"`) throws a
  `RangeError` that names the option and says it is not in this build.
  It is never ignored. A left-out constructor is absent
  (`typeof Intl.Collator === "undefined"`), so a library that tests per
  constructor (FormatJS's `shouldPolyfill` does) can still polyfill it.
  Prior art for a partial `Intl`: Hermes.
- **An optional module.** `intl` is a cargo feature at every layer, in
  the [module-feature-flags](../backlog/module-feature-flags.md) shape: forge
  owns the ICU4X and `jiff` dependencies (`intl = [...]`), flux passes
  it through and gates the globals, the redefined `toLocale*` methods
  and an `"intl"` capability, lattice lists it in `default` and in `go`,
  and the `flux` binary's Makefile names it. The stock runtime and the
  player carry it; a custom runtime with `default-features = false`
  leaves it out, and then `typeof Intl` is `"undefined"` and the
  `toLocale*` methods stay QuickJS-ng's, as today. The ore time zone
  fact is not behind it (ore is feature-free, and the fact is cheap).
  Telling an app at build time that its trimmed runtime lacks a module
  is the open check of module-feature-flags, which `intl` joins.
- **Why not a time-zone-only cut.** (Superseded by decided question 8:
  the time-zone cut ships.) Once `typeof Intl` is `"object"`, a
  library stops taking its fallback. With only `DateTimeFormat`, a
  message-format library breaks at load instead of in a polyfill; with
  `PluralRules`, `NumberFormat` and `ListFormat` present, it works. Those
  three are about 0.04 to 0.17 MB each (horizon measurements).

## Placement

- **ore**: the system time zone, a new fact: the IANA name, `None` where
  the platform does not report it (ECMA-402 then uses `"UTC"`). Per
  platform: Linux the `/etc/localtime` link, macOS and iOS
  `NSTimeZone`, Android the JVM default zone through JNI, Windows the
  Windows zone id mapped to IANA (CLDR's `windowsZones`).
  `iana-time-zone` =0.1.65 is in the lock already; use it where it
  answers, our own code where it does not.
- **forge::intl**: the formatters over plain Rust values, the one data
  seam (the `try_new_unstable` constructors over a baked en-US provider,
  so a later locale set is a data change, not an API change), and the
  zone rules over `jiff`: the system tzdb where the platform has one
  (Linux, macOS, iOS, Android), the bundled `jiff-tzdb` on Windows.
- **flux/src/standards_plugins/**: the marshal, the option-bag reading
  in the order ECMA-402 gives, and the redefined `toLocale*` methods
  (QuickJS-ng's prototype methods are writable, so no engine fork). The
  globals install lazily: no ICU4X formatter is built at engine start.
- **The baked data**: generated once with a pinned `icu4x-datagen`
  (`--format baked -l en-US`) and checked in, regenerated with every
  ICU4X bump. Nothing is fetched at build time.

## Dependencies

New, and the maintainer approves them before code: `jiff`, `jiff-tzdb`,
and the stable ICU4X 2.4 components `icu_datetime`, `icu_plurals`,
`icu_decimal`, `icu_list`, `icu_locale` (with their `unstable` features
for `formatRange`, `selectRange` and compact notation, as Boa uses them).
`icu_locale_core` and the other ICU4X 2.x crates in the lock move from
2.2 to 2.4; the horizon note's overlap check shows one copy of each
stays possible. Each is an exact pin, with its row in
`.github/TOOLCHAIN.md` where it applies.

## Work

1. The ore time zone fact, on every target.
2. `forge::intl` behind the `intl` feature: the data seam, the zone
   rules, the formatters.
3. The flux marshal and the redefined `toLocale*` methods, the `"intl"`
   capability, and the feature passthrough in lattice and the `flux`
   binary.
4. **Size rows.** Stripped release `flux` and runtime, with and without
   `intl`, recorded here and in the horizon note's Measurements.
5. **The type check.** TypeScript's `lib: ["ESNext"]` declares all of
   `Intl`, so `sol check` accepts `new Intl.Collator()`, which throws a
   `TypeError` at run time. Settle in the plan how flux-types or `sol
   check` reports a left-out constructor; documenting it alone is the
   fallback, not the goal.
6. Docs: `packages/flux-types/README.md` (the "`Intl` is not provided"
   section becomes what is provided and what is left out),
   `docs/runtime/index.md` (the `Intl` sentences of "not there, on
   purpose"), the trap line in `packages/cli/src/init/scaffold/AGENTS.md`.
7. Release measurements before and after: engine start with an empty
   script, the binary size, and a `format` call on a reused
   `DateTimeFormat`.

## Done looks like

- The two patterns of the Symptom run on flux with no polyfill: the
  host zone's IANA name; offsets of named zones at given instants,
  across a DST change, with `RangeError` on an unknown zone.
- `new Intl.DateTimeFormat().format(d)` and `d.getHours()` agree on the
  host zone on every desktop target (the ore fact and QuickJS-ng's local
  offset must not disagree).
- `flux/tests/intl.test.ts` covers `DateTimeFormat` and
  `getCanonicalLocales` against the output of a reference engine for
  en-US, each left-out option's `RangeError`, each left-out
  constructor's absence, and the lookup of a non-en-US locale. The
  test262 `intl402` tests of the `Intl` object and `DateTimeFormat`
  pass, with a list of the expected failures that names the left-out
  parts.
- A lattice build with `default-features = false` links no ICU4X
  formatter crate and no `jiff` (`cargo tree`), reports no `"intl"`
  capability, and has `typeof Intl === "undefined"`.
- The size rows are in the horizon note; the release measurements are
  in this item's report.
- The docs of Work step 6 say what is true.

## Plan

Written 2026-12-22. Every fact below was read in the sources or run in
a throwaway crate outside the repository (linux x86-64, rustc 1.100.1):
the ICU4X 2.4 and jiff 1.1.1 sources in the cargo registry, QuickJS-ng
as rquickjs-sys 0.15.0 vendors it, the TypeScript 7.0.2 lib files, Node
26.13.1 (ICU 78.3, CLDR 48) and Bun 1.4.5 for reference output, and
test262 at commit 3bdf15a6. What was not checked is listed at the end.

### Decisions

1. **Pins.** forge, all optional, all behind `intl`, all with
   `default-features = false` (so no `compiled_data` and no `icu_*_data`
   crate):

   | crate | pin | features |
   |---|---|---|
   | `icu_datetime` | =2.4.0 | `unstable` (`fieldbag`, `range`) |
   | `icu_time` | =2.4.0 | `unstable` |
   | `icu_calendar` | =2.4.0 | |
   | `icu_plurals` | =2.4.0 | `unstable` (ranges) |
   | `icu_decimal` | =2.4.0 | `unstable` (compact), `alloc` |
   | `icu_list` | =2.4.0 | `alloc` |
   | `icu_locale` | =2.4.1 | |
   | `icu_locale_core` | =2.4.0 | `alloc` |
   | `icu_locale_fallback` | =2.4.0 | (a type of the baked data) |
   | `icu_pattern` | =0.5.1 | `alloc` (a type of the baked data) |
   | `icu_provider` | =2.4.0 | `baked`, `alloc` |
   | `fixed_decimal` | =0.7.3 | `ryu` (a `Number` to its shortest decimal) |
   | `writeable` | =0.6.4 | |
   | `zerovec` | =0.11.9 | (named by the baked data) |
   | `zerotrie` | =0.2.5 | (named by the baked data) |
   | `jiff` | =1.1.1 | `std`, `tzdb-zoneinfo`, `tzdb-concatenated`, `tzdb-bundle-platform` (now `tzdb-bundle-always`, see the review of the cut) |

   ore: `iana-time-zone` =0.1.65 (in the lock already, through rxing and
   chrono). The generator: `icu4x-datagen` 2.4.0, a developer tool, not
   a dependency. These are the current releases on crates.io
   (`icu_locale` is 2.4.1, the others 2.4.0; `icu_datetime_data` 2.4.1
   is not used). The throwaway crate built with exactly this table.
   Rejected: `icu_experimental` (pre-release), `icu4x_ecma402` (old, not
   on 2.x), jiff's `tz-system` (the system zone is ore's fact), ICU4X's
   `unstable_jiff_0_2` bridge (it is for jiff 0.2; forge converts
   through plain values: epoch milliseconds, offset seconds).
2. **One ICU4X copy.** Resolved together with `url` =2.5.9, the lock
   holds one copy of each ICU4X crate: `icu_collections`,
   `icu_locale_core`, `icu_normalizer`, `icu_normalizer_data`,
   `icu_properties`, `icu_properties_data` and `icu_provider` move from
   2.2.0 to 2.4.0, and `zerovec`, `zerotrie`, `tinystr`, `litemap`,
   `writeable`, `yoke`, `zerofrom` and `potential_utf` move to the
   versions 2.4 asks for. The only user of them today is `idna_adapter`
   1.2.2 (caret 2.2); harfrust's ICU4X dependencies are optional and
   off. So the bump changes the Unicode data under `url` and nothing
   else: step 2 runs the forge url tests and `flux/tests/url-wpt.test.ts`
   and brings its expected-failures list in line.
3. **The baked data.** Checked in at `forge/src/intl/data/` (38 files,
   390 KB of Rust source, ASCII only), generated by
   `scripts/gen-intl-data.ts`, which refuses a datagen other than 2.4.0
   and runs:

   ```
   icu4x-datagen --format baked --pretty --use-separate-crates \
     --no-internal-fallback --deduplication none --locales en-US \
     --cldr-tag 49.0.0 --icuexport-tag release-79.1rc --tzdb-tag 2026e \
     --attribute-filter 'numbering_system=/^latn$/' \
     --markers <the 37 markers below> --out forge/src/intl/data --overwrite
   ```

   The tags are the ones ICU4X 2.4 names as tested
   (`icu_provider_source`), written out so that a run does not depend on
   "latest". The tool is installed with `cargo install icu4x-datagen
   --version 2.4.0 --locked --features unstable` (`unstable` is needed
   for `PluralsRangesV1`; after the scope cut every kept marker is
   stable, and a generator built without `unstable` writes the same
   files). It downloads CLDR when it runs; that is a
   developer step, and nothing is fetched at build time. The markers:
   `DatetimeNamesDayperiodV1`, `DatetimeNamesMonthGregorianV1`,
   `DatetimeNamesWeekdayV1`, `DatetimeNamesYearGregorianV1`,
   `DatetimePatternsDateGregorianV1`, `DatetimePatternsGlueV1`,
   `DatetimePatternsRangeDateGregorianV1`, `DatetimePatternsRangeGlueV1`,
   `DatetimePatternsRangeTimeV1`, `DatetimePatternsTimeV1`,
   `DecimalCompactLongV1`, `DecimalCompactShortV1`, `DecimalDigitsV1`,
   `DecimalSymbolsV1`, `ListAndV1`, `ListOrV1`, `ListUnitV1`,
   `LocaleAliasesV1`, `LocaleLikelySubtagsExtendedV1`,
   `LocaleLikelySubtagsLanguageV1`, `LocaleLikelySubtagsScriptRegionV1`,
   `PluralsCardinalV1`, `PluralsOrdinalV1`, `PluralsRangesV1`,
   `TimezoneIdentifiersIanaCoreV1`, `TimezoneIdentifiersIanaExtendedV1`,
   `TimezoneNamesCitiesOverrideV1`, `TimezoneNamesCitiesRootV1`,
   `TimezoneNamesEssentialsV1`, `TimezoneNamesGenericLongV1`,
   `TimezoneNamesGenericShortV1`, `TimezoneNamesLocationsOverrideV1`,
   `TimezoneNamesLocationsRootV1`, `TimezoneNamesSpecificLongV1`,
   `TimezoneNamesSpecificShortV1`, `TimezoneNamesStandardLongV1`,
   `TimezonePeriodsV1`. The list was taken from a binary that calls
   every constructor of decision 5 (`--markers-for-bin`), then written
   out; the explicit command gave the same files. A constructor added
   later fails to compile until its marker is in the list, because the
   provider does not implement it.
   Rejected: `ICU4X_DATA_DIR` with the `icu_*_data` crates (an
   environment variable every build would need, and it goes through
   `compiled_data`); a blob read at run time (it deserializes, and is
   not smaller); the internal fallback of the baked provider (it needs
   `icu_locale_fallback/compiled_data`; with one locale and no
   deduplication the output is the same, checked by a diff of every
   formatter's output). The fallback comes back with the second locale,
   as a data change.
4. **The provider seam.** `forge/src/intl/data.rs` is the one module
   that names the data: `pub(super) struct Provider;` with
   `include!("data/mod.rs")` and `impl_data_provider!(Provider)` inside
   a private module that allows clippy on the generated code. The crate
   root gets `extern crate alloc;` under the feature (the generated code
   names `alloc::`). Every formatter is built with its
   `try_new_*_unstable(&Provider, ..)` constructor. The generated macros
   are `#[macro_export]` and `#[doc(hidden)]`, as in ICU4X's own data
   crates. `forge/src/intl/data/README.md` holds the command, the tags
   and "regenerate with every ICU4X bump".
5. **What backs each part** (superseded in part by decided question 8:
   only the locale and date parts stay) (all run in the throwaway crate):
   - `Locale`, `getCanonicalLocales`: `icu_locale_core::Locale`,
     `LocaleCanonicalizer::try_new_extended_unstable`,
     `LocaleExpander::try_new_extended_unstable`.
   - `PluralRules`: `PluralRulesWithRanges::try_new_{cardinal,ordinal}_unstable`.
   - `NumberFormat`: `DecimalFormatter::try_new_unstable` and
     `CompactDecimalFormatter::try_new_{short,long}_unstable`. The digit
     options, the nine rounding modes, the rounding increment (1, 2, 5,
     25 at a position: every ECMA-402 increment is one of them shifted),
     the sign display and the grouping strategy are all in
     `fixed_decimal` and `icu_decimal`. forge rounds per ECMA-402 itself
     and gives compact the significand through `format_with_exponent`.
     ICU4X carries no NaN or infinity symbol: forge holds CLDR root's
     (`NaN`, the infinity sign as an escape) as two named constants.
     The compact formatter writes no parts: forge formats the
     significand with the decimal formatter, finds it in the compact
     string and names the rest `compact` and `literal`.
   - `ListFormat`: `ListFormatter::try_new_{and,or,unit}_unstable`.
   - `DateTimeFormat`:
     `FixedCalendarDateTimeFormatter<Gregorian, CompositeFieldSet>` and
     `FixedCalendarDateRangeFormatter` (so only Gregorian data is
     needed). The component options go through ICU4X 2.4's
     `fieldbag::DateTimeFieldBag`, which was made for the ECMA-402
     option bag; `dateStyle` and `timeStyle` through `FieldSetBuilder`
     (full: YMDE long, long: YMD long, medium, short; time full: seconds
     with the long specific zone, long: seconds with the short specific
     zone, medium: seconds, short: minutes). The hour cycle goes through
     the formatter preferences (the bag's own `hour_kind` field has no
     effect in 2.4.0). All six `timeZoneName` values map to a zone
     style. Parts come from `write_to_parts`; forge flattens the nested
     `integer` parts and drops empty ones.
   - Zone identifiers: `IanaParser` for the BCP 47 id ICU4X formats
     names by, `IanaParserExtended` for "is this id its own canonical".
6. **Where ICU4X 2.4 differs from ICU4C for en-US.** (The range,
   plural and `Locale` items left with decided question 8; the date
   items stay, in flux-types' README.) All inside what
   ECMA-402 leaves to the implementation, all recorded as literals in
   the tests with the reason:
   - A component bag that is no semantic skeleton is widened to the
     nearest one: `{minute}` gives `10:04 AM`, `{year, day}` gives
     `Jan 2, 2026`, mixed widths take one length, narrow month and
     weekday become abbreviated. `resolvedOptions()` reports the fields
     that are rendered (`DateTimeFieldBag::from_field_set_builder`), not
     the ones asked for: that is the observable.
   - `formatRange` (as of the fourth review). Both ends share one zone
     info when ICU4X writes the range, so ICU4X's interval path decides
     the form and gives ICU4C's (`Jan 2 - 7, 2026`, `3:04 - 4:04 PM`);
     its parts are re-sourced to ECMA-402's (a field one side alone
     shows, and the separator, are `shared`). The rule of
     dateFieldsPracticallyEqual comes first (one date, `shared`). A range
     on one local day of a format with a date and a time is the date
     once (`shared`), the glue `", "` (CLDR's standard dateTimeFormat,
     which ICU4C's interval fallback takes), then the range of the time
     fields alone. ICU4X's interval path is taken only for the field-set
     shapes it writes correctly at every distance (`icu_range_writes`,
     measured against plain ICU4X, the upstream note); the others are
     the two full formats joined by the range glue: seconds, a zone
     name, a long or full date without a time (ICU4C `January 2 - 7,
     2026`), a day with its weekday, a month alone, a weekday with a
     time, a short date (`1/2/26 - 1/7/26`, which is ICU4C's form too).
     Where a larger field than the format shows differs, forge writes
     the shown fields and ICU4C adds the larger ones. On one day ICU4C
     writes a long zone name short and leaves out an offset name; forge
     keeps the format's own name.
   - An ordinal `selectRange` takes the end's category (UTS 35 plural
     ranges): `1..2` is `two`, ICU4C `other`.
   - The short specific name of a zone at offset zero is `GMT+0`
     (ICU4C: `GMT`).
   Chosen: ship these as ICU4X gives them. Rejected: our own en-US
   patterns in forge (hand-written locale data, and the seam would no
   longer be a data change).
7. **Left-out option values, beyond the item's table.** Found in the
   probe, same rule (a `RangeError` that names the option):
   `hourCycle: "h24"` (ICU4X formats h11, h12 and h23 only) and the
   `dayPeriod` option (the field set has no flexible day period: it
   prints `10 AM`). `-u-hc-h24` in a locale tag is not an option value:
   it is ignored as an unsupported extension value, as the standard's
   ResolveLocale does. A `numberingSystem` other than `latn` falls back
   to `latn`, like `calendar`.
8. **The ore fact** (redesigned in the third review, decided question
   6). `ore/src/timezone.rs`, feature-free, answers two things:
   - `local_offset_at(epoch_seconds) -> i32`: the local zone's offset
     as the engine's `Date` reads it, from the same C library call
     QuickJS-ng makes (`getTimezoneOffset` in `quickjs.c`):
     `localtime_r`'s `tm_gmtoff` on Unix, with its clamp to a 32-bit
     `time_t` where `time_t` has 32 bits; `GetTimeZoneInformation` on
     Windows (the bias of now, daylight bias added in daylight time).
     No `tzset` of ore's own: the C library initialises the zone as it
     does for the engine, so the two read the same thing for every `TZ`
     form and across a change the C library follows.
   - `local_zone_name() -> Option<String>`: the platform's name of the
     zone, a display hint, pinned where the C library pins the zone:
     read once on glibc (`localtime_r` reads the zone once per process),
     read again when `TZ` changes on musl (`do_tzset` compares the `TZ`
     value with the last one); elsewhere the platform follows a change
     itself (the coordinator's decision after the third review): read
     again on macOS and Windows when a cheap key of the setting changes
     (the `/etc/localtime` link target, Windows' `TimeZoneKeyName`),
     since their name read is costly (a CoreFoundation reset and copy, a
     WinRT `Calendar`), on every call on iOS and Android (a system
     property). Windows checks the name at the present instant only
     (decision of the fourth review). Unix: `TZ` when set (empty is `UTC`, a
     leading `:` dropped, a path named by the part after its `zoneinfo`
     component through its links, a leading `posix/` or `right/`
     dropped, any other value as it is); else
     `iana_time_zone::get_timezone()` (the `/etc/localtime` link or
     `/etc/timezone` on Linux, `CFTimeZoneCopySystem` on macOS and iOS,
     `persist.sys.timezone` on Android, the IANA name of Windows' zone).
   forge's default zone takes the offsets from `local_offset_at`,
   truncated to whole minutes as `Date` does. It is named by the
   platform's name only where ICU4X knows the name and jiff's rules for
   it give libc's offsets now and half a year before and after; else
   it is an offset zone named by the present offset (`+01:00`), `UTC`
   when all three offsets are zero. `resolve` accepts the default
   zone's own identifier (case-insensitively), so `resolvedOptions()
   .timeZone` round-trips. Rejected: parsing `TZ`, `/etc/localtime` and
   rule strings in Rust (the second review's design: a copy of what the
   C library does, which drifted from it at every form the C library
   reads in its own way); SDL (SDL3 has no zone name).
9. **Agreement with `Date`.** QuickJS-ng (`quickjs.c`,
   `getTimezoneOffset`): on POSIX, `localtime_r(t).tm_gmtoff`, the
   offset at that date, from the same zone ore names, so the two agree
   across daylight saving changes. On Windows it calls
   `GetTimeZoneInformation`, which answers for now and ignores the
   date: a date in the other half of the daylight saving year reads one
   hour off in `getHours`. That is the engine's defect
   ([upstream note](../upstream/quickjs-ng-windows-date-offset-ignores-the-date.md)),
   not reachable without a fork. On Windows the agreement test
   therefore checks the present moment only (decided question 4).
10. **The zone rules.** `jiff::tz::db()`: the zoneinfo directory on
    Linux and macOS (`TZDIR`, else `/usr/share/zoneinfo` and two
    others), the concatenated `tzdata` file on Android, the bundled
    `jiff-tzdb` on Windows (`tzdb-bundle-platform` bundles on Windows
    only; superseded in the review of the cut: `tzdb-bundle-always` on
    every target, used where the system has none). iOS: whether an app may read `/usr/share/zoneinfo` there was
    not checked, so the iOS target also gets `tzdb-bundle-always`
    through a target-specific dependency line; jiff tries the system
    database first and uses the bundled one when it finds none (open
    question 3). A lookup is case-insensitive and gives the name in the
    database's own case (`asia/calcutta` gives `Asia/Calcutta`); an
    unknown name is an error that flux throws as a `RangeError`. An
    offset identifier (`+01:00`) is a fixed-offset zone, as ECMA-402
    allows since 2024.
11. **Zone names in `resolvedOptions()`.** The case-normalized form of
    what was given, not the canonical zone: `Asia/Calcutta` stays
    `Asia/Calcutta`, `Etc/UTC` stays `Etc/UTC`. That is the current
    ECMA-402 text (the identifier, not the primary identifier), what
    test262 checks (`canonical-tz`), what Bun does, and what jiff's
    lookup returns. Node (ICU4C) canonicalizes instead; ECMA-402 2025
    asked for the primary identifier. `Intl.supportedValuesOf("timeZone")`
    is the sorted list of the identifiers that are their own canonical
    in ICU4X's IANA data and that the database on the device resolves,
    with `UTC`: the standard asks for primary identifiers only.
12. **The flux layer.** `flux/src/standards_plugins/intl.rs` (natives
    and handle classes, in the `url.rs` shape) and three per-engine
    sources: `intl.js` (the abstract operations every constructor
    shares: CanonicalizeLocaleList, GetOption, GetNumberOption, the
    locale resolution; `Locale`, `ListFormat`, `getCanonicalLocales`,
    `supportedValuesOf`, the `Intl` object), `intl_number.js`
    (`NumberFormat`, `PluralRules`, the digit options they share, and
    the `Number` and `BigInt` `toLocaleString`), `intl_datetime.js`
    (`DateTimeFormat` and the three `Date` methods). JS holds what needs
    JS values: reading the option bag in the order ECMA-402 gives (an
    app can observe it through getters), the type conversions, the
    brand checks through private fields, the shape of the result
    objects, the function `length` and `name` values, `NumberFormat` and
    `DateTimeFormat` callable without `new`. Rust natives take the read
    options as plain values and forward to `forge::intl`; a forge
    `IntlError::Range` becomes a `RangeError`. Not built on webidl.js:
    these are ECMAScript built-ins, not Web IDL interfaces.
    Lazy: the sources are built at engine start like every other
    standard source (bytecode, no parse), and nothing of ICU4X or jiff
    runs until a constructor or a `toLocale*` method is called: the
    provider is a unit struct over statics and the database opens on
    its first lookup. Rejected: `Intl` as an accessor that builds on
    first read (the standard defines a data property, and
    `Object.getOwnPropertyDescriptor` would show the difference). The
    engine-start measurement checks the cost of this choice.
13. **The redefined methods.** (Superseded by decided question 8: the
    engine's own methods stay.) `Date.prototype.toLocaleString`,
    `toLocaleDateString`, `toLocaleTimeString`,
    `Number.prototype.toLocaleString`, `BigInt.prototype.toLocaleString`,
    and also `Array.prototype.toLocaleString` and
    `%TypedArray%.prototype.toLocaleString`: QuickJS-ng's two call the
    elements with no arguments, and ECMA-402 passes `locales` and
    `options` on. Each is defined as the standard does (writable,
    configurable, not enumerable). A call with no arguments reuses one
    formatter per method and engine; for the `Date` methods the cache
    holds the system zone identifier it was built for and is rebuilt
    when ore answers another.
14. **The feature.** forge `intl = [the crates of decision 1]`, with
    `pub mod intl` under it. flux `intl = ["forge/intl"]` gates
    `standards_plugins/intl.rs`, its `init_intl` call and the `"intl"`
    entry of `BASE_CAPABILITIES`. lattice `intl = ["flux/intl"]`, in
    `default` and in `go`. `flux/Makefile`: `intl` in `FLUX_FEATURES`
    and in `FLUXRT_FEATURES` (a packed flux program must not lose a
    standard global it had under `flux`). Without the feature no file
    of the layer is compiled, `typeof Intl` is `"undefined"` and the
    seven methods stay QuickJS-ng's. build.rs compiles the three `.js`
    sources in every build; only the feature embeds them.
15. **The type check.** Split out of this item (decided question 7):
    the declarations stay TypeScript's, `sol check` accepts a left-out
    constructor, and a use throws a `TypeError` on the app's first run,
    in the player too. The docs say so (flux-types' README, the scaffold
    AGENTS.md, `docs/runtime/index.md`). What `sol check` could report
    and how is `okf/backlog/check-left-out-intl-constructors.md`, with
    what the two designs tried here learned.
16. **test262.** (Cut to the `intl` and `datetimeformat` groups by
    decided question 8.) A subset runs, vendored like the WPT URL data: the
    `intl402` directories `Intl`, `Locale`, `DateTimeFormat`,
    `NumberFormat`, `PluralRules`, `ListFormat`, `Date`, `Number`,
    `BigInt`, `Array`, `TypedArray` and the 22 top-level files, 952
    files and 1.41 MB at commit 3bdf15a6, with `assert.js`, `sta.js` and the eight harness files
    they include (about 0.15 MB). None of them is a module, async,
    strict-only or negative test, so a file runs as harness plus source
    through indirect `eval`. `scripts/vendor-test262-intl402.ts <a
    local test262 checkout>` writes one JSON per group to
    `flux/tests/data/test262-intl402/` with a README (commit, licence,
    how to update); it does not download. One test file per group
    (`flux/tests/intl402-<group>.test.ts`) over a shared runner in
    `flux/tests/common/`: one `test()` per test262 file, so each runs in
    an engine of its own. `expected-failures.json` has two parts:
    `features` that are not run, each with its reason (`Temporal`,
    `Intl.Locale-info`, `cross-realm`, `Intl.Era-monthcode`,
    `intl-normative-optional`, and the like), and single files with
    their reason (another locale, a left-out option, a divergence of
    decision 6). The list is checked in both directions, as url-wpt
    does. Rejected: the whole `intl402` tree (19 MB, two thirds of it
    Temporal); a git submodule (the test host would read 950 files in
    every engine); no test262 run (the option-reading order and the
    property shapes are exactly what it checks and hand-written tests
    miss).

### File by file

- `ore/Cargo.toml`: `iana-time-zone = "=0.1.65"`.
  `ore/src/timezone.rs`, `ore/src/lib.rs`: decision 8, with the `TZ`
  parsing as a pure function and its unit tests.
- `forge/Cargo.toml`: decision 1; the iOS line of decision 10.
  `forge/src/lib.rs`: `pub mod intl` and `extern crate alloc` under the
  feature.
- `forge/src/intl/`: `mod.rs` (the error type, `Part`, the locale
  constants), `data.rs` and `data/` (decisions 3 and 4), `locale.rs`
  (canonicalize, the `Locale` operations, lookup and resolution against
  the available list), `zone.rs` (resolve an identifier, the default
  zone, the offset at an instant, the supported list), `number.rs`,
  `plural.rs`, `list.rs`, `datetime.rs`. Native types only; each
  formatter is a struct made from a plain options struct, with `format`
  and `format_to_parts`.
- `flux/Cargo.toml`, `flux/Makefile`, `flux/src/standards_plugins/mod.rs`,
  `flux/src/plugins/mod.rs`, `flux/src/standards_plugins/intl.rs`,
  `intl.js`, `intl_number.js`, `intl_datetime.js`: decisions 12 to 14.
  `flux/CLAUDE.md` and the header of `standards_plugins/mod.rs` name the
  new surface.
- `lattice/Cargo.toml`: decision 14.
- `packages/cli/src/test/main.ts`: the flux branch sets `TZ: "UTC"`
  like the app branch does, so a flux test reads the same zone on every
  machine.
- `scripts/gen-intl-data.ts`, `scripts/vendor-test262-intl402.ts`,
  `scripts/build-third-party-notices.ts` (a row for the CLDR data
  compiled in, Unicode License v3).
- `.github/workflows/ci.yml`: `intl` joins the feature lists of the
  forge, flux and workspace test lines; one line runs
  `cargo test -p flux --test capabilities` at default features (the
  absent-feature test); one line fails when
  `cargo tree -p lattice --no-default-features -e normal` lists an
  ICU4X formatter crate or jiff. `.github/TOOLCHAIN.md`: a row for
  icu4x-datagen 2.4.0 with its CLDR, ICU export and tzdb tags.
- Docs: `packages/flux-types/README.md` (the section becomes "`Intl`:
  en-US", with the two columns of the item's table, the lossy cases of
  decision 6, the zone rules per platform, and that `sol check` passes
  a left-out constructor), `docs/runtime/index.md` (in Simplified Technical English:
  `Intl` leaves the "not there" paragraph and gets its own; `"intl"`
  joins the capability text of the custom runtime part),
  `packages/cli/src/init/scaffold/AGENTS.md` (the trap line becomes:
  `Intl` is en-US only, these constructors are absent, a use throws on
  the first run).
  Every other sentence that says flux has no `Intl` is found with a
  search and corrected.
- okf: `horizon/intl.md` ("Today", "Where it stands" and the size rows
  in Measurements), `backlog/module-feature-flags.md` (`intl` in the
  list of features that exist), this file to `done/` with the index
  regenerated.

### Step order

Each step builds and passes its tests before the next.

1. **ore.** `cargo test -p ore`. Read the fact by hand on Linux with
   `TZ` unset, set to a name, to `:name`, to a path and to a rule
   string.
2. **The lock and the data.** Add the forge dependencies, generate the
   data with the script, add `data.rs` and a forge test that builds
   every formatter (a missing marker fails here). `cargo test -p forge
   --features intl -- --test-threads=1`; then, for the ICU4X bump under
   `url`, `cargo test -p forge --lib url -- --test-threads=1` and
   `bun run sol test --only flux` on url-wpt. `cargo tree -p forge
   --features intl -d` shows no duplicate ICU4X crate.
3. **forge::intl**, part by part (locale, zone, plural, list, number,
   datetime), each with unit tests on literals. Same forge command.
4. **flux**: `intl.rs`, the three sources, the capability, the
   passthrough, the Makefile, the `TZ` line of `sol test`. `cargo test
   -p flux --lib --features test,http,intl`, `cargo test -p flux --lib
   --features gui`, `cargo test -p flux --test capabilities` (without
   the feature), `make -C flux flux PROFILE=debug`, `bun run sol test
   --only flux`.
5. **lattice**: the feature in `default` and `go`. `cargo check -p
   lattice --no-default-features`, the `cargo tree` check, `make client
   PROFILE=debug`, `bun run sol test`.
6. **test262**: the vendoring script, the data, the runner, the list.
   `bun run sol test --only flux`.
7. **`sol check`**: split out (decision 15). `bun run sol check` at the
   repo root passes.
8. **A second desktop OS** before the final review (GUARDRAILS, section
   1): the ore, forge and flux tests on Windows and on macOS when a
   machine is available, because step 1 is OS code and the zone rules
   differ per platform. Android and iOS: `cargo check` for the targets;
   a device read of the default zone and of one named zone waits for a
   device.
9. **Docs, measurements, okf.** Then `bun scripts/build-okf-index.ts`.

`make test` is not run by an agent; the maintainer runs it before a
push, because this item moves dependencies.

### Tests

- `ore`: the `TZ` forms; on the host, the answer is a name the
  database resolves (skipped where the platform gives none).
- `forge::intl`: every formatter against literals; the rounding table of
  ECMA-402 (modes, increments, significant against fraction digits,
  trailing zeros); offsets of `America/New_York`, `Europe/Amsterdam`,
  `Australia/Lord_Howe` and `Asia/Kolkata` on both sides of a change;
  an unknown zone; a miscased zone; an offset identifier.
- `flux/tests/intl.test.ts` (on the `flux` binary, `TZ=UTC`): each
  shipped constructor against the reference literals below; each
  left-out option value's `RangeError` and its message; `typeof` of each
  left-out constructor; `supportedLocalesOf(["de"])`, a `de` request
  resolving to `en-US`; the three patterns of the Symptom (the host
  zone name; `formatToParts` with `longOffset` for a named zone on both
  sides of a change and the `RangeError` of an unknown zone; a small
  message formatter over `PluralRules` and `NumberFormat`); the seven
  redefined methods; `Flux.capabilities.includes("intl")`.
- `flux/tests/intl_zone.rs` (cargo, `--features intl`, the pattern of
  `process.rs`): starts the `flux` binary with `TZ` set to
  `America/New_York`, `Europe/Amsterdam`, `Australia/Lord_Howe` and a
  rule string, and compares `getHours` and `getTimezoneOffset` with
  `DateTimeFormat` parts for instants on both sides of each change, and
  `resolvedOptions().timeZone`. Unix only; on Windows one test for the
  present moment in the system zone. A child process per zone, because
  libc reads `TZ` once.
- `flux/tests/capabilities.rs`: under `not(feature = "intl")`, no
  `"intl"` capability, `typeof Intl === "undefined"`, and
  `(1234.5).toLocaleString("en-US")` is the engine's own.
- The test262 groups of decision 16.
- The reference literals, taken from Node 26.13.1 and equal in the
  ICU4X probe (instant 2026-01-02T15:04:05.123Z, `America/New_York`;
  the space before AM and PM is U+0020 in Node; CLDR's data has U+202F,
  which forge writes as U+0020 to match): `1/2/2026`;
  `Friday, January 2, 2026`; `1/2/2026, 10:04:05 AM`; `Jan 2, 2026 AD`;
  `01/02/26`; `10:04:05.123 AM`; `Fri 10 AM`;
  `Friday, January 2, 2026 at 10:04:05 AM Eastern Standard Time`;
  `January 2, 2026 at 10:04:05 AM EST`; `Jan 2, 2026, 10:04:05 AM`;
  `1/2/26, 10:04 AM`; the six zone name styles (`EST`,
  `Eastern Standard Time`, `GMT-5`, `GMT-05:00`, `ET`, `Eastern Time`);
  `10:04` for h23 and `0:05 AM` for h11 at five past midnight;
  `GMT+5:30` and `India Standard Time` for `Asia/Kolkata`; `GMT+11` and
  `GMT+10:30` for `Australia/Lord_Howe` in January and July;
  `a, b, and c`, `a, b, or c`, `a, b, c`; `-1,234,567.89`; `1.2M`,
  `1.2 million`, `12K`, `1235T`; plural `one` for 1, ordinal `two` for
  2, range 1 to 2 `other`. The implementer adds to this list from Node
  or Bun, never from the code under test; a literal that differs is
  recorded with its reason (decision 6). Node's data is CLDR 48 and the
  baked data CLDR 49.

### Measurements

- **Size, already known.** The whole cut in the throwaway crate (every
  formatter of decision 5, jiff on the system database, baked en-US
  data, fat LTO, one codegen unit, stripped): 1,437,080 bytes against
  528,112 for the same binary with `url` alone, so about +0.91 MB.
- **Size rows for the horizon note** (step 9): stripped release `flux`
  (`make -C flux flux`) and the runtime (`make runtime`), each with and
  without `intl` (without: the feature taken out of the feature list
  for that one build), on linux x86-64.
- **Release measurements for the report**, before (the lane's base
  commit) and after, on release builds only: engine start, as the wall
  time of `flux` on an empty script (median of 200 runs); the size
  above; `format` on one reused `DateTimeFormat` and one reused
  `NumberFormat`, and `toLocaleString()` with no arguments, each as
  nanoseconds per call over 100,000 calls (after only: there is no
  before).

### Decided open questions (2026-12-22, the maintainer's answers)

1. **The opt-out of the `sol check` scan.** `"solidrt": { "polyfills":
   ["Intl.Collator"] }` in package.json: a list of the left-out names the
   app provides itself; an unknown name fails, like every other key.
   Superseded by decided question 7: the scan and the key left this
   item, and the key moved to the backlog item with it.
2. **`en` is an available locale** beside `en-US`, on the same data,
   default `en-US`: `Intl.NumberFormat.supportedLocalesOf(["en"])` is
   `["en"]`, and `new Intl.NumberFormat("en")` reports `en`. The
   available-locale constant lists both.
3. **The dependency closure** is approved, every crate the lock gained by
   name (the maintainer, 2026-12-22; the last two after the
   implementation showed them): `icu_datetime`, `icu_time`,
   `icu_calendar`, `icu_plurals`, `icu_decimal`, `icu_list`,
   `icu_locale`, `icu_locale_fallback`, `icu_pattern`, `fixed_decimal`,
   `calendrical_calculations`, `core_maths`, `jiff`, `jiff-core`,
   `jiff-static`, `jiff-tzdb`, `jiff-tzdb-platform`, `synstructure`
   0.14.0 and `portable-atomic-util` 0.2.8 (Findings). iOS bundles
   `jiff-tzdb` too (+0.25 MB) until a device shows that the app can read
   `/usr/share/zoneinfo`; then the iOS line goes.
4. **`Date` on Windows.** Accepted: the agreement test checks the present
   moment on Windows, and the upstream note stays; a fix belongs in
   QuickJS-ng.
5. **The BigInt limit** (the maintainer, 2026-12-22; superseded by
   decided question 8: `NumberFormat` left out): a BigInt formats
   exactly up to 16,384 digits (what `fixed_decimal` holds, forge's
   `MAGNITUDE_LIMIT`); past it, `format`, `formatToParts`,
   `toLocaleString` and `PluralRules.select` throw a `RangeError` that
   names the limit. No exact output past it.
6. **The default zone asks the C library** (the maintainer, 2026-12-22,
   after the third review): its offsets are `localtime_r`'s (Windows:
   `GetTimeZoneInformation`), the call `Date` makes; ore keeps no
   `tzset` and no `TZ` or zone file parsing of its own. Its name is the
   platform's IANA name only where ICU4X knows it and jiff's rules
   agree with libc's offsets at now and half a year before and after;
   else an offset-named zone (`UTC` when all offsets are zero). Offsets
   are truncated to whole minutes, as `Date` truncates them. Decision 8
   holds the design.
7. **The `sol check` scan is split out** (the maintainer, 2026-12-22,
   after the third review): this item ships no scan, no `polyfills` key
   and no fixtures; the docs say that a left-out constructor passes the
   type check and throws on the first run.
   `okf/backlog/check-left-out-intl-constructors.md` holds the work.
8. **The scope cut** (the maintainer, 2026-12-22): take out what is not
   needed now. The item had been asked for as a minimal subset. So `Intl`
   holds `getCanonicalLocales` and `DateTimeFormat` (without
   `formatRange`), and the other parts left the item: `PluralRules`,
   `NumberFormat`, `ListFormat`, `Locale`, `supportedValuesOf`,
   `formatRange`, `formatRangeToParts` and the redefined `toLocale*`
   methods. The full scope and what the build taught are in the
   [intl](../horizon/intl.md) horizon note.

- After the fixes of the third review: `cargo test -p ore --lib` 138,
  `cargo test -p forge --features intl --lib` 230, `cargo test -p flux
  --lib --features test,http,intl` 93 and `--features gui` 134,
  `--test capabilities` 4 with and 4 without `intl`, `intl_zone` 8 (the
  namespace tests ran); `bun run sol test` 2411 in 215 files (url-wpt
  and the test262 files included); `bun run sol check` at the repo root
  (330 entries); clippy on ore, forge and flux with no warning in a
  file of this item; `make format-check` clean (the item's Rust files
  were not rustfmt-clean before this round); the audit with a planted
  bare `.unwrap()` (reported), then only the three known lines.

### Not verified

- Nothing was built for Windows, macOS, iOS or Android: the crates are
  plain Rust, and iana-time-zone and jiff were read, not run, there.
- That bionic's `localtime_r` reads `persist.sys.timezone` is from
  jiff's and iana-time-zone's sources, which both read it, not from
  bionic's own.
- No test262 file was run: there is no implementation yet. The size of
  the expected-failures list is unknown.
- The engine-start cost of three more sources, and the time 950 test
  engines take on the test host. If a group passes the host's timeout,
  split the group.
- Whether a newer QuickJS-ng has changed the Windows offset code.

## Findings

Implemented 2026-12-22 as planned, on linux x86-64; the deviations and
what the implementation found are below.

### Deviations from the plan

- **The provider module is `forge/src/intl/provider.rs`**, not `data.rs`:
  the generated `data/mod.rs` and a `data.rs` beside it are two files for
  one module, which rustc refuses.
- **`scripts/gen-intl-data.ts` generates into a temporary directory** and
  copies the files over: `icu4x-datagen --overwrite` deletes its output
  directory first, and with it `data/README.md`.
- **Seven test262 groups**, not one per directory: `intl` (the `Intl`
  directory and the top-level files), `locale`, `datetimeformat`,
  `numberformat`, `pluralrules`, `listformat` and `tolocalestring`
  (`Date`, `Number`, `BigInt`, `Array`, `TypedArray`).
  `flux/tests/intl402-list.test.ts` checks the list from the data's side.
- **`PluralRules` carries `notation: "compact"`** too: ECMA-402 reads
  `notation` and `compactDisplay` in its constructor, and test262 checks
  them. Compact plural operands take the compact exponent (`1M` is 1 with
  exponent 6), through the same ComputeExponent as `NumberFormat`.
  `"scientific"` and `"engineering"` are a `RangeError` there as in
  `NumberFormat`.
- **`PluralRules.select` and `selectRange` read their argument with
  ToIntlMathematicalValue**, as the current text does (test262
  `select/string-rounding-mode.js`): a string is an exact decimal.
- **A BigInt is exact up to 16,384 digits and a `RangeError` past them;
  a string past the Number range is an infinity** (ECMA-402's
  ToIntlMathematicalValue, test262 `intl-mathematical-bounds.js`).
  `forge::intl::number::Numeric` has a `BigInt` variant for it. The limit
  is what `fixed_decimal` holds (`i16` positions, with room for the
  compact shift: `MAGNITUDE_LIMIT`); exact output past it would need a
  digit formatter of our own beside ICU4X's, so the limit is named and
  documented instead. A string's magnitude is read from its text before
  any parse, and digits below what any digit option rounds at are cut
  (one guard digit keeps a nonzero remainder), so a million-digit string
  formats in its length.
- **The `dayPeriod` RangeError comes after the style checks**, so a
  `dayPeriod` beside `dateStyle` is the standard's `TypeError`.
- **The options handed to the natives have no prototype**, and result
  objects take their fields as data properties (in JS and in Rust,
  `define_field`): test262 checks that `Object.prototype` getters and
  setters do not reach either.
- **The transitive closure had two more crates** than the plan listed
  (both approved since, decided question 3): `synstructure` 0.14.0 (a build-time proc-macro dependency of
  `yoke-derive` 0.8.4; 0.13.2 was in the lock already) and
  `portable-atomic-util` 0.2.8 (a lock entry of jiff, on targets without
  pointer-width atomics; not compiled on ours).
- **(Removed in the third review, decided question 7.) `sol check`'s
  scan reads the bundle's own inputs**: the files of the
  build outside `node_modules` (the workspace packages included). Each
  `Intl.<name>` gets a numbered marker before `Bun.Transpiler` strips the
  types and comments (the transpiler does not keep the line structure),
  so a report names the original line. `typeof` operands, strings,
  comments and regular expressions are no use.

### Fixes of the first review (2026-12-22)

- `parse_offset` sliced an offset by bytes: `timeZone: "+1\u00e92"`
  panicked. An offset is ASCII now (forge test with multibyte offsets);
  the rest of `forge::intl` slices at ASCII characters only.
- 12-hour times wrote U+202F before AM and PM, where Node 26.13.1 and Bun
  1.4.5 write U+0020: forge writes U+0020 (`NARROW_NO_BREAK_SPACE`); the
  range separators (U+2009, U+2013, U+2009) were checked equal to Node's.
- test262's harness ran every constructor test on `Intl.Collator` first;
  patched in the vendoring script. The two `supportedLocalesOf-taint-Array`
  files then showed a real defect: the arrays the natives returned were
  made with `set` and reached an `Array.prototype` setter; they are made
  with `define_field` now (flux test with such a setter).
- A BigInt past 16,384 digits gave an infinity or NaN, and long strings
  NaN: see the BigInt line above (forge and flux tests).
- A zone name was valid when jiff's database held the file
  (`Etc/Unknown`, `posixrules`, `Factory` resolved): it is valid now when
  ICU4X's identifier data knows it and jiff resolves it.
- An instant past jiff's years took the offset at its edge: it takes the
  offset whole 400-year cycles nearer (forge test; `intl_zone` at year
  12000 against `Date`).
- `TZ=/etc/localtime` gave UTC: ore follows a path's links to its
  `zoneinfo` component (`LINK_HOPS_MAX`); a system zone in another case
  than the database's (`america/new_york`, UTC for glibc) is UTC.
- `new Intl.Locale(tag, null)` checked the tag first: the options are now
  coerced before the tag's check.
- A lone surrogate made a TypeError of the string conversion: a tag, a
  subtag, a key or a zone with one is a RangeError, a numeric string with
  one is NaN, and a list keeps its items as given (the natives get them
  well formed, the element parts get the originals back). Done in the JS
  sources, where url.js does its USVString conversions, not in the
  marshal: the natives take Rust strings.
- (Removed in the third review, decided question 7.) `sol check`
  reported guarded code: a use is a reference that throws, a
  file that feature-tests the same constructor guards its uses, and an
  `Intl` that is not the global is not read; the forms it does not see
  are in check/docs.md.
- A hex string was read in quadratic time: past the Number's bits it is an
  infinity before any conversion (`F64_MAX_BITS`).
- A detached typed array's `toLocaleString` returned `""`: a TypeError
  (flux lib test, which can detach a buffer).
- `docs/guides/custom-runtime.md` lists `intl`; CI runs `intl_zone`, the
  ore time zone tests and the capabilities test without `intl` on every
  OS job, and the trimmed-tree check writes the tree to a file first.
- The no-argument `toLocaleString()` read the system zone on every call:
  forge reused a read for one second. (Gone in the second review: the
  zone has one owner.)
- `IntlError::left_out`, `locale::info` and `datetime::TIME_CLIP_MS` are
  gone (unused; JS owns the left-out message).

### Fixes of the second review (2026-12-22)

Two redesigns, then the findings. Both redesigns were replaced in the
third review: (B) by the C library's offsets (decided question 6), (A)
by the split (decided question 7).

- **(B) The local zone has one owner, ore, and follows what libc
  follows.** `ore::timezone::local_zone()` answers a `LocalZone`: a name,
  a POSIX rule string, a zone file that names no zone, or UTC, read as
  the C library reads them (`TZ`; then `/etc/localtime` on Linux, macOS
  and iOS, the property on Android, the platform on Windows). glibc's
  `localtime_r` reads the zone once and never again (`tzset_internal(0)`;
  only `tzset()` re-reads, and for an unchanged `TZ` not even that), so
  on Linux ore calls `tzset()` once at the first read and pins the zone
  for the process: `Date` and `Intl` agree and neither follows a change
  (tested in a user and mount namespace: the link moves from Amsterdam
  to Tokyo while flux runs, both stay on Amsterdam). On macOS, Android
  and Windows the libc or the OS is taken to follow a change by itself
  (Windows' GetTimeZoneInformation reads the setting on each call), so
  there every read goes to the platform again. Not verified: neither
  macOS's libc nor bionic was read or run here for a zone change. forge's one-second
  re-read is gone. A considered alternative, a `tzset()` on noticing a
  change, would split one JS turn (a `Date` read before the noticing
  read and one after disagree), and flux has no single point between
  tasks to put it.
- **The default zone has the rules libc has.** A POSIX rule string and a
  copied zone file that names no zone are their rules (jiff's
  `TimeZone::posix` and `TimeZone::tzif`), named by their offset now
  (`+01:00`), as ECMA-402 allows for a host zone that is no named zone;
  a stale `/etc/timezone` names a copied `/etc/localtime` only when that
  zone's file holds the same bytes; a name jiff knows and ICU4X's data
  does not (a zone newer than the data) is that zone with offset names.
  An explicit `timeZone` keeps the strict rule (ICU4X and jiff).
- **A `TZ` name is a zone where libc finds its file.** ore looks the
  name up in `TZDIR` or `/usr/share/zoneinfo`: on macOS's
  case-insensitive volume `TZ=america/new_york` is New York for both
  (the Mac mini run showed Intl at UTC and Date at New York before),
  on glibc it stays a rule string that resolves to UTC for both.
- **(A) The `sol check` scan is TypeScript's.** It runs inside the
  typecheck, over the same transient config, through TypeScript 7's API
  (`typescript/unstable/async`, the project's own tsgo; the sync API
  needs a Node-only file descriptor that Bun lacks): a use is a member
  access `Intl.X` (or `Intl["X"]`, through `globalThis`, `window`,
  `self`, `global`) whose `Intl` the checker resolves to the library's
  global, in a throwing form (`new`, a call, a member read, `extends`,
  `instanceof`), not under a dominating test of the same `Intl.X` (an
  `if`, a conditional, `&&`/`||`/`??`, an earlier `if` that returns or
  throws) or a `try` with a `catch`. Only an entry whose own inputs name
  a left-out member builds the second program. Tested through the real
  command over two fixture projects (packages/cli/tests/fixtures/
  runtime-surface/), from a flux test that runs `bun bin/sol check`.
- `raw_precision` took its rounding magnitude before the rounding; it is
  the rounded value's (`9.99` at two digits is `10`, magnitude 0): Node's
  `10.0`, `10` and `100.0` are forge test literals.
- An offset `timeZone` up to `+23:59` formats (ICU4X names offsets up to
  18 hours: the local time comes from the true offset and the name is
  written in en-US's GMT form, equal to Node's output).
- A range is one date when the two instants agree on every field from
  the era down to the smallest one the format shows (ECMA-402's field
  comparison), not when the two texts are equal.
- A year before 1000 keeps ICU4X's era (no year style leaves it out):
  documented in the README.
- The three JS sources take every intrinsic from one shared source,
  `standards_plugins/intrinsics.js` (built at context setup, beside
  webidl.js, for any standards source to adopt): null-prototype
  descriptors and records, index loops, no array destructuring or
  spread, captured `Reflect.apply` instead of `.call`; tested with the
  intrinsics replaced. `ToNumber` is unary `+` (a BigInt is a
  TypeError), a lone surrogate in a currency or a unit is a RangeError,
  an out-of-bounds typed array is a TypeError (through
  `%TypedArray%.prototype.values`'s validation), a constructor whose
  `new.target.prototype` is no object gives its own prototype, and the
  locale list dedupes through a record (40,000 tags in one pass).
- `timedatestyle-en.js` names its three reasons; the digit limits are
  forge's alone (`forge::intl::number`, read by intl_number.js through
  the natives); the saturated exponent is named.

### Fixes of the third review (2026-12-22)

Two maintainer decisions (decided questions 6 and 7), then the fixes.

- **The default zone asks the C library.** The second review's design
  read `TZ`, `/etc/localtime`, rule strings and copied zone files in
  Rust and pinned glibc with a `tzset` of its own; each form the C
  library reads in its own way could split `Date` and `Intl` again. Now
  ore's `local_offset_at` is the engine's own call (`localtime_r`'s
  `tm_gmtoff`, `GetTimeZoneInformation` on Windows), forge's default
  zone takes its offsets from it, and the platform's name is used only
  where ICU4X knows it and jiff's rules give the same offsets now and
  half a year before and after (decision 8). `LocalZone`, the first-use
  `tzset`, the per-call re-read and the Rust rule-string and zone file
  parsing are gone. `resolve` accepts the default zone's identifier, so
  a `DateTimeFormat` made with `timeZone:
  new Intl.DateTimeFormat().resolvedOptions().timeZone` formats as the
  default one. A sub-minute offset (LMT, a rule string with seconds) is
  truncated to whole minutes, as `Date` does: `+00:17` for 1,050 s
  (README, the Windows upstream note). `flux/tests/intl_zone.rs` runs
  every `TZ` form (names, `:name`, rule strings with and without dates,
  `posix/` and `right/` paths, relative and `..` paths, `posixrules`,
  `Factory`, an unknown name, a zone `TZDIR` has and ICU4X does not, a
  copied zone file replaced while flux runs, a system zone change in a
  user and mount namespace, `/etc/timezone` without `/etc/localtime`)
  and asserts, per instant, that `Date` and `Intl` agree and that the
  resolved name round-trips; a rule string is read in 1950, 1969, 2569,
  2570 and 12000 too. The namespace tests fail under `CI` where
  `unshare` is refused, instead of skipping, and wait on marker files,
  not on a sleep.
- **The `sol check` scan is split out**: the scan, its tests and
  fixtures, the `polyfills` key and their docs are gone;
  `okf/backlog/check-left-out-intl-constructors.md` holds the work, and
  `okf/backlog/standards-js-captured-intrinsics.md` the shared
  intrinsics source's adoption by the other standards sources.
- **`formatRange` dropped seconds, fractional seconds and the zone
  name** within a quarter hour (`3:04 - 3:05 PM` for a format with
  seconds and `timeZoneName`). ICU4X's time range patterns stop at the
  minute; where the range result lacks a part kind the single format
  shows, forge writes the two full formats joined by the range glue
  (start `startRange`, glue `shared`, end `endRange`), equal to Node for
  components, `timeStyle` medium, long and full, and
  `fractionalSecondDigits` (forge test at 1, 14 and 15 minutes apart,
  with and without a date; flux test of the parts). A range on one day
  with a date writes the date once, as Node does (below).
- **An ordinal `selectRange(1, 2)` is `two`** (ICU4X follows UTS 35's
  plural ranges, the end's category), Node `other`: README divergence
  and a forge literal.
- **The ore time zone tests compile on every OS**: the `TZ` form tests
  are `cfg(unix)`, the host test (offset bound, a name) is portable.
- The release measurements were taken again after these fixes (below).

### After the third review: the coordinator's two decisions (2026-12-22)

- **The default-zone check is memoized.** The per-call check of the
  name (ICU4X and jiff lookups, the comparison at three instants) had
  doubled the no-argument `toLocaleString()`. `forge::intl::zone` keeps
  one memo of the last name looked up (`NAMED`) and one of the last
  default zone, keyed by the platform's name and the C library's
  offsets at the sample instants (`DEFAULT`): a changed name or a
  changed libc answer checks again, and nothing else expires. The
  platform's name and the offsets are still read on every call. Forge
  test of the memo's rule; `intl_zone`'s zone-change tests still pass.
  The release numbers are in Measurements.
- **A range on one day writes its date once, as Node does.** A format
  with a date and a time (styles or components) writes a range on one
  local day as the date fields alone (`shared`), `", "` (`shared`), and
  the range of the time fields alone (with the zone name), so the time
  range keeps ICU4X's collapse (`January 2, 2026, 3:04 - 3:05 PM`) and
  the seconds fallback. Ranges on two days keep both full dates. This
  is wider than "when the fallback applies": ICU4X alone writes the
  date at both ends on one day once the ends are a quarter hour or
  more apart, where Node writes it once at every gap, and ICU4X 2.4's
  range code hits a `debug_assert` (`range/write.rs`, a glue item that
  is no literal) for a date, a time and a zone name within a quarter
  hour; the split never asks ICU4X for that range. Node's own form is
  not consistent there: ICU4C writes a long zone name short (`EST` for
  `Eastern Standard Time`) and leaves out a `shortOffset`/`longOffset`
  name; forge keeps the name the format asks for, as the rule of the
  third review's fix (no field the format shows is dropped) has it. Both
  are in the README. Node literals in forge and flux tests (with and
  without `timeZoneName`, with `dateStyle`/`timeStyle`, the parts and
  their sources), and the two kept names as forge literals.
- Found on the way: a time range an hour or more apart writes the day
  period at both ends (`3:04 PM - 4:04 PM`, ICU4C `3:04 - 4:04 PM`), with
  or without a date: ICU4X's time range pattern. README divergence and a
  forge literal.
  Both ICU4X findings (the assertion and the day period) are written up
  in an upstream note (removed with the scope cut; its content is in the
  [intl](../horizon/intl.md) horizon note),
  reproduced there against plain ICU4X 2.4.0 and its own compiled data;
  the forge code and test literals name it.
- **The zone name is pinned where the C library pins the zone** (the
  coordinator's second decision after the third review: "do what libc
  does" holds for the name too). On glibc `localtime_r` reads the zone
  once per process, so `ore::timezone::local_zone_name` reads the name
  once and keeps it; read on every call, it could only drift from the
  pinned offsets (into an offset name). On musl `localtime_r` reads the
  zone again only when the `TZ` value changes (`do_tzset`), and so does
  the name. On macOS, iOS, Android and Windows the platform follows a
  change, and the name is read on every call. The `cfg` is
  `all(unix, target_env = ...)`, the reason in ore's module doc. Where
  other code makes glibc read the zone again (`tzset()`), the offsets
  move and the kept name does not: forge's check against the offsets
  then names the zone by its offset. The namespace test now asserts the
  name too: `Europe/Amsterdam` before and after the link moves to
  Tokyo (it read `+01:00` after the move before this change). The musl
  branch was not compiled here (no musl target installed).

### Fixes of the fourth review (2026-12-22)

- **The root cause of the range findings: each end had its own
  zone-name timestamp.** ICU4X quantizes it to 15 minutes and compares
  the zones of the two ends (`has_same_zone`), so ends in different
  quarter hours were different zones and ICU4X wrote two full dates;
  that was the "same quarter hour" behaviour of rounds 3 and 4 and the
  repeated day period (both forge's, not ICU4X's). Now both ends share
  the start's zone info (a range that reaches ICU4X shows no zone name,
  and each end's local time is its own), and ICU4X's interval path gives
  ICU4C's forms (`Jan 2 - 7, 2026`, `Jan 2 - Feb 11, 2026`, `3:04 - 4:04
  PM`, `3 - 4 PM`, `Jan 2, 2026, 3:04 - 4:04 PM`). With one timestamp
  more of ICU4X's interval path is reached, and a matrix of every
  field-set shape against plain ICU4X showed where it fails: debug
  assertions (and `M01` or a dropped zone in release) for a long date
  without a time, a day with its weekday, a month alone, and a date, a
  time and a zone name; a dropped zone name and dropped seconds;
  `Friday 3:4 PM` for a weekday with a time; a full year in a short date.
  `icu_range_writes` admits only the shapes that write correctly at
  every distance; the others take forge's writer (the shared date on one
  day, else the two full formats). The +05:21 range across local
  midnight in one UTC quarter hour is now `Jan 2 - 3, 2026` (medium) and
  the two full dates (long, full, `{year, month: "long", day}`), no
  placeholder names. ICU4X's parts are re-sourced to ECMA-402's (a field
  one side alone shows, the separator, a trailing day period:
  `shared`), which test262's `formatRangeToParts/en-US.js` checks: both
  `formatRange/en-US.js` and `formatRangeToParts/en-US.js` pass now and
  left the expected failures. The dynamic "missing part" check and the
  zone-name fix-up in range parts are gone. Every divergence was derived
  again against Node 26.13.1 over a battery of 47 option sets, 3 zones
  and 10 distances (README, decision 6); the upstream note was rewritten
  from plain-ICU4X reproductions (the day-period finding dropped, it was
  forge's). forge tests: the Node forms, the 3:14 and 3:15 boundary,
  +05:21 across local midnight, the parts' sources, and every field-set
  shape forge builds through ranges at eight distances in a debug build.
- **An explicit `timeZone` has its own rules.** `resolve` returned the
  default zone, with the C library's live rules, for the default zone's
  identifier: `{timeZone: "+01:00"}` under `TZ=CET-1CEST` wrote July as
  GMT+2, and an explicit `Europe/Amsterdam` took libc's minute-truncated
  1883 offset. Now an identifier is always its own (jiff's rules, or a
  fixed offset); the default zone's identifier still resolves, with the
  same offsets where its check passed. `intl_zone`'s round trip checks
  `roundtrip` (same formats) or `fixed` (an offset name as that fixed
  offset); a test of 1883 Amsterdam (explicit 17:15:00 as Node, default
  17:14:30 as `Date`).
- **Windows checks the name at the present instant only** (the
  coordinator's decision, within decided question 4): `Date`'s offset
  there is the present one for every date, so half a year away no zone
  with daylight saving time matched and the name was an offset in most
  of Europe and North America. `cfg(windows)` in `zone::samples`, with
  the reason.
- **CI lifts Ubuntu 24.04's AppArmor restriction of unprivileged user
  namespaces** for the namespace tests (`sudo sysctl -w
  kernel.apparmor_restrict_unprivileged_userns=0` in the Linux
  `test-flux` job). actions/runner-images#10443 confirms the
  restriction on the image; the image change to lift it (#11489) was
  closed. The tests still fail under `CI` where the namespace is
  refused.
- QuickJS-ng truncates the instant's second toward zero (`time /=
  1000`): the default zone does the same, so `Date` and `Intl` agree in
  the second before a change before 1970 (an `intl_zone` test at New
  York's 1969 change); recorded in the QuickJS-ng upstream note.
- The default zone reports the primary identifier (ECMA-402's
  SystemTimeZoneIdentifier): `Etc/UTC`, `Etc/GMT` and `Zulu` are `UTC`,
  `US/Eastern` is `America/New_York`, `GB` is `Europe/London`,
  `Asia/Calcutta` is `Asia/Kolkata` (forge test).
- `selectRange(1, 1)` is `one`, ECMA-402's ResolvePluralRange step 4
  (ends that format alike give the start's category); ICU4C gives
  `other`: README divergence and a forge literal.
- The name read off glibc: on macOS and Windows it is made again only
  when a cheap key of the setting changes (the `/etc/localtime` link
  target; `GetDynamicTimeZoneInformation`'s `TimeZoneKeyName`), since
  the read itself is a CoreFoundation reset and copy, or a WinRT
  `Calendar`. Not compiled or measured here (no macOS or Windows
  target); the macOS and Windows per-call costs are unmeasured. Android
  reads a system property per call, iOS CoreFoundation per call.
- `civil_month`'s constants are named; the plan path in the manifests
  and okf links points at `okf/done/intl-en-us.md`, where the item
  moves when it closes; the "Tests run" line about the removed scan is
  corrected.

### The scope cut (2026-12-22)

The maintainer took out what is not needed now (decided question 8).
The full build before the cut is recorded in the
[intl](../horizon/intl.md) horizon note: what each removed part
taught, the ICU4X range defects, the sizes.

Removed:

- `PluralRules`, `NumberFormat`, `ListFormat`, `Locale`,
  `Intl.supportedValuesOf`, `formatRange` and `formatRangeToParts` (the
  range allowlist, forge's range writer, the parts relabelling), and
  every redefined `toLocale*` method: `Date`, `Number`, `BigInt`, `Array`
  and the typed arrays keep QuickJS-ng's own, with `Intl` or without.
- forge: `number.rs`, `plural.rs`, `list.rs`, the `Intl.Locale` half of
  `locale.rs` (a `type` option is checked by `check_type`), the range
  half of `datetime.rs` and `parts.rs`, `zone::supported`, the currency
  and unit checks. flux: `intl_number.js`, the removed natives and
  handles, the lib test of a detached typed array and its
  `marshal.rs` helper, the removed parts' module tests.
- The direct dependencies only the removed parts named: `icu_plurals`,
  `icu_list`, `fixed_decimal`. `icu_decimal` stays (the baked data
  names it: the digits and symbols the date formatter writes its
  numbers with), and `icu_plurals` and `fixed_decimal` stay in the lock
  as dependencies of `icu_datetime`; only `icu_list` left the lock.
- The baked data: the range patterns, compact decimals, lists and
  plurals (11 files); `scripts/gen-intl-data.ts` lists the kept markers
  and regenerated the rest byte for byte.
- test262: the `locale`, `numberformat`, `pluralrules`, `listformat` and
  `tolocalestring` groups. 336 files stay (`intl` and `datetimeformat`);
  the harness patch keeps only `DateTimeFormat` in
  `testWithIntlConstructors`, and the vendoring script writes that
  subset. Of the 336, 91 are not run by a listed feature; of the 245
  run, 164 pass and 81 are listed, the 47 new ones as left out
  (`supportedValuesOf`, `Locale`, `formatRange`, the engine's
  `toLocaleString`).
- `okf/upstream/icu4x-range-glue-debug-assert.md`: its content is in the
  horizon note.

Kept: the `Intl` global, `getCanonicalLocales`, `DateTimeFormat` with
`format`, `formatToParts`, `resolvedOptions` and `supportedLocalesOf`
(every option as before), `en` and `en-US`, the default zone design,
jiff, the explicit-zone rules, `intrinsics.js` whole (it is the helper
the [captured-intrinsics](../backlog/standards-js-captured-intrinsics.md)
item extends), the feature at every layer and in CI, `intl_zone`, the
QuickJS-ng upstream note.

Also in this round, from the macOS run of the state before it (all
else passed there): two `intl_zone` expectations held only on Linux.
macOS has no `posix/` or `right/` tree (libc uses UTC there) and its
libc ignores `TZDIR`. The `posix/` assertion now runs where the tree
exists and prints why it is skipped elsewhere; the unknown-zone test
reads the zone through its path, which every libc reads, and takes the
`TZDIR` form's expected name from what `Date` shows libc did.

Release measurements of the cut (linux x86-64, `release`, stripped,
one-minute load about 2):

| | without `intl` | with `intl` |
|---|---|---|
| `flux` | 60,741,544 bytes | 61,585,288 bytes (+843,744, +1.4%) |
| runtime (`solidrt`) | 80,087,304 bytes | 80,854,344 bytes (+767,040, +1.0%) |
| engine start, `flux` on an empty script (median of 200, two rounds) | 6.82 ms, 6.67 ms | 6.93 ms, 6.88 ms |

Before the cut `intl` added 1,216,352 and 1,161,056 bytes and 0.57 ms
of engine start. Per call (release `flux`, 100,000 calls after a
warm-up, two runs each with `TZ` unset and with `TZ=Europe/Amsterdam`):
a reused `DateTimeFormat.format` 2,507, 2,484, 2,456 and 2,451 ns;
`new Intl.DateTimeFormat().resolvedOptions().timeZone` (a new formatter
each call, what a library does once at init) 13,038, 13,165, 13,215 and
13,065 ns.

### Fixes of the review of the cut (2026-12-22)

- **No tz database on the host**: every named zone was a `RangeError`,
  `UTC` included (jiff's database is empty without a zoneinfo directory,
  and `db().get` fails before its UTC case), and the default `UTC` did
  not round-trip. `UTC` and every name ICU4X's IANA data makes an alias
  of it (`Etc/UTC`, `GMT`, `Zulu`, ...) now resolve to jiff's own UTC
  without the database. `intl_zone` runs flux with an empty tmpfs over
  `/usr/share/zoneinfo` in a user and mount namespace and checks that
  the default zone is `UTC` and round-trips, and that the aliases
  format. The other names (the maintainer's choice, complete over
  documented): jiff's `tzdb-bundle-always` on every target, which jiff's
  database takes after the system zoneinfo directory and the
  concatenated file, so a host without tz data uses the bundled
  `jiff-tzdb` and every name resolves; the same test checks named zones
  on both sides of a change and their round trip there. The iOS-only
  dependency line is gone (the bundle is everywhere now), and
  `jiff-tzdb-platform` left the lock. Sizes with the bundle (release,
  stripped, linux x86-64): `flux` 60,741,544 bytes without `intl`,
  61,895,112 with it (+1,153,568, +1.9%); the runtime 80,087,304 and
  81,098,536 (+1,011,232, +1.3%). The bundle adds about 0.25 to 0.3 MB
  over the cut's figures; the custom-runtime guide says about 1 MB.
- CI: the `check` job's workspace test runs `intl_zone` too; it lifts
  the AppArmor restriction of user namespaces before it, as `test-flux`
  does. The trimmed-tree grep no longer names `icu_list`.
- Decided question 8 and "The scope cut" record the maintainer's
  decision alone, with no account of how the need was found (the final
  review's round).
- "Not verified" says what ran on macOS.
- Nine expected-failure reasons are what fails now (the absent
  `supportedValuesOf` and range methods; `canonicalize-calendar.js` on
  the `gregory` fallback).
- Leftovers of the removed parts: the `required`/`defaults` machinery
  of CreateDateTimeFormat (only the `toLocale*` methods took other
  values; the constructor's "any" and "date" are fixed now), the
  sub-minute offset check that changed no result, a duplicate constant,
  unused default parameters, two comments and a doc.
- `icu4x-datagen` without `unstable` writes the same 27 files (built
  without it and run); `unstable` is gone from the instructions.
  `icu_time` needs no `unstable` for forge.
- `resolvedOptions().hour` is `"2-digit"` where the 23-hour clock writes
  `03` (Node 26.13.1); forge and flux tests.
- flux-types' README lists the other `DateTimeFormat` and locale
  divergences the review checked against Node: a date with a zone name
  joined by a space, zone names before 1970, `era: "long"`, lone narrow
  month and weekday, the generic names of `UTC`, `Etc/GMT` named `GMT`,
  `-t-` aliases and `en-US-posix` kept, and the en-GB lookup to `en`.

### Fixes of the final review (2026-12-22)

- A two-digit year is reported only where it is written: ICU4X writes
  the full year beside a text month or alone, so `resolvedOptions().year`
  is `"numeric"` there (README divergence; forge and flux literals).
- Decided question 8 records the maintainer's decision alone.
- An offset default past `+23:59` (`TZ=XXX-24:59`; POSIX allows hour 24
  and glibc reads it) round-trips: `resolve` takes the default zone's
  own offset identifier as the default zone. `intl_zone` runs both forms.
- flux-types' README: the offset-zero line corrected (only the short
  name differs from ICU4C), and the long weekday with `at`, mixed
  numeric widths, the offset zone of zero with a long or generic name,
  the U+2212 minus, and the ignored `-u-hc-h24` keyword added; each
  checked against Node 26.13.1.
- The two change tests of `intl_zone` and the namespace runs kill their
  child (its process group for the namespace shell) when they fail, and
  bound the wait for its exit.
- Nits: a comment wrapped, `readLocaleMatcher` reused, `const` for a
  constant.

### Divergences of ICU4X from ICU4C found beyond decision 6

Each is a test literal with its reason, and in flux-types' README:

- A weekday with a time is glued with a comma (`Fri, 10 AM`; ICU4C
  `Fri 10 AM`), and a date with a zone name with a space
  (`1/2/2026 GMT-05:00`; ICU4C `1/2/2026, GMT-05:00`).
- At offset zero a zone's short name is `GMT+0` (ICU4C `GMT`); the long
  offset is `GMT+00:00` in both (corrected in the final review: an
  earlier line here said ICU4C writes `GMT` for it).
- A short date of a year far from now writes it in full (`5/1/1886`;
  ICU4C `5/1/86`).
- `-u-` and `-t-` keyword value aliases are kept (`ca-islamicc`; ICU4C
  `islamic-civil`); `und` maximizes and minimizes to itself; a language
  subtag of 5 to 8 letters (`posix`) does not parse.

### test262

952 files at 3bdf15a6: 176 not run by a listed feature (Temporal, the
locale info, other calendars' eras, cross-realm, the normative-optional
legacy constructors, `dayPeriod`, RelativeTimeFormat, DisplayNames);
of the 776 run, 623 pass and 153 fail, each listed with its reason:
other locales (28), the left-out styles and notations (72), the
left-out `formatRange` of `NumberFormat` (14), one file that constructs
`Intl.Collator`, other calendars (9) and numbering systems (5), `h24`
(3), and the ICU4X divergences above (21). The harness's
`testWithIntlConstructors` no longer starts with `Collator` (one line
patched by the vendoring script, in the data README): 21 files that
failed on it now test the constructors flux has, and 2 more pass since
the arrays are made with data properties. On Windows the runner skips
the files that build local times with `Date` (the QuickJS-ng offset
defect, decided question 4). The seven groups take 6 s of test host
time together on a debug `flux`.

### Measurements

Of the build before the scope cut; the cut's own figures are in "The
scope cut" above.

Release builds (`release` profile, linux x86-64), the same lane with and
without the `intl` feature, taken again after the fixes of the third
review (one-minute load 2.5 to 3.6 on 24 cores, other sessions' work
running); the size rows are also in the horizon note.

| | without `intl` | with `intl` |
|---|---|---|
| `flux` stripped | 60,741,320 bytes | 61,957,672 bytes (+1,216,352) |
| runtime (`solidrt`) stripped | 80,088,328 bytes | 81,249,384 bytes (+1,161,056) |
| engine start, `flux` on an empty script (median of 200 runs, two rounds) | 7.07 ms, 7.08 ms | 7.64 ms, 7.66 ms |

So engine start costs about 0.57 ms more: the three sources are built
and their constructors defined at start (no ICU4X or jiff code runs
then). The first round, on a quieter machine, measured 6.78 and 7.23 ms.
Per call, over 100,000 calls after a warm-up (release `flux` with the
memo and the pinned name of the coordinator's decisions, taken again
after the fixes of the fourth review on a quiet machine (load 0.3),
`TZ` unset unless named, two runs):

| call | ns per call |
|---|---|
| `format` on one reused `DateTimeFormat` (medium date and time, `America/New_York`) | 2,569, 2,575 |
| `format` on one reused `NumberFormat` | 1,351, 1,353 |
| `date.toLocaleString()` (no arguments: the cached formatter, the default zone's offsets read on each call, its name pinned on glibc, its check memoized), `TZ` unset | 2,940, 2,950 |
| the same, `TZ=Europe/Amsterdam` | 2,982, 2,985 |
| `(x).toLocaleString()` (no arguments) | 1,240, 1,260 |

The no-argument `date.toLocaleString()` was 2,548 and 2,561 ns in the
first round, when the system zone was reused for one second. Each call
reads the default zone again (decision 8): the platform's name, the C
library's offsets at three instants, and, before the memo of the
coordinator's decision, the ICU4X and jiff lookups and the comparison.
Per `TZ` form, the no-argument call against `format` on a reused default
`DateTimeFormat`: before the memo, with the memo, and with the memo and
the name pinned on glibc (one run each, load 4.5 to 5.3):

| `TZ` | before | memo | memo and pinned name | reused default `format` |
|---|---|---|---|---|
| unset (the `/etc/localtime` link) | 4,961 | 4,624 | 3,006 | 1,980 |
| `UTC` | 3,167 | 2,909 | 2,834 | 1,908 |
| `Europe/Amsterdam` | 3,271 | 3,174 | 3,066 | 1,956 |
| `CET-1CEST` (`+01:00`) | 3,008 | 2,791 | 2,746 | 1,849 |

The memo takes off about 100 to 350 ns, the pinned name the
`/etc/localtime` read (about 1,600 ns with `TZ` unset). What stays,
about 900 to 1,100 ns over `format`, is what each call reads on purpose:
the C library's offsets at three instants, the memo's lookup and the
native call that returns the identifier, which the JS cache compares
with the last one.

### Tests run

- `cargo test -p ore`: the `TZ` forms and the host zone. By hand on the
  `flux` binary: `TZ` unset gives the `/etc/localtime` zone, a name and
  `:name` the name, a zoneinfo path the name after `zoneinfo/`, a rule
  string and an empty `TZ` give `UTC`.
- `cargo test -p forge --features intl --lib intl`, and the url tests.
- `cargo test -p flux --lib --features test,http,intl`, `--features gui`,
  `--test capabilities` with and without `intl`, `--features intl --test
  intl_zone`.
- `bun run sol test`: every file, the intl and test262 files included.
- `bun run sol check` at the repo root (331 entries then; it found type
  errors in two of this item's own test files, fixed and rechecked). The
  scan that failed a planted `new Intl.Collator()` left the item in the
  third review (decided question 7).
- `cargo clippy` on ore, forge and flux: no warning in a file of this
  item, the same counts as without `intl`.
- After the fixes of the first review: `cargo test -p ore` 140,
  `cargo test -p forge --features intl --lib` 229, `cargo test -p flux
  --lib --features test,http,intl` 93 and `--features gui` 134,
  `--test capabilities` 4 with and 4 without `intl`, `intl_zone` 3;
  `bun run sol test` 2408 in 216 files; the intl and test262 files again
  on the release `flux`; `sol check` on the changed entries; clippy as
  above. `bun scripts/audit.ts` (main checkout's script, run from a copy
  in the worktree) reports only three lines of files this item does not
  touch (`flux/src/forge_plugins/wasm.rs`, `flux/src/plugins/value.rs`),
  under a rule that script gained after the first run.
- `cargo tree -p lattice --no-default-features -e normal`: no ICU4X
  formatter crate and no jiff (also a CI step now).

- After the scope cut: `cargo test -p ore --lib` 138,
  `cargo test -p forge --features intl --lib` 218, `cargo test -p flux
  --lib --features test,http,intl` 92 and `--features gui` 134,
  `--test capabilities` 4 with and 4 without `intl`, `intl_zone` 10;
  `bun run sol test` 1871 in 210 files (`intl.test.ts` 19, the
  `intl` and `datetimeformat` test262 groups 84 and 161); `bun run sol
  check` 325 entries; clippy with no warning in the item's files;
  `cargo tree -p lattice --no-default-features` without any Intl crate.

- After the final review: `cargo test -p forge --features intl --lib`
  220, `cargo test -p flux --lib --features test,http,intl` 92,
  `intl_zone` 11 (the no-database namespace test among them); the intl
  sol test files 19, 84, 161 and 2; `sol check` on the changed test
  files; clippy with no warning in the item's files.

### Not verified

- The second desktop OS was macOS: the coordinator ran the ore, forge
  and flux tests and the intl sol test files there on 2026-12-22, for
  the states of patches 3 to 5 (the zone code included; the run of
  patch 5 found the two Linux-only `intl_zone` expectations fixed in
  "The scope cut"), and a run of the cut is going on. Windows was not
  run or compiled here (no Windows target on this machine); CI's
  Windows jobs are the first build of its code. Android and iOS were
  not built.
- The engine-start "before" figure is the same lane built without
  `intl`, not the lane's base commit: the base commit was not built.
- The Windows branch of `ore::timezone::local_offset_at`
  (`GetTimeZoneInformation`) was not compiled here: no Windows target
  is installed on this machine. CI's Windows job compiles and runs it.
