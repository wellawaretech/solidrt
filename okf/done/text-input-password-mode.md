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

## Decided

| Point | Decision |
|---|---|
| Name | `type` is a prop of `TextInput`: `"text"`, `"name"`, `"email"`, `"username"`, `"password"`, `"number"`, `"pin"`. Agreed by the maintainer, 2026-12-27. |
| Hidden types | `password` and `pin` draw dots. Copy and cut do nothing while the text is hidden. |
| Show the text | `revealed` draws the text and permits copy and cut. The keyboard still gets the hidden type, so it does not learn the word. Agreed, 2026-12-27. |

Rejected: `hints={{ type: "password" }}` as the switch (a hint is advice to the
keyboard, it does not decide what the field draws), and `type="text"` to show
the text, as on the web (the next text session then treats the password as
normal text).

## Plan

### Surface

| Change | Shape |
|---|---|
| `TextInput` | `type?: TextInputType`, `revealed?: boolean`, `endContent?: Element` |
| `TextInput` and `RichTextEditor` | `capitalize` and `autocorrect` are props, and `hints` goes away. With `type` and `multiline` out of it, it was a level around two settings. |
| `textInputHints` of a core `<view>` | No change |
| Input of core's `createTextEditorLayout` | `mask?: string`, one character, drawn for each grapheme |
| Core's `EditorLine` | `text: string`, what the line draws |

### Mechanism

The hardest requirement is that a tap, the caret and the selection work on the
dots while the buffer edits the value. The mask goes into
`createTextEditorLayout`:

1. Prepare the value with `carets`. The caret stops and the unit ends are the
   grapheme boundaries. A line break is one grapheme, so it is also a dot.
2. Prepare one dot for each grapheme, in the font of the field.
3. Write the offsets of the value into the `start`, `end` and `carets.offset`
   columns of the prepared dots. The x positions stay those of the dots.

All the code after that step (`step`, `offsetAtX`, `selectionRects`, the
scroll) then works without a change, and each offset it gives is an offset
into the value. The buffer does not know of the mask. The caret and the
selection keep their place when `revealed` changes.

A probe of `prepareText` on the dev client confirmed step 1: one stop for each
grapheme in "office" (ligatures), a family emoji, a flag, a skin tone, a
combining accent, Hangul and Devanagari.

`renderLine` draws `line().text` and not a slice of the value. The dot is
U+2022, which the three bundled fonts have.

Prior art: Flutter's `obscuringCharacter` replaces the text before layout, but
one dot for each UTF-16 unit. Here it is one for each grapheme.

### Behavior

- Copy and cut of a range in a hidden field: the field consumes the key. The
  clipboard and the value stay as they were.
- `autocorrect` is off by default for `email`, `username`, `password` and
  `pin`. SDL leaves it on. The `autocorrect` prop overrides it.
- `multiline` with `password` or `pin` throws a `TypeError`.
- The last character that the user types does not show for a moment. It would
  put clear text in the render tree.
- `endContent` (the name that `Item` uses) sits at the end of the field, in the
  field's node. A press on it changes no focus and does not show or close the
  keyboard. Core starts the text session of a focused field after the handlers
  of the press, so this needs `preventDefault()` on a pointer down, as on the
  web. The review found that; a formatting button outside a field can use it
  too.
- The field ignores keys that bubble from a control in `endContent`. It looks at
  the target of the key and not at the focus, because the handler of that
  control can move the focus back to the field.
- The arrow keys bubble while the field has focus but no text session. The
  caret does not show then, and a TV remote needs the keys to get to the
  button. They stay with the field while the user edits.
- `maxLength` cuts between graphemes. It cut an emoji in half before, and the
  text engine throws on half of a surrogate pair.

### The keyboard of a field that takes over a session

The device run found that a password field kept the settings of the field
before it: when the keyboard already showed, a tap on the password field left
autocorrect, capitals and learning on. SDL passes the settings on only when it
shows the keyboard, except on iOS. `ore` now does it (`Window::start_text_input`):

- On Android it sets the type through SDL's own `showTextInput` and then calls
  `restartInput` (`SolidRTActivity.restartTextInput`). SDL gets the same
  `InputType` number for the first show.
- On a desktop it stops the session before it starts the next one, unless a
  screen keyboard shows (Steam's opens and closes on its own time).
- With `autocorrect` off, Android also gets the flag for no suggestions, which
  SDL does not set. It is a request: the keyboard of the test tablet still
  suggests words for a user name, but no longer replaces them. For a password
  it suggests nothing.

A blur and a focus in one step (`setFocus(null)`, `setFocus(next)`) ended with no
focus and no keyboard: the hide of the first session arrived later and core
blurred the new field on it. Core now stops the session at the end of the step,
unless another one started.

Rejected: a stop and a start on Android. SDL hides and shows the keyboard on
another thread, so the start sees the old keyboard and does nothing.

### Steps

1. Core: `mask` and `EditorLine.text`, with tests.
2. Components: `type`, `revealed`, `endContent`, the keys, `capitalize` and
   `autocorrect` in place of `hints`, with tests.
3. `examples/ssh`: `type` on its fields, a Show/Hide button, no workaround.
   `apps/console` and `apps/player`: the props in place of `hints`.
4. Docs: `text-input.md`, `rich-text-editor.md`, and the generated README and
   AGENTS file of the components.

No new dependency. The unmasked path gets one string slice for each line.

### Measured

- Typing 300 characters into a multiline field of 3500 characters, release
  client: 2.2 s before and 2.2 s after, three runs each.
- Android tablet, by the input type that the system reports: `0x3c001` for
  plain text, `0xa0081` for a password (no capitals, no correction, no
  suggestions), `0xa0001` for a user name, `0x12` for a pin, on each move between fields with the keyboard up. The keyboard gives no
  suggestions for the password, and stays up on a press of the button in
  `endContent`.
- A blur and a focus in one step moves the keyboard to the new field. The user
  can still close the keyboard, and a tap outside still blurs.
- Not checked: the iOS keyboard, other Android keyboards, and an input method on
  a desktop.

## Done looks like

- `examples/ssh` uses the mode and drops the workaround and its text.
- Tests: the dots for a value with emoji, the caret after a tap, copy and cut
  that leave the clipboard as it was, no clear text in the tree, and the
  switch between hidden and shown with the caret in place. Also: the keyboard
  session stays on a press of `endContent`, and Enter on a control in it does
  not submit.
- The docs of `TextInput` and the components' AGENTS file name the mode.
