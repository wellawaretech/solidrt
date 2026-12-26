---
title: title and fullscreen of a window refuse null
description: Almost every prop goes back to its default when it is written undefined or null, except the window's title and fullscreen (and a path's d, which has no default); they throw and the error window replaces the app.
created: 2026-12-26
---

# title and fullscreen of a window refuse null

`<window title={undefined}>` throws "title must be a string, got null", and
`fullscreen={undefined}` throws in the same way
(`flux/src/alloy_plugins/properties/window.rs`). The other props with a
default take `null` as "back to the default", so a prop can come from a value
that is not always there.

`fullscreen` goes back to `false`. `title` goes back to what the host set
before the app rendered: the app's display name in the dev client, "SolidRT"
in the stock runtime. The window has to keep that host title to return to it.

Done looks like: both take `null`, a test covers each, and the exception
leaves the "Clear a prop" section of `packages/core/docs/elements.md`.
