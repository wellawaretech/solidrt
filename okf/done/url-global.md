---
title: Add the WHATWG URL global
description: flux has no URL class, so new URL(...) throws "URL is not defined" and an app parses a relay URL or any URL by splitting strings; a thin standards_plugins marshal over the url crate forge already pins gives the standard shape.
created: 2026-11-16
completed: 2026-12-21
---

# Add the WHATWG URL global

## Symptom

`new URL("http://token@host:1234/")` throws "URL is not defined". There is
no `URL` in flux/src/standards_plugins/ and none in
packages/flux-types/standards/. An app that has to take a `flux:p2p` relay
URL apart (the token in the user part, the port) does it with `split`.

## Shape

A `URL` global in `standards_plugins/` (a web standard goes there), with
the standard constructor (absolute, and relative with a base), `href`,
`origin`, `protocol`, `username`, `password`, `host`, `hostname`, `port`,
`pathname`, `search`, `hash`, `toString`, `toJSON`, and `URL.canParse`.
`searchParams` and `URLSearchParams` belong in this item. A networking
client built on a common RPC stack failed at module load on a
`` `https://...?${new URLSearchParams({...})}` `` template in a constant,
and then on every request: it assembles endpoints with `new URL(path,
base)`, query strings with `URLSearchParams`, and reads a pairing token
from `url.hash`. The app's workaround, a pure-JS WHATWG polyfill bundled
first, is what every networking app on flux would have to find and vet.

Backing: the `url` crate (forge pins `=2.5.9`, the newest release on
crates.io on 2026-12-20), which implements the WHATWG algorithm.

## Prior art

- **The WHATWG URL Standard**: the `URL` and `URLSearchParams` interfaces,
  the `application/x-www-form-urlencoded` parser and serializer, and the
  "update steps" that tie a `URLSearchParams` to its `URL`.
- **Deno** (`deno_url`): JS classes over a small Rust op layer on the same
  `url` crate. One op parses (with or without a base), one "reparse" op
  applies a setter through `url::quirks` and returns the new state, two
  ops parse and serialize a query. The `URLSearchParams` list lives in JS.
- **Node**: JS classes (`internal/url`) over the ada C++ parser, with a
  parse binding and an update binding. The `URLSearchParams` list lives
  in JS.
- **Bun**: WebKit's native `URL` and `URLSearchParams` classes behind
  generated bindings: the all-native alternative.

The shape Deno and Node share, and this plan takes: the `URL` object holds
its serialized `href` and the components derived from it; every setter
goes to the native parser and replaces that state; `URLSearchParams` is a
JS list with an optional back-pointer to its `URL`, and a mutation writes
through the `search` setter.

## Decisions

1. **JS classes over Rust ops, not Rust classes.** `URL` and
   `URLSearchParams` are plain JS in `standards_plugins/url.js`, a
   per-engine source loaded through `plugins/js_source.rs` (specified in
   [event-target](event-target.md) decision 2; it is the wave's base
   commit, so it is there when this lane branches), over five native
   functions.
   Rejected: two `#[rquickjs::class]` types in the style of `headers.rs`.
   Reasons: the live binding is a reference cycle between the two objects
   (free in JS, a traced `Class` cycle in Rust); the iterators, the
   constructor overloads (string, sequence of pairs, record, any iterable)
   and `forEach` are JS protocol work; `sort` must order by UTF-16 code
   units, which is JS's own string comparison and not Rust's; and the
   USVString conversion of a lone surrogate is `toWellFormed()` in JS,
   where the rquickjs string conversion fails on it.
2. **The parsing lives in a forge core, `forge::url`, over plain values.**
   The plugin marshals it and nothing more. Rejected: `flux` depending on
   the `url` crate directly (a new crate edge, and the next two items of
   the lane need the same functions from Rust: `Response.redirect`,
   `Request` URL validation and the redirect `Location` in
   flux-standards-fidelity, the urlencoded branch of `formData()` in
   blob-formdata-file; event-target's socket parses its URL with it
   too). `forge::url::parse_query` is the one
   `application/x-www-form-urlencoded` parser of the wave: `formData()`
   calls it and does not reach for `form_urlencoded` itself.
