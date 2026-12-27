---
title: TextInput - a mode for a password, which hides the text
description: TextInput draws every value in clear text, and the password hint changes the keyboard only, so an app that asks for a password makes the text transparent and the user sees no sign of what they type; add a mode that draws one dot for each character, with copy and cut off, on the same buffer and caret.
created: 2026-12-27
---

# TextInput - a mode for a password, which hides the text

## Symptom

`TextInput` of `@solidrt/components` draws its value in clear text. The hint
`hints={{ type: "password" }}` tells the platform's keyboard what the field is
for. It does not change what the field draws.

`examples/ssh/src/connect-form.tsx` works around it with
`style={{ color: "transparent" }}`. The user then sees no dots, and the
example says so under the field. Whoever starts from the example copies the
workaround. The text can still be selected and copied.

## What is needed

- The field draws one dot for each character that the user sees as one
  (a grapheme). The caret, the selection and a tap work on the dots.
- Copy and cut do nothing. Paste works.
- The value does not show in clear text in the render tree or in a snapshot.
- The mode sets the password hint, so the keyboard does not learn the word.
- The app can show the text for a moment, for a button with an eye.

## Open

- The name and shape. Prior art: `type="password"` on the web,
  `secureTextEntry` in React Native, `obscureText` in Flutter. The hint
  `type: "password"` exists already: one way to say it, not two.
- Whether the last character shows for a moment on a phone, as the platforms
  do.

## Done looks like

- `examples/ssh` uses the mode and drops the workaround and its text.
- Tests: the dots for a value with emoji, the caret after a tap, copy and cut
  that leave the clipboard as it was, no clear text in the tree, and the
  switch between hidden and shown with the caret in place.
- The docs of `TextInput` and the components' AGENTS file name the mode.
