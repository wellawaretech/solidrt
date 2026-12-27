---
title: SegmentedControl warns STRICT_READ_UNTRACKED per option
description: "Mounting a SegmentedControl logged Solid's STRICT_READ_UNTRACKED warning once per option; the read was in the segment's ref callback (the For index, later a store-backed option's value), and Select's option row had the same read. Both now read no reactive value there, pinned by app tests."
created: 2026-09-23
completed: 2026-12-23
---

# SegmentedControl warns STRICT_READ_UNTRACKED per option

Open the player's settings screen with a dev client and `/logs` gains three
entries of

```
[STRICT_READ_UNTRACKED] Reactive value read directly in <For> will not update.
Move it into a tracking scope (JSX, a memo, or an effect's compute function).
```

one per theme-mode option. Seen 2026-09-23 on the player before and after
its routing migration, so it is the component's, not the app's. When the
settings screen is the first screen (a launch link or a reload re-entry
at `/settings`) the batch appears twice: once at mount and once more
right after the runtime's input-devices fact arrives, so the option rows
are created again then.

`packages/components/src/segmented-control.tsx` renders the options with a
`For` whose callback sets up a `createPress` per option and reads the
controlled value through `value()` (`props.value`, else the internal
signal). A read of `props.value` at the callback's top runs in the item's
owner, not a tracking scope, which is exactly what the diagnostic says. If
that read feeds the selected look, the look would not follow a value
change; the control does visibly update today, so the read may be a
duplicate of a tracked one in the JSX below, in which case only the warning
is wrong.

Done: no warning on mount, and a check that the selected segment still
follows a controlled `value` change and a keyboard cycle.

## Outcome

The segments are keyed by the option object, so the control reads `options`
through one memo: an inline array builds new objects on every read.

The read was not at the top of the `For` callback but in the segment's
`ref` callback, which Solid's dev build also runs as a strict-read scope.
It first read the `For` index (`segs[i()]`), a read that would also go
stale on a reorder; keying the segment nodes by option value removed that,
but a store-backed `options` array still warned there, because the
option's `value` is a store field, and the key would go stale when that
field changed. The segment nodes are now keyed by the option object, the
`For` row's identity, so the ref reads no reactive value and the key is
fixed for the row's life. The selected look never depended on the read:
it is the tracked `value() === opt.value` in the label's JSX.

The same read was in Select's option row: its ref notes the row that is
selected as the list opens, a deliberate snapshot, and read the option's
`value` outside the `untrack` that covered the selected value. The whole
comparison is untracked now. Radio, NavShell and ContextMenu read no
reactive value in a row's ref or at a callback's top; a probe over
store-backed rows showed no warning from them.

Tests: `packages/components/tests/segmented-control.test.tsx` (no
warning on mount over plain and store-backed options; the selected
segment follows a controlled value; Tab, Tab, Enter selects the second
segment) and a case in `packages/components/tests/select.test.tsx` (a
store-backed list opens with the selected option in view and warns
nothing). Each warning case fails without its fix.