3. **forge's `url` dependency becomes unconditional** (today optional,
   behind `p2p` and `p2p-relay`). It is no new dependency: `url` 2.5.9 is
   already in every forge build through `hickory-proto`, which forge
   names without a feature (checked in the overlap review: `cargo tree
   -p forge --no-default-features -i url` shows `url v2.5.9` under
   `hickory-proto v0.26.4`). The query
   functions use `url::form_urlencoded`, the crate's re-export, so forge
   names no further crate.
4. **Components cross as strings, computed by `url::quirks`.** A parse
   returns `href` plus the ten derived strings; the JS getters read them.
   Rejected: Deno's and Node's offsets into `href`. That form repeats the
   getter rules in JS (the default port, the `:` of `protocol`, the empty
   `?`); `quirks` is the crate's own WHATWG getter set and is what its WPT
   run tests. The cost is eleven short strings per parse or setter call.
5. **A setter reparses.** `set(href, component, value)` parses the
   object's own `href`, applies the `quirks` setter and returns the new
   record (Deno's reparse op). A setter the standard refuses leaves the
   URL as it was, with no throw; only the `href` setter throws
   (`TypeError`). No Rust object lives per `URL`.
6. **The full standard surface of both interfaces.** `URL`: constructor
   (`url`, optional `base`, each a string or anything with a string form),
   `URL.parse`, `URL.canParse`, `href`, `origin`, `protocol`, `username`,
   `password`, `host`, `hostname`, `port`, `pathname`, `search`, `hash`,
   `searchParams`, `toString`, `toJSON`. `URLSearchParams`: the three
   init forms, `append`, `delete(name, value?)`, `get`, `getAll`,
   `has(name, value?)`, `set`, `sort`, `size`, `toString`, `forEach`,
   `entries`, `keys`, `values`, `Symbol.iterator`. Web IDL behaviour that
   libraries test for is kept: `TypeError` on a missing required
   argument and on a foreign `this` (private fields are the brand),
   enumerable accessors and methods, `Symbol.toStringTag`, iterators that
   read the live list by index. Both classes print their state on the
   console by the wave's one rule (flux-standards-fidelity decision 5):
   a non-enumerable method under
   `Symbol.for("nodejs.util.inspect.custom")` that returns, for a `URL`,
   an object of `href` and the ten components, and for a
   `URLSearchParams`, the pairs. The method is plain JS and needs
   nothing from the printer, which lands with the next item.
7. **Left out, and said so in `url.d.ts`:** `URL.createObjectURL` and
   `URL.revokeObjectURL`. The File API defines them, and they need a
   blob URL store and a loader for `blob:` URLs, which flux does not
   have. They stay `undefined`, so a `typeof` check works.
   blob-formdata-file does not add them either; a consumer of `blob:`
   URLs (an image source) is a design of its own. `URLPattern` is a
   separate standard and is not part of this item. The parser's known
   differences from the standard are the `url` crate's (file URLs with
   extra slashes or a Windows drive letter, spaces before the query of an
   opaque path); the vendored list in decision 9 is their record.
8. **`URLSearchParams` as a body is flux-standards-fidelity's**, the
   next item of the lane (settled in the overlap review; the first
   draft named blob-formdata-file). That item creates the one
   `extract_body` with its default `Content-Type`, and the
   `URLSearchParams` arm
   (`application/x-www-form-urlencoded;charset=UTF-8`) is one of its
   first arms; an arm added here would be written twice, since it
   rewrites `request.rs`, `response.rs` and `fetch.rs`. This item hands
   over what the arm and `formData()` need: `forge::url::parse_query`
   and `serialize_query`, and the brand-checked `paramsText(value)`
   that `url.js` returns under `internals` (Work, step 3). The Rust
   function over it, `url::search_params_text`, lands with its first
   caller in fidelity, not here as dead code.
   `fetch(new URL(...))` is finding 8 of flux-standards-fidelity and
   needs nothing from here but `toString`.
9. **The WPT data is vendored whole, with a list of expected failures.**
   `urltestdata.json` and `setters_tests.json` from web-platform-tests
   (BSD-3-Clause) at a recorded commit, in `flux/tests/data/wpt-url/`
   with the licence and the commit. The test fails on a case outside the
   list that fails, and on a listed case that passes, so a bump of the
   `url` crate shows what it changed. Rejected: a hand-picked subset (it
   tests what we thought of) and trusting the crate's own WPT run (it
   does not cover our marshalling, the USVString step or the JS getters).
