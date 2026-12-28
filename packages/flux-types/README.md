# @solidrt/flux-types

TypeScript type definitions for the [SolidRT](https://github.com/wellawaretech/solidrt)
`flux` runtime: the `Flux` global, the `flux:*` capability modules, the
web-standard globals flux provides, and the GUI globals; plus the `sol:*`
modules of the SolidRT runner (lattice) that runs an app over flux.

The runtime is QuickJS, not a browser or Node, so it ships neither `lib.dom` nor
the Bun/Node libraries. This package is the single source of truth for everything
the flux runtime exposes, including web standards like `fetch`, `Response`,
`WebSocket`, `console`, and timers, and for what the runner adds on top.

## Installation

```sh
bun add -d @solidrt/flux-types
```

Then configure `tsconfig.json` so TypeScript uses these types and does **not**
pull in browser or Bun/Node globals that the runtime does not have:

```json
{
  "compilerOptions": {
    "lib": ["ESNext"],
    "types": ["@solidrt/flux-types"]
  }
}
```

- `lib: ["ESNext"]` keeps the genuine ECMAScript types (Promise, Array, Map,
  TypedArrays, `Symbol.asyncIterator`) while dropping the DOM. Including `"dom"`
  would advertise `document`, `window`, `localStorage`, and other APIs that do
  not exist in flux.
- `types: ["@solidrt/flux-types"]` makes the `flux:*` modules (ambient module
  declarations) and the runtime globals visible.

Do **not** also add `@types/bun` or `@types/node`: they declare `Bun.*`,
`bun:*`/`node:*` modules, `process`, `Buffer`, and other APIs the runtime does
not provide, and they collide with the web-standard globals declared here.

If you already maintain a `types` array, add to it rather than replacing it:
listing `types` disables TypeScript's automatic inclusion, so every package you
rely on must be named. A project built by the sol bundler also names
`@solidrt/cli`, which declares the inlined asset imports (`with { type:
"binary" }` and friends); those are the bundler's contract, not the runtime's,
so they are not in this package.

## What's covered

- `Flux` global (`version`, `capabilities`).
- `flux:*` modules: `flux:http`, `flux:fs`, `flux:sqlite`, `flux:subprocess`,
  `flux:p2p`, `flux:net`, `flux:ssh`, `flux:discovery`, `flux:process`,
  `flux:tty`, `flux:path`, `flux:wasm`,
  and (on a gui-enabled runtime)
  `flux:camera`, `flux:microphone`, `flux:audio`, `flux:gpu`, `flux:spatial`,
  `flux:font`.
- Web-standard globals: `console`, `fetch` + `Headers`/`Request`/`Response`,
  `Blob`/`File`/`FormData`,
  `ReadableStream`/`WritableStream`/`TransformStream`,
  `CompressionStream`/`DecompressionStream`,
  `setTimeout`/`setInterval`/`setImmediate`/`requestIdleCallback`/`queueMicrotask`, `performance`, `WebSocket`,
  `TextEncoder`/`TextDecoder` and `TextEncoderStream`/`TextDecoderStream`,
  `URL`/`URLSearchParams`, `crypto` (`getRandomValues`, `randomUUID`,
  `subtle`) with `Crypto`/`SubtleCrypto`/`CryptoKey`,
  `Event`/`EventTarget`/`CustomEvent` with `MessageEvent`/`CloseEvent`/`ErrorEvent`/`PromiseRejectionEvent`,
  `AbortController`/`AbortSignal`, `DOMException`, `reportError`, and the global's own
  `addEventListener` with `onerror`/`onunhandledrejection`/`onrejectionhandled`.
  Each behaves as its standard says for what it declares; what flux leaves out
  of a standard, and the few extensions (an async iterable as a body,
  `maxBytes` and `maxParts` on a body read, `slot` and `client` on `fetch`,
  the `WebSocket` options `{ protocols, client }` in place of the
  subprotocols), are listed at the top of its file.
- GUI globals (gui-enabled runtime only): `requestAnimationFrame` /
  `cancelAnimationFrame` (web-standard names, so kept global).
- `sol:*` modules of the SolidRT runner (lattice), absent on the bare `flux`
  binary: `sol:events`, `sol:app` and `sol:render` in every runner build,
  `sol:dev` and `sol:apps` live on dev and go clients (no-ops elsewhere, see
  their `available`), `sol:test` in a test host (`sol test`). Apps reach these
  through `@solidrt/core` and `@solidrt/test`; the modules are for the layers
  that build them.

## `Intl`: en-US

`Intl` holds two members: `Intl.getCanonicalLocales` and
`Intl.DateTimeFormat`. It carries one locale, `en-US`; `en` is available
on the same data. A request for any other locale resolves to `en-US` by
ECMA-402's lookup: `new Intl.DateTimeFormat("de").resolvedOptions().locale`
is `"en-US"` and `Intl.DateTimeFormat.supportedLocalesOf(["de"])` is
`[]`. The default is `en-US` whatever `navigator.languages` says.

| Ships | Left out |
|---|---|
| `Intl.getCanonicalLocales` | every other locale, `Intl.supportedValuesOf` |
| `Intl.DateTimeFormat`: the Gregorian calendar, every IANA zone and offset zones (`+01:00`), `dateStyle` and `timeStyle`, the component options, `hourCycle` `h11`, `h12`, `h23` and `hour12`, every `timeZoneName`; `format`, `formatToParts`, `resolvedOptions`, `supportedLocalesOf` | `formatRange`, `formatRangeToParts`; other calendars (a `calendar` falls back to `gregory`), the `dayPeriod` option, `hourCycle: "h24"` |
| | every other constructor: `Collator`, `NumberFormat`, `PluralRules`, `ListFormat`, `Locale`, `Segmenter`, `RelativeTimeFormat`, `DisplayNames`, `DurationFormat` |

A left-out constructor or method is absent
(`typeof Intl.NumberFormat === "undefined"`), so a library that tests per
constructor (FormatJS's `shouldPolyfill`) can polyfill it. A library that
decides with one test, `typeof Intl === "undefined"`, loads no polyfill
and then fails on the first constructor it uses. A left-out option value
is a `RangeError` that names it (`hourCycle "h24" is not in this build of
Intl (en-US only)`); it is never ignored. A `-u-hc-h24` keyword in a
locale tag is no option: it is ignored, as ResolveLocale ignores a value
the locale does not support, and the hour cycle is `h12`. A
`numberingSystem` other than `latn` falls back to it.

The `toLocaleString` family (`Date`, `Number`, `BigInt`, `Array`, the
typed arrays, `toLocaleDateString`, `toLocaleTimeString`) keeps the
engine's own methods, with `Intl` or without: they ignore their `locales`
and `options`, `timeZone` included, and format in the host zone.
`d.toLocaleString("en-US", { timeZone })` is not a zone conversion here;
a library that relies on it gets the host zone. Use
`Intl.DateTimeFormat` with `timeZone` and `formatToParts`.

ICU4X formats some en-US cases differently from ICU4C (Node, the
browsers), within what ECMA-402 leaves to the implementation:

- A component bag that is no semantic skeleton is widened to the nearest
  one: `{ minute: "numeric" }` gives `10:04 AM`, a weekday with an hour
  is joined with a comma (`Fri, 10 AM`) and a long weekday with `at`
  (`Friday at 10 AM`; ICU4C `Friday 10 AM`), mixed widths take one width
  (`{ month: "numeric", day: "2-digit" }` gives `01/02`; ICU4C `1/02`).
  `resolvedOptions()` reports the fields that are rendered.
- A two-digit year is written only beside a numeric month
  (`{ year: "2-digit" }` gives `2026`, with a short month `Jan 2026`;
  ICU4C `26`, `Jan 26`); `resolvedOptions()` then reports `"numeric"`.
- A year before 1000, or before year 1, gets its era (`999 AD`, `8 BC`)
  where ICU4C writes the year alone; no ICU4X year style leaves it out,
  and `resolvedOptions()` does not report that era.
- At offset zero a zone's short name is `GMT+0` (`Europe/London` in
  winter; ICU4C `GMT`); the offset forms are `GMT+0` and `GMT+00:00` in
  both. An offset `timeZone` of zero with a long or generic name writes
  `GMT+00:00` or `GMT+0` (ICU4C `Greenwich Mean Time`, `GMT`).
- An offset `timeZone` with the minus sign U+2212 is a `RangeError`
  (ICU4C accepts it).
- A short date of a year far from now writes the year in full.
- A date with a zone name is joined with a space (`1/2/2026 EST`; ICU4C
  `1/2/2026, EST`).
- A zone's names hold before 1970 too (`EST`, `India Standard Time`),
  where ICU4C writes the offset (`GMT-5`, `GMT+05:30`).
- `era: "long"` writes `AD` (ICU4C `Anno Domini`), and a lone narrow
  month or weekday writes the short name (`Jan`, `Fri`; ICU4C `J`, `F`).
- The generic names of `UTC` are `UTC` and `Coordinated Universal Time`
  (ICU4C `GMT+0`, `GMT+00:00`); `Etc/GMT` and `GMT` are named `GMT`
  (ICU4C `UTC`).
- `-u-` and `-t-` keyword value aliases are kept as they are
  (`ca-islamicc`, `en-t-d0-name`; ICU4C `islamic-civil`,
  `en-t-d0-charname`), `en-US-posix` stays as written (ICU4C
  `en-US-u-va-posix`), and a language subtag of 5 to 8 letters (`posix`
  alone), which UTS 35 allows, is a `RangeError`.
- `en-GB` and every other English tag resolve to `en`:
  `new Intl.DateTimeFormat("en-GB").resolvedOptions().locale` is `"en"`,
  `supportedLocalesOf(["en-GB"])` is `["en-GB"]` (its prefix `en` is
  available, ECMA-402's lookup), and the output is en-US's (`1/2/2026`;
  ICU4C, which has en-GB data, `02/01/2026`).

CLDR's data puts a narrow no-break space (U+202F) before AM and PM; Intl
writes a plain space, as Node and Bun do.

The time zone of a format without a `timeZone` is the local zone, and its
offsets are the ones the engine's `Date` uses: the C library's
`localtime_r` on Linux, macOS, iOS and Android, `GetTimeZoneInformation`
on Windows. So `Intl` and `Date` agree for every `TZ` form (a zone name, a
path, a POSIX rule string, a copied zone file) and follow a change of the
system zone exactly as far as the C library does (glibc's `localtime_r`
keeps the zone it read first). Its offset is in whole minutes, toward
zero, as `Date` takes it: a zone file's offset with seconds (local mean
time before 1900) is the same minute in both.

Its name, `resolvedOptions().timeZone`, is the platform's (`TZ`, or the
system's setting: the `/etc/localtime` link, `/etc/timezone`, the system
time zone of macOS and iOS, Android's `persist.sys.timezone`, Windows'
zone in IANA form) when ICU4X's identifier data and the tz database know
it and its rules give the C library's offsets now and half a year either
side, written as its primary identifier, as ECMA-402 asks (`US/Eastern`
is `America/New_York`, `Etc/UTC` is `UTC`); else `UTC` when those
offsets are all zero; else the offset now (`+01:00`), as ECMA-402
allows for a host zone that is no named zone (a rule string, a copied
file, a zone newer than the data, a stale name). On Windows the name is
checked at the present moment only: there the engine's `Date` takes the
offset of the present moment for every date (a QuickJS-ng defect), and
the local zone does the same, so half a year away no zone with daylight
saving time would match. The name follows a change of the system zone
as far as the offsets do: on Linux (glibc) it is read once and kept, as
`localtime_r` keeps the zone; with musl it is read again when `TZ`
changes; on macOS and Windows when the setting changes; on iOS and
Android on every use. Zone names
(`EST`, `Eastern Standard Time`) are ICU4X's for a named local zone,
offsets (`GMT+1`) otherwise.

