---
title: Every widget hand-wires its own hover/pressed/disabled variants
description: Done 2026-12-28 - createPress reported raw states, so every control repeated the same rules (no hover for touch, nothing while disabled, a ring only under the focusRing policy). The states now carry those rules, and a new focusVisible is the one to draw a ring by. Beside it, core has requestBack(), and the focus navigation has a cancel action on the pad's east button.
created: 2026-07-26
completed: 2026-12-28
---

# Every widget hand-wires its own hover/pressed/disabled variants

The item asked for a helper that selects a prop bundle from the state. What the
controls really repeated was not the selection but the rules in front of it:
`hovered && !disabled && policy.interaction !== "touch"`, and
`focused && policy.focusRing`. An app's own `Pressable` had to know them too.

## What was done

`createPress` and the `Pressable` render prop report the states to draw:

| State | Rule |
|---|---|
| `pressed` | false while disabled |
| `hovered` | false while disabled, for a finger, and under the touch interaction policy |
| `focused` | the plain fact, for behaviour |
| `focusVisible` | focused, under the `focusRing` policy (CSS `:focus-visible`) |

The controls built on `createPress` dropped their own copies of the rules. The
slider and the text fields are not presses and keep the ring rule themselves, and
a `Card` that lifts leaves out a finger as well. Which color or fill
belongs to a state stays a line in each control: they differ there, and a
selecting helper would only move the `switch`. The prop writes stay per element,
see [what "something like stylesheets" already means](../notes/style-reuse-without-stylesheets.md).

Rejected: a second set of states beside the raw ones (`press.visible.hovered`).
It leaves two ways to say one thing, and the raw one is the wrong one to draw.

## The pad's east button

Built in the same change. A pad's east button did nothing in a menu or a dialog.

- Core has `requestBack()`: it runs the `onBack` stack without the platform's
  default action, as an unconsumed Escape does, and returns whether a handler
  took it.
- `uiActions` has a `cancel` button action, `uiBindings` binds the east button to
  it, and `createFocusNav` runs `requestBack()` on it. The keyboard has no
  binding, since Escape is a back already.
- An app takes it off with `nav.input.disable("cancel")`, or binds another
  button. `unbind` works on the identity of a source, and its doc says so now.
- On Android, SDL maps the Back key of a TV remote to "b", since a remote has no B
  button. The same key is ore's back trigger, so one press went back twice: seen on
  a TV. ore corrects the mapping to "back" when the pad connects, and there one
  press is one back.

Split from the stylesheet question when okf was restructured; the other half is
[scoped-text-defaults](scoped-text-defaults.md).
