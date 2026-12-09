---
title: Color math is unreachable headless
description: parseColor/mixColors/brightness live only on flux:rendertree (gui feature), so site tooling, tests and theme builders cannot call them. Plan - a headless flux:color module over forge::color (CSS grammar, mix, brightness, packed and hex forms), oklab conversions on anvil's Color so alloy's transitions share them; @solidrt/core/color becomes the headless entry, flux:rendertree drops the three exports, and the components preset derives textMuted with live mixes again.
created: 2026-08-19
---

# Color math is unreachable headless

`@solidrt/core/color` (parseColor, mixColors, brightness) forwards to
`flux:rendertree`, which only exists in gui builds of flux. Any headless
consumer - the website token build (`website/src/build.ts` runs on the plain
flux binary), flux-binary tests, a theme-building script - throws at import
resolution. The Rust implementation (`alloy/src/color.rs`: CSS grammar via
csscolorparser, oklab mix, YIQ brightness) has no GUI dependency; only its
binding placement does.

Workaround in place: `packages/components/src/theme.ts` holds `textMuted` as
literals (`["#606366", "#939aa4"]`) so the theme module stays importable
headless. Since b320ba6e they are tuned against WCAG on `surfaceAlt`, not
the old `mixColors(text, background, 0.4)`, but both still sit on the oklab
line between `text` and `background`: light at t = 0.326 (`#606367`), dark at
t = 0.164 (`#929aa4`), each within one code value of the literal. So they can
be live mixes with tuned ratios, and edits to `text` or `background` carry
through.

Non-goal: a JS reimplementation. One owner for the CSS grammar and the
perceptual math is the point (okf/done/css-colors-in-rust.md reasoning);
duplicating oklab in TS reintroduces the drift the Rust move removed.

## Plan

### Decision

The color functions move to a new headless module `flux:color`, marshalled
from a new `forge::color` (the CSS grammar and the app-facing color math).
The oklab conversions move to anvil, onto the `Color` type they convert, so
alloy's transitions and forge's mix share one implementation. The app-facing
API of `@solidrt/core` does not change; `@solidrt/core/color` becomes the
documented headless entry.

