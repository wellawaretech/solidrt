---
title: Add the Intl global
description: flux ships no ECMA-402, which ECMA-262 allows; a library that needs Intl fails at load unless the app bundles a polyfill. The direction is a native Intl over ICU4X, measured at about +3.9 MB for English alone and +14.7 MB for every locale; the maintainer left it out on 2026-12-20 because no app has needed it, and the shape if it comes back is an opt-in build feature.
created: 2026-12-19
---

# Add the Intl global

## Where it stands

The maintainer's decision (2026-12-20): flux ships no `Intl` for now. It
was planned in the wave of [wave-flux-web-standards](../done/wave-flux-web-standards.md) and taken
out before any code: the cost is megabytes in every app, and no app has
needed it yet. How more than one locale would ship is also undecided.
The absence is documented in `packages/flux-types` and
`docs/runtime/index.md` (flux-standards-fidelity, decision 24).

## Today

QuickJS-ng ships no `Intl`, so `typeof Intl` is `"undefined"`. The
`toLocaleString`, `toLocaleDateString`, `toLocaleTimeString` and
`localeCompare` methods use the host's conventions and do not use their
locale and options arguments. ECMA-262 allows exactly this for an
engine without ECMA-402, so it is not a standards defect:

```
typeof Intl                                             -> undefined
(1234.5).toLocaleString("de-DE")                        -> 1234.5
new Date(0).toLocaleDateString("en-US", {month:"long"}) -> 01/01/1970
"a".localeCompare("b", "sv")                            -> -1
```

An app that needs `Intl` bundles a polyfill. An ICU message-format i18n
library builds a cache over `Intl` constructors when its module is
evaluated, so without one such an app fails to load with
`ReferenceError: Intl is not defined`. The pure-JS route (the FormatJS
polyfills, English data only, plus a hand-written code-unit `Collator`)
is 1.4 MB minified, all parsed at startup, runs its decimal arithmetic
in JS on every call, and collates anything but ASCII wrongly.

## The case for and against

For: an app's date and number display and its translation layer (plural
forms, list joins, sorted names) stand on `Intl`; every other runtime an
app shares code with has it; the polyfill route is slow, large in JS and
wrong for collation.

Against: the cost is native size in every app that does not use it
(Measurements below: the floor is code and locale-free data, not the
locales), and no app on SolidRT has needed it yet.

## What would make it worth doing

An app that formats for users in more than one locale, or an i18n
library an app wants that the polyfill route makes too slow at startup.
The size question then has an answer that does not charge other apps:
the shape below.

## The shape if it comes back

- **An opt-in build feature.** `intl` as a cargo feature at forge, flux
  and lattice, in the [module-feature-flags](../backlog/module-feature-flags.md)
  shape, off in the stock runtime; an app that wants it builds a custom
  runtime with it. Without it, `typeof Intl` is `"undefined"` and the
  methods above stay QuickJS-ng's. Not a stub that throws: a library's
  feature test is `typeof Intl`. The dev client carries every feature,
  so it has to tell an app that uses `Intl` when its packed runtime
  will not have it; otherwise the app works in dev and fails packed.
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
- **The OS facts from ore.** The default locale is the first of
  `navigator.languages` the data carries. The system time zone is a new
  ore fact (`None` where the platform does not tell it, which ECMA-402
  turns into `"UTC"`). The zone rules come from a time zone database
  (`jiff`), because ICU4X formats zone names but is not a zone database.
- **Placement.** Formatting in `forge::intl` over plain values; the
  marshal and the redefined `toLocale*` and `localeCompare` methods in
  `flux/src/standards_plugins/` (QuickJS-ng's prototype methods are
  writable, so no engine fork).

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
  - behind the `unstable` cargo feature of a stable crate: plural ranges
    (`selectRange`), `CompactDecimalFormatter` (notation `compact`),
    `DateRangeFormatter` (`formatRange`);
  - only in `icu_experimental` 0.7.0 ("pre-release components, all code
    unstable"): currency, percent and unit formatting, relative time,
    display names, duration formatting;
  - not there (read again in the overlap review, 2026-12-20, in the
    2.4.0 and 0.7.0 sources): a scientific or engineering formatter
    (`fixed_decimal` has a `ScientificDecimal` type, but `icu_decimal`
    has no formatter for it and `DecimalSymbols` carries no exponent
    symbol); a number range pattern (`icu_decimal` has none; only
    `icu_plurals` has ranges); unit names outside the five categories
    area, duration, length, mass and volume
    (`icu_experimental::measure::category`), so no byte, temperature or
    degree; display names other than region, script, variant, language
    and locale (`displaynames.rs`); a flexible day period field in the
    field set builder (`icu_datetime::builder`).
  - there, although the first draft of this plan listed it as missing:
    date ranges with time fields. `icu_datetime::range` has a time
    difference path (`difference.rs`, `is_time_diff`) and a
    `NoCalendarRangeFormatter` "optimized for time and time zone
    formatting".
  - not traced to the end: whether the `per` pattern of the units
    essentials data (`dimension::provider::units::essentials`) is
    reachable through a public constructor for a compound unit.
  - ICU4X is not a time zone database: its own offset calculator is
    deprecated since 2.1 as "a bad approximation of a time zone
    database". It formats a zone's names; the offset at an instant must
    come from outside.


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
[runtime-optimization](../backlog/runtime-optimization.md)): +37% for the
full set with the experimental parts, +22% for the stable components only.

What this plan uses from the table, after the maintainer's decision of
2026-12-20 (one locale, en-US): the `en` only rows. **+3.92 MB** with
the experimental parts, +3.66 MB with the stable components only, on
every target; about +10% on the 40 MB runtime. The 186-locale rows are
kept as the record of what more locales cost.

One ICU4X in the tree: resolving the probe with `url` =2.5.8 beside the
2.4 components moved `icu_normalizer`, `icu_properties`, `icu_collections`,
`icu_provider` and `icu_locale_core` from 2.2.0 to 2.4.0 and left one copy
of each. `idna` asks for the 2.x line, so the workspace lock moves the same
way. Checked in the overlap review against the manifests in the
registry: `idna_adapter` 1.2.2 (what `idna` 1.1.0 resolves to in the
lock) asks `icu_normalizer` and `icu_properties` "2.2", a caret
requirement that 2.4.0 meets; `icu_experimental` 0.7.0 asks both
"~2.4.0". So one copy is possible, and a later bump of the ICU4X pins
must move `icu_experimental` in the same change.

