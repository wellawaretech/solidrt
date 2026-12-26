---
title: Components drop input props that their types accept
description: View, Window, Image, ScrollView and Text extend core's InputProps but forward a hand-written list of them, so label, cursor, focusable and textInputHints typecheck and do nothing; one shared forward in the package fixes all of them, with a test that compares it to the type.
created: 2026-12-26
---

# Components drop input props that their types accept

`View`, `Window`, `Image`, `ScrollView`, `Text` and `Pressable`
(`packages/components/src/`) declare props that extend core's `InputProps`.
Each one forwards those props to its root `<view>` or `<window>` by a list
written by hand, and the lists are incomplete. A prop that is not in the
list passes the typecheck and has no effect, with no warning.

| Component | Accepted by the type, not forwarded |
|---|---|
| `View`, `Window`, `Image`, `Text` | `label`, `cursor`, `focusable`, `textInputHints` |
| `ScrollView` | the same, plus key and focus handlers |
| `Pressable` | `label`, `textInputHints` |

The one that bites first is `label`: a test names a control that has no text
with `find({ label })`, and a `<Switch>` or a `<View label="...">` cannot be
found. `pixelSnap`, from core's `NodeProps`, is dropped in the same way. The
example `examples/reading-list` wraps its Switch in core's
`<view label="...">` for this reason.

## Done looks like

- One helper in the package forwards every `InputProps` key, and each
  component uses it. No component has a list of its own.
- The controls (`Switch`, `Checkbox`, `Slider`, ...) accept `label`.
- A test mounts each component with every `InputProps` key and reads it back
  from the tree, so a key added to core fails the test until it is
  forwarded.
- The Switch of `examples/reading-list` takes its label itself, and guide
  "Build a small app" follows.

## Found next to it

`app.tap(find({ text: <placeholder> }))` on an empty `TextInput` fails with
"nothing takes a pointer": the placeholder's text box is about 1e9 points
wide, so its center is outside the window. The placeholder needs the width
of the field.