Why this split: alloy's transitions need the oklab conversions every frame,
alloy does not depend on forge (okf/design/platform-layering.md), and headless
flux does not link alloy. The one crate both sides can reach is anvil, which
already owns `Color`. The CSS string grammar is an app value format, not
renderer vocabulary, so it goes to forge (rule 3, "same code on every
platform"), where `flux:svg` already lives. Prior art agrees that color math
sits with the color value, not behind the renderer: Godot's `Color`
(`html`, `lerp`, `get_luminance`) is core math usable on a headless server,
Three's `Color` (`setStyle`, `lerp`) runs in Node with no renderer, Flutter's
`Color.lerp`/`computeLuminance` run in widget tests with no window.

### API

`flux:color` (new, every flux build, no cargo feature, no capability):

```ts
declare module "flux:color" {
  // CSS color (hex, rgb()/rgba(), hsl()/hsla(), hwb(), named) to packed
  // 0xRRGGBBAA. Throws `Invalid color "<s>"`.
  export function parseColor(color: string): number
  // Oklab mix; t is the fraction of b (0 = a, 1 = b). Returns #rrggbb, or
  // #rrggbbaa when the result is translucent. Throws on an invalid color.
  export function mixColors(a: string, b: string, t: number): string
  // YIQ-weighted perceived brightness, 0 (black) to 1 (white).
  export function brightness(color: string): number
}
```

Same names, signatures, results and errors as the `flux:rendertree` exports
today; `t` keeps its current contract (outside 0..1 extrapolates in oklab and
clamps per channel), now written down in the doc comment.

- `flux:rendertree`: `parseColor`, `mixColors` and `brightness` are removed,
  no alias. Breaking only for code that imports `flux:rendertree` directly;
  in the repo `packages/core/src/color.ts` is the only caller.
- `@solidrt/core` and `@solidrt/core/color`: unchanged names and signatures
  (`parseColor`, `mixColors`, `withAlpha`, `brightness`,
  `createLinearGradient`, `createRadialGradient`, `isGradient`). Additive:
  `@solidrt/core/color` now loads on the plain flux binary, and that is a
  documented contract (the root `@solidrt/core` still needs the GUI runtime).
- Knob and observable: none. These are pure functions with no runtime
  policy, so the API design rule has nothing to apply to.

Rust:

- `anvil::Color::to_oklab(self) -> [f32; 4]` and
  `Color::from_oklab(lanes: [f32; 4]) -> Color` (lanes `[L, a, b, alpha]`,
  gamut-clamped on the way back), in `anvil/src/vocab.rs` with the private
  sRGB transfer helpers. anvil still depends on nothing of ours.
- `forge::color`: `parse_css(&str) -> Result<Color, String>`,
  `mix(Color, Color, f32) -> Color`, `brightness(Color) -> f32`,
  `to_packed(Color) -> u32`, `from_packed(u32) -> Color`,
  `to_hex(Color) -> String`. The packing and hex formatting now in the flux
  plugin (`color_to_packed`, the `format!` in `mix_colors`,
  `properties::packed_to_color`) move here: plugins stay thin.

### Breaking vs additive

- Breaking: the three `flux:rendertree` exports go (internal surface).
- Visible change: the default preset's `textMuted` moves one code value in
  one channel (`#606366` to `#606367`, `#939aa4` to `#929aa4`); contrast
  on `surfaceAlt` moves by about 0.01 (light 5.18:1, dark 5.35:1), so the
  comment's 5.2:1 and 5.4:1 still hold. The website `tokens.css` regenerates.
- Additive: headless reach of `@solidrt/core/color` and `flux:color`.

Migration: an app importing from `@solidrt/core` changes nothing. A script
importing `flux:rendertree` for color imports `flux:color` instead. A
headless script imports from `@solidrt/core/color`, never the root.

### Steps

1. anvil: add `Color::to_oklab`/`from_oklab` to `anvil/src/vocab.rs` (body
   from `alloy/src/color.rs`). Test the round trip and the gamut clamp in a
   new `anvil/src/tests/color.rs` (wired in `anvil/src/tests/mod.rs`).
2. forge: `forge/src/color.rs` with the functions above; `pub mod color` in
   `forge/src/lib.rs`. `forge/Cargo.toml`: add `anvil = { workspace = true }`
   and move the `csscolorparser = "=0.9.2"` entry with its comment from
   `alloy/Cargo.toml`. Move the parse, mix and brightness tests from
   `alloy/src/tests/color.rs` to `forge/src/tests/color.rs`, plus packed and
   hex round trips (opaque gives `#rrggbb`, translucent `#rrggbbaa`).
3. alloy: delete `src/color.rs`, `pub mod color` in `src/lib.rs` and
   `src/tests/color.rs`; `src/rendertree/transitions.rs` calls
   `Color::to_oklab`/`from_oklab`; drop csscolorparser from `Cargo.toml`.
4. flux: `flux/src/forge_plugins/color.rs` (`ColorModule`, three closures
   that map the error string to a JS exception and return the packed value
   as f64, as today); `pub mod color` in `forge_plugins/mod.rs`; register
   `flux:color` beside `flux:svg` in `flux/src/plugins/mod.rs`. In
   `alloy_plugins/tree.rs` remove the three declares and exports,
   `parse_color`, `mix_colors`, `brightness` and `color_to_packed`, and call
   `forge::color` in the transition intercept (line ~455). In
   `alloy_plugins/properties/mod.rs`, `decode_color` calls
   `forge::color::parse_css` and `from_packed`; `packed_to_color` goes.
5. flux-types: new `packages/flux-types/modules/color.d.ts`, referenced from
   `packages/flux-types/index.d.ts`; remove the three declarations from
   `packages/flux-types/gui/rendertree.d.ts`.
6. core: `packages/core/src/color.ts` imports `flux:color`; its header
   comment says the module is headless-safe.
7. components: `packages/components/src/theme.ts` imports `mixColors` from
   `@solidrt/core/color` (not the root). Hoist the preset's `text` and
   `background` pairs into `TEXT` and `BACKGROUND`, add
   `MUTED_MIX = [0.326, 0.164]` (named, commented: the share of the
   background per scheme, tuned to stay above 5:1 on `surfaceAlt`), and set
   `textMuted` to the two live mixes. Replace the "Precomputed" comment with
   the tuning reason (its WCAG numbers stay true at one decimal).
8. Docs: `docs/runtime/index.md` module table gets a `flux:color` row (STE:
   "Parse and mix CSS colors."); `packages/core/agents/painting.md` names
   `@solidrt/core/color` as the import for a script on the plain flux binary;
   `okf/design/platform-layering.md` crate list: forge also depends on anvil,
   for the `Color` vocabulary only. CHANGELOG: API (`flux:color`), Breaking
   (`flux:rendertree` color exports), Features (headless color entry).

### Tests

- `cargo test -p anvil`, `cargo test -p forge` (the moved and new unit
  tests), `cargo test -p alloy` (transitions still interpolate in oklab),
  `cargo test -p flux --lib --features gui` (`tests/properties.rs`
  `colors_and_gradients`).
- `flux/tests/color.test.ts` (runs on the plain flux binary): parse, mix and
  brightness results, the `Invalid color` throw, the hex forms.
- `packages/core/tests/color.test.ts` (plain `.ts`, no `@solidrt/test`, so
  it runs on the flux binary): imports `@solidrt/core/color`, checks
  `withAlpha` and a gradient's packed stops. It fails today, which is the
  witness for the headless contract.
- `bun run sol check`; the website build (`tokens.css` holds the two new
  muted tones).

### Rejected

- Pure TS in `@solidrt/core/color`: a second CSS grammar and a second oklab
  beside the Rust ones the color prop and the transitions use; a string
  `parseColor` accepts but the prop refuses is exactly the drift
  okf/done/css-colors-in-rust.md removed.
- All color code in forge, alloy depending on forge: alloy would build
  tokio, sqlite, image and usvg for a 30-line conversion, against the
  layering doc's "alloy does not depend on forge".
- forge owns everything, alloy keeps its own oklab for transitions: two
  owners of the same constants.
- All color code (grammar too) in anvil, flux linking anvil directly: the
  renderer contract would learn CSS strings, and the binding would have no
  plugin layer (layers are named for the crate they marshal).
- Color math in ore: every crate reaches ore, but ore is the OS layer
  (placement rule 1), and color math touches no OS.
- `flux:rendertree` resolving to a color-only module when gui is off: one
  module name with two shapes per build, and the gui build still hides pure
  math behind the scene module.
- A new leaf crate for color: a sixth crate for under 200 lines.

### Open question

- The new crate edge forge -> anvil (forge gains glow, euclid and lyon in
  its build graph; no native code, nothing linked at run time it does not
  call). Recommended. The alternative is a small leaf crate that anvil,
  forge and alloy all depend on.