The name goes back in as a `timeZone`, and like every explicit
`timeZone` it then has its own rules, not the C library's: a name the
tz database's (the same offsets, where the name passed the check above),
an offset identifier that fixed offset. A rule string with daylight
saving time (`TZ=CET-1CEST`) is named by its offset now (`+01:00` in
winter), so in summer the round trip differs: the default zone writes
`2:00 PM GMT+2`, `timeZone: "+01:00"` writes `1:00 PM GMT+1`. An offset
past `+23:59`, which only a rule string gives (`TZ=XXX-24:59`, POSIX
allows hour 24), is no offset identifier ECMA-402 accepts: passed back,
it is the default zone itself, with the C library's rules.

A `timeZone` name is valid when ICU4X's identifier data knows it and the
tz database has it (`posixrules`, `Factory` and `Etc/Unknown` are no
zones); `UTC` and its aliases (`Etc/UTC`, `GMT`, `Zulu`) need no
database. `resolvedOptions().timeZone` is the zone as given, in the
database's case (`Asia/Calcutta` stays `Asia/Calcutta`). An instant past
the database's years (after 9999, before -9999) takes the rules of the
same date whole 400-year cycles nearer. A named `timeZone` takes its
rules from the platform's tz database where it has one (the zoneinfo
directory on Linux and macOS, the tzdata file on Android), and from the
database bundled into the runtime where it has none (Windows, iOS, a
host or container without tz data), so every zone is there on every
platform. A system database older than the bundled one can lack a zone
that was added after it.

TypeScript's `lib: ["ESNext"]` declares every `Intl` constructor and
method, the left-out ones too, so a type check passes for
`new Intl.NumberFormat()`. The
constructor is absent in the player as in a packed app, so the app sees
the `TypeError` on its first run. A left-out option value throws its
`RangeError` at run time too.

`Intl` is the `intl` cargo feature (the `intl` capability). A custom
runtime built without it has no `Intl` (`typeof Intl === "undefined"`);
the `toLocale*` methods are the engine's either way.

## License

MIT. Copyright (c) 2026 Antoine van Wel.