10. **The failure is one `TypeError`**, `Invalid URL: <input>` (and
    `with base <base>` when one was given), with the input cut at a named
    length. The standard has one failure and no reasons; the `url`
    crate's `ParseError` text is not passed on.
11. **No size cap of our own.** A URL or a query string is a JS string the
    app already holds, and every result is proportional to it. The caps
    belong where bytes come in from outside (the fetch and server body
    limits).

## Work

In order. Placement: the parsing is the same code on every platform
(forge); the JS surface is a web standard (`standards_plugins/`).

1. `forge/Cargo.toml`: `url = "=2.5.9"` without `optional`; drop
   `dep:url` from the `p2p` and `p2p-relay` features; update the comment
   above it. Update `.github/TOOLCHAIN.md` if it lists the pin.
2. `forge/src/url.rs` (new, `pub mod url;` in `lib.rs`, no feature gate;
   inside it the crate is `::url`):
   - `pub struct UrlRecord { href, origin, protocol, username, password,
     host, hostname, port, pathname, search, hash: String }`, with
     `impl From<UrlRecord> for forge::Value` (an object, the field names
     as keys).
   - `pub enum Component { Href, Protocol, Username, Password, Host,
     Hostname, Port, Pathname, Search, Hash }` and
     `Component::from_name(&str) -> Option<Component>`.
   - `pub fn parse(input: &str, base: Option<&str>) -> Option<UrlRecord>`
   - `pub fn can_parse(input: &str, base: Option<&str>) -> bool`
   - `pub fn set(href: &str, component: Component, value: &str) ->
     Option<UrlRecord>`: `None` only when `Href` does not parse; a
     refused setter returns the record unchanged.
   - `pub fn parse_query(input: &[u8]) -> Vec<(String, String)>` (bytes,
     as the standard's parser takes them: a body read by `formData()` is
     not yet text)
   - `pub fn serialize_query(pairs: &[(String, String)]) -> String`
   - `forge/src/tests/url.rs`: the unit tests of these functions.
3. `flux/src/standards_plugins/url.rs` (new, `pub mod url;` in
   `mod.rs`, no feature gate):
   - `pub(crate) fn init_url(ctx: &Ctx<'_>)`: builds `url.js` through
     `js_source::build` (source name `url`, so stack frames cite
     `flux:url`) with the native object as `deps`, installs `URL` and
     `URLSearchParams` with `js_source::install_globals`, and keeps
     `internals` in userdata (`UrlInternals`).
   - The native object: `parse(input, base?) -> record | null`,
     `canParse(input, base?) -> boolean`, `set(href, name, value) ->
     record | null`, `parseQuery(text) -> string[]` (name, value,
     name, value, ...), `serializeQuery(flat: string[]) -> string`.
     Each is a forward to `forge::url`; the record goes out through
     `Neutral`.
   - `internals` holds one function now: `paramsText(value)`, the
     serialized form when `value` is a `URLSearchParams` (by its private
     brand), else `null`. flux-standards-fidelity adds the Rust reader
     over it with its body arm: `pub(crate) fn search_params_text<'js>(
     ctx: &Ctx<'js>, val: &Value<'js>) -> rquickjs::Result<Option<
     String>>`.
   - `plugins/mod.rs`: call `init_url` after `init_text`, before
     `init_streams`.
4. `flux/src/standards_plugins/url.js` (new): `(native) => ({ URL,
   URLSearchParams, internals: { paramsText } })`. Named constants for the tuning
   literal (`ERROR_INPUT_MAX`). One `toUSV(value)` helper
   (`` `${value}`.toWellFormed() ``) on every string that enters. `URL`
   keeps `#record` and a lazy `#searchParams`; `URLSearchParams` keeps
   `#list` and `#url`. The update steps: serialize the list, set
   `search` on the URL (an empty list removes the `?`); the `search`
   and `href` setters refill the list.
5. `packages/flux-types/standards/url.d.ts` (new) and its reference in
   `index.d.ts`, directly after the `base64.d.ts` line (the comment
   above the references is rewritten once, by event-target Part B, the
   wave's last merge); the header says what is left out (decision 7)
   and points at the expected-failures list.
   `packages/flux-types/README.md`: add the two globals.
6. Docs and notes: `docs/runtime/index.md` (add `URL` and
   `URLSearchParams` to the list of globals, and take `URL` out of the
   "not there, on purpose" sentence and change nothing else in it:
   flux-standards-fidelity owns its final text and blob-formdata-file
   strikes its own two names; in Simplified Technical English); the header
   comment of `standards_plugins/mod.rs`; `flux/CLAUDE.md` (the
   standards layer list, `url.js` as a `js_source`); delete the `URL`
   line of `okf/ideas.md`.
7. Close: `git mv` this file to `okf/done/`, regenerate the index.

## Tests

All run under `bun run sol test --only flux` (the flux layer CI runs)
except the forge unit tests.

- `flux/tests/url.test.ts`: the symptom URL (`http://token@host:1234/`)
  and every component; a relative URL against a string base and a `URL`
  base; the failure (`TypeError`, no base, bad base, missing argument);
  `URL.parse` and `URL.canParse`; every setter, a refused setter that
  changes nothing, the `href` setter that throws; `origin` for a special
  scheme, an opaque one (`"null"`) and a `blob:` URL; `toString`,
  `toJSON` and `JSON.stringify`; an IDNA host, IPv4 and IPv6 forms; a
  lone surrogate becomes U+FFFD; a NUL inside the input; `instanceof`,
  `Symbol.toStringTag`, a method called on a foreign `this`;
  `typeof URL.createObjectURL` is `"undefined"`.
- `flux/tests/url-search-params.test.ts`: each init form (string with
  and without `?`, pairs, record, a `Map`, another instance, a pair of
  the wrong length); every method, with the value argument of `delete`
  and `has`; `sort` (stable, UTF-16 order); `size`; the iterators,
  `forEach`, and a mutation while iterating; the serializer (space as
  `+`, the unreserved set, UTF-8 percent bytes) and the parser (`+`, a
  bad percent sequence, invalid UTF-8); the template-string use from the
  symptom; the live binding both ways (`url.searchParams.append` shows
  in `url.href`, `url.search = ...` shows in the params, an emptied list
  removes the `?`), and `url.searchParams === url.searchParams`.
- `flux/tests/url-wpt.test.ts` with `flux/tests/data/wpt-url/`
  (`urltestdata.json`, `setters_tests.json`, `expected-failures.json`,
  `LICENSE`, a `README` with the WPT commit): every constructor case
  (failure, or `href` and each component) and every setter case, against
  the list, in both directions (decision 9). `tests/data/` is already
  exempt from the ASCII audit.
- `forge/src/tests/url.rs`: `parse` with and without a base, `set` per
  component and a refused one, `Component::from_name`, a query round
  trip.
- `bun run sol check` passes with the new declarations.

## Done looks like

- `URL` and `URLSearchParams` are globals in every flux engine (the
  `flux` binary, an app engine, an isolate) with the surface of decision
  6, and `new URL` works for the URLs `flux:p2p` and `flux:http` hand
  out.
- The three test files and the forge unit tests pass; the WPT run has no
  failure outside the recorded list.
- `packages/flux-types/standards/url.d.ts` declares both classes and
  names what is left out; the README and `docs/runtime/index.md` list
  them.
- `bun scripts/audit.ts` is clean, clippy adds no warning on forge and
  flux.
- The item is in `okf/done/` and the index is regenerated.

## Open questions

None. The overlap review settled the two points this plan raised:
`createObjectURL` stays out of the wave (decision 7), and the
`URLSearchParams` body arm belongs to flux-standards-fidelity (decision
8).

## Findings

- Landed in the wave of
  [wave-flux-web-standards](../plans/wave-flux-web-standards.md)
  (a6e8393d on the wave's integration branch). The review's 65535-pair
  bug (QuickJS caps a call at 65535 arguments, so `push(...array)`
  throws past it) is fixed with one list helper; the Web IDL helpers
  moved into the wave's shared `webidl.js` in its consolidation.
