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
  `flux:p2p`, `flux:net`, `flux:mdns`, `flux:process`, `flux:tty`, `flux:path`, `flux:wasm`,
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

## `Intl` is not provided

Flux ships no ECMA-402 locale data, so there is no `Intl` global
(`typeof Intl === "undefined"`). Without it, as ECMA-262 allows,
`toLocaleString`, `toLocaleDateString`, `toLocaleTimeString`,
`localeCompare`, `toLocaleLowerCase` and `toLocaleUpperCase` leave their
`locales` and `options` arguments unused, and their output does not follow
the device's locale either: it is the same on every device.
TypeScript's own `lib: ["ESNext"]` still declares `Intl`, so a type check
accepts code that throws a `ReferenceError` at run time. An app that needs
`Intl` bundles a polyfill (the FormatJS `@formatjs/intl-*` packages, for
one) and loads it before the code that uses it.

## License

MIT. Copyright (c) 2026 Antoine van Wel.