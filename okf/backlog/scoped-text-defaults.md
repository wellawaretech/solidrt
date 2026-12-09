---
title: Nothing can set a default text style for a subtree
description: Every <text> carries its own props because the rendertree is flat per-element writes with no cascade, so a raw <text> comes out unstyled; planned as an additive core <TextDefaults> provider (a Solid context, lexical scope) whose values the renderer writes as ordinary per-element props on each <text>/<d-text> that does not set them itself, with no rendertree change.
created: 2026-07-26
---

# Nothing can set a default text style for a subtree

What it looks like when you hit it: you set your app's text color in the theme,
drop to a raw `<text>` for one label, and it comes out unstyled. Or you pull in
a component from somewhere else and it cannot pick up the app's text style at
all.

`@solidrt/components` works around it by routing every `Text` through the theme
store, which is exactly why the raw element diverges.

Two shapes worth weighing:

- **A context-provided default for a fixed, small set of text properties**, read
  by `<text>` at build time. Opt-in, JS-side, no rendertree change.
- **Real inherited properties in the rendertree.** Expensive: inheritance has to
  resolve somewhere, and the flat property-write model plus repaint boundaries
  are exactly what makes updates cheap. This is the option that looks most like
  CSS and fits us least.

Whatever lands must stay per-element property writes - see
[what "something like stylesheets" already means](../notes/style-reuse-without-stylesheets.md)
for the constraint and for what already works today. Split from that item when
okf was restructured; the other half is
[state-variant-selection](state-variant-selection.md).

Not to be confused with the intra-paragraph cascade in
[text-inline-spans](../done/text-inline-spans.md), which resolves span overrides in
Rust at shape time and does not inherit across the tree.

## Plan

Decision: the JS-side context. Inheritance resolves in `@solidrt/core`, at
the renderer, and reaches Rust as the same per-element property writes an
explicit prop makes. No alloy, flux or flux-types change. This is Flutter's
split: `DefaultTextStyle` is an inherited widget one layer above the render
object, and `RenderParagraph` only ever holds a fully resolved style.

### API (additive)

```tsx
import { TextDefaults, textDefaults } from "@solidrt/core"

<TextDefaults color="#e8e8ea" fontFamily="sans" fontSize={15}>
  <text>picks up all three</text>
  <text color="tomato">explicit color wins, size and family still apply</text>
  <TextDefaults fontSize={12} color={null}>
    <text>12px, sans, engine default color</text>
  </TextDefaults>
</TextDefaults>
```

- `TextDefaults(props: TextDefaultsProps)`: a component in
  `packages/core/src/text-defaults.tsx`. `TextDefaultsProps` is
  `{ [K in TextDefaultKey]?: TextProps[K] | null } & { children?: Children }`.
- `TextDefaultKey`, the fixed set: `color`, `fontFamily`, `fontSize`,
  `fontWeight`, `fontStyle`, `fontStretch`, `letterSpacing`, `lineHeight`.
  These are the run props (`TextRunProps`) minus the decoration, plus the
  paint color, so a gradient works too. Paragraph props (`textAlign`,
  `maxLines`, `textOverflow`, wrap) and the decoration stay per element.
- Per key: `undefined` takes the enclosing `<TextDefaults>`' value; `null`
  clears it, so that subtree gets the engine default for it (the per-subtree
  opt-out). Nested providers merge per key; the nearest wins.
- Applies to `<text>` and `<d-text>` built under the provider. Not to
  `<span>`: a span already inherits from its `<text>` in Rust, and a
  written override would break that cascade.
- Explicit always wins: a key the element sets to a non-null value is the
  element's. A write of `null`/`undefined` (a conditional prop, a spread
  that drops a key) hands the key back to the default.
- Knob: the provider itself. With no `<TextDefaults>` in scope nothing
  changes, so there is no hidden policy. Opt-outs: an explicit prop per
  element, `null` per key per subtree.
- Observable: `textDefaults(): Readonly<Partial<Record<TextDefaultKey, ...>>>`,
  the merged values in effect at the calling owner (reactive, `{}` with no
  provider or no owner). Spread it into `measureText`/`prepareText`/`warmText`
  options to measure in the inherited style; those calls do not read the
  context themselves. What the runtime did is also visible per node: the
  defaults are real property writes, so `/tree`, the inspector and
  `node.props` in `@solidrt/test` show them.
- Scope is lexical (the Solid owner tree), not the mount tree. A portaled
  popup keeps the defaults of where it was written, as React and Flutter
  context do, and unlike CSS, which inherits from the mount point. An element
  takes the defaults of the owner that evaluates its JSX. The trap is
  `children()` resolved in a component body above a `<TextDefaults>` that
  the same component returns: those children are built outside that
  provider. `Density` in components has the same trap today; document both
  together.

### Mechanism

- Context value, one per provider:
  `{ values: () => Merged, nodes: Set<ProxyNode> }`. `values` is a
  `createMemo` that merges the parent provider's `values()` with this
  provider's props per key. This follows the `Density` precedent
  (`packages/components/src/density.tsx`: the context holds an accessor).
- `renderer.ts` `createElement`: for `"text"`/`"d-text"` only, and only when
  `getOwner()` is set (dev `getContext` throws `NoOwnerError` without an
  owner, and core's `errorWindow` and element creation under
  `runWithOwner(null)` have none), read the context. With a scope: read
  `values()` under `untrack`. Without it, a `<Show>`/`<For>` callback that
  builds the text would subscribe to the theme and rebuild the subtree.
  Then write each default key that the static props do not set, add the
  node to `scope.nodes`, and store
  `node.defaults = { scope, explicit: Set<string> }` on the `ProxyNode`,
  seeded with the non-null static keys. No `Map` is involved, so a text
  outside any provider pays one context read at creation and nothing per
  write.
- `applyProp`: a new route `ROUTE_TEXT_DEFAULT` for the eight names (the
  route cache keeps it one `Map.get` per name). On a node with
  `node.defaults`, a non-null value adds the key to `explicit` and writes.
  A null value removes the key and writes the scope's current value, or
  null when it has none. On every other node the route falls through to
  `setTreeProperty` unchanged.
- One effect per provider, not per text. The compute phase is `values()`.
  The apply phase diffs against the previous merged value and, for each
  changed key, writes the new value (null for a removed key) to every node
  in `nodes` whose `explicit` lacks it. It skips its first run, because
  `createElement` already wrote the values. A theme switch then costs one
  FFI write per affected text per changed key. That is the same as the
  components' `Text` subscription today.
- The defaults write at creation precedes a dynamic explicit prop's first
  write (that write lands in its effect's apply phase). Both land before the
  first paint, and `transition_write` snaps every write to a node that is
  not yet entered (`alloy/src/rendertree/tree/transitions.rs`). So the
  extra write is invisible and never animates. Later default changes go
  through the normal property path, so `transition={{ color: ... }}` on a
  text animates a theme switch with no new machinery.
- `destroyNode`'s cleanup removes the node from `node.defaults.scope.nodes`.
  A moved node keeps its scope, because the scope is lexical.

### Rejected

- **Inheritance in the rendertree** (`Option` fields on `Text` resolved by
  an ancestor walk at shape time, or a text-style prop on `<view>`). Every
  write to an ancestor has to walk the subtree to damage each text, and
  every reparent has to re-resolve. Godot pays this with a
  `NOTIFICATION_THEME_CHANGED` walk, and Chrome pays it with a style recalc
  and inherited-property propagation. The model in this repo is "one
  signal read subscribes one native property", and this breaks it. Native
  transitions are per property write, so an inherited change would bypass
  them or need a second path. The scope would be the mount tree, so
  portaled overlays would lose the panel's style. It also adds a resolved
  versus own split to every text read path (`read.rs`, the inspector). It
  buys nothing the JS side cannot do with the same writes.
- **A default layer on `Text` in Rust** (JS writes the context into hidden
  `default*` props, and Rust resolves own over default over engine). This
  removes the JS `explicit` set, but it doubles the text property surface
  and still needs a transition path for the default slot. The `explicit`
  set is about ten lines.
- **One effect per text.** It is correct but costs one computation per
  text under a provider. The per-provider node set costs less memory and
  has the same writes.
- **Defaults through `@solidrt/components`' theme only.** This is the status
  quo. It is why a raw `<text>` diverges, and a third-party component
  cannot reach it.

### Steps

1. `packages/core/src/text-defaults.tsx` (new): the context (default
   `null`), `TextDefaults`, `textDefaults()`, `TEXT_DEFAULT_KEYS`. Export
   them from `packages/core/src/index.ts`. Add `TextDefaultKey` and
   `TextDefaultsProps` to `packages/core/src/types.d.ts`, and change the
   `TextRunProps` doc comment ("nothing inherits across the tree") to name
   `<TextDefaults>` as the one cross-tree default.
2. `packages/core/src/renderer.ts`: the `ProxyNode.defaults` field, the
   `createElement` hook, `ROUTE_TEXT_DEFAULT` in `routeFor`/`applyProp`,
   and the cleanup in `destroyNode`.
3. `packages/components/src/window.tsx`: wrap `{props.children}` in
   `<TextDefaults {...typeStyle("body")} color={theme.color.text}>`, so a
   raw `<text>` in a components app matches the theme (see open
   question 1).
4. Tests: `packages/core/tests/text-defaults.test.tsx`, read through
   `node.props`. Cover a plain inherit; explicit wins; a nested merge and
   `null` clearing; a provider value change that reaches unclaimed nodes
   and skips claimed ones; an explicit prop going to `undefined` that falls
   back; `<span>` left alone; `<d-text>` covered; a portal keeping the
   lexical defaults; no provider meaning no writes (the outline equals
   today's); a `<Show>` toggled by the theme signal that does not rebuild
   (count creations).
5. Docs: `packages/core/AGENTS.md` (the text section: the provider, the
   lexical-scope and `children()` trap, `textDefaults()` for measuring),
   `packages/core/agents/painting.md` (tier 1: set the text style once per
   subtree), `okf/notes/style-reuse-without-stylesheets.md` (point at the
   provider, not at a gap), and `docs/guides/coming-from-html.md` and
   `coming-from-react-native.md`. Those two guides get a short STE
   paragraph: "Text does not inherit from a view. Use `TextDefaults` to set
   a style for a subtree."
6. `bun run sol check`, then `bun run sol test` for core and components.

Size: about 150 lines of TS plus tests and docs. No Rust.

### Open questions for the maintainer

1. Should the components `Window` provide theme text defaults by default
   (step 3)? This changes how raw `<text>` looks inside existing
   components apps, from the engine's gray 20 px to the theme body style.
   That is the fix the item asks for, but it is a visible change.
   Recommendation: yes. The per-subtree opt-out is `null` per key.
2. Should the components `Text` read `textDefaults().color` when neither
   `color` nor `muted` is given, instead of always writing
   `theme.color.text`? Then a `<TextDefaults color={theme.color.onPrimary}>`
   on a filled surface recolors the components `Text` inside it as well.
   With step 3 in place, the default look stays the same. Recommendation:
   yes, for `color` only; the variant keeps size, weight and line height.
