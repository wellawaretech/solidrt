# TextInput

Text input, single-line by default; `multiline` wraps at the field's width and edits across lines (Enter inserts a newline, Up/Down move by line; grows with content up to `maxRows` unless its layout sizes the box, and scrolls to the caret). Controlled via `value`/`onInput`, or uncontrolled via `defaultValue`; `onSubmit` fires on Enter (single-line only), `onCancel` on Escape or the platform's back, each followed by the blur. Also `placeholder`, `maxLength`, `autoFocus`, `disabled`, `onFocus`/`onBlur`, `type` for what the field is for (`"email"`, `"number"`, `"password"`, ...), `capitalize` and `autocorrect` for the keyboard (a field for a host name or a command wants `capitalize="none" autocorrect={false}`), and `endContent` for a button at the end of the field. What is typed shows at once, also while the rest of the app waits for asynchronous work that the edit started (a search, a query that runs again). The font fields of `layout` (`fontSize`, `fontFamily`, `lineHeight`, `fontStyle`, `fontWeight`) shape the text as on `Text`, with the rows, caret and scrolling following.

```jsx
import { TextInput } from "@solidrt/components"
import { createSignal } from "@solidjs/signals"

function NameField() {
  let [name, setName] = createSignal("")
  return (
    <TextInput
      value={name()}
      onInput={setName}
      onSubmit={(v) => console.log("submitted", v)}
      placeholder="Your name"
      layout={{ width: 240 }}
    />
  )
}
```

`type` picks the platform's keyboard. It also turns `autocorrect` off for `"email"`, `"username"`, `"password"` and `"pin"`; set the prop to turn it on again. Off asks the keyboard for no corrections and no suggestions; some keyboards still suggest words, but not for a password. The keyboard reads `type`, `capitalize` and `autocorrect` when the user starts to edit.

`"password"` and `"pin"` hide the text. The field draws one dot for each character that the user sees as one, so an emoji is one dot. Copy and cut do nothing, and paste works. The dots are also what the render tree and a snapshot show. `revealed` shows the text and permits copy and cut, while the keyboard still treats the field as a password. These two types are single-line: with `multiline` they throw a `TypeError`.

```jsx
function PasswordField() {
  let [password, setPassword] = createSignal("")
  let [revealed, setRevealed] = createSignal(false)
  return (
    <TextInput
      type="password"
      revealed={revealed()}
      value={password()}
      onInput={setPassword}
      endContent={
        <Pressable onPress={() => setRevealed((shown) => !shown)}>
          <Text color="primary">{revealed() ? "Hide" : "Show"}</Text>
        </Pressable>
      }
    />
  )
}
```

`endContent` sits inside the border, at the end of the field (at the last row of a multiline one). A press on it changes no focus: a field keeps the focus and the keyboard that it has, and this field does not get them. It works on a `disabled` field too. The field ignores the keys of a focused control in it, so Enter on a button there does not submit. A string or a number, for a unit, renders as muted text, and a press on it is a press on the field.

`style` overrides the themed colors, border, and radius (`borderWidth: 0` draws no border at all, and no focus ring). The mouse cursor is the I-beam over the field. `autoFocus` focuses on mount (the on-screen keyboard still waits for a tap). A tap anywhere outside the field blurs it, except on the `endContent` of another field.

Leaving the field: Enter submits (`onSubmit` with the value, then the blur); Escape, the platform's back (the Android button, a pad's back button) and the `cancel` action of `createFocusNav` (a pad's east button) cancel (`onCancel`, then the blur). `onCancel` only reports: the value stays as it is, and reverting it is the app's call. `onBlur` runs after either, and on a tap outside.

Keys the focused field keeps for itself, which never reach a parent `onKeyDown` or the window's shortcuts: Backspace, Delete, Left and Right, Home and End, Enter (and a remote's center key), Escape, Ctrl/Cmd+A and Ctrl/Cmd+V, Ctrl/Cmd+C and Ctrl/Cmd+X when text is selected, and every printable key while typing. A multiline field also keeps Up and Down. A field that has focus but is not being edited (a TV remote moved to it, and no keyboard is up) lets the arrow keys go on, so the remote can move to the next control. Everything else bubbles on (Tab, Up and Down in a single-line field, PageUp, function keys, Ctrl+S, ...), so a chat field that wants Up for its history wraps the field in a `View` with an `onKeyDown`.

A multiline field sizes like a flex item. Unconstrained, it grows with its content, up to `maxRows` rows and then scrolls. Sized by its layout it is a fixed box that scrolls to the caret: an explicit `height`, or `flexGrow: 1` in a parent with a height (the field fills what is left and scrolls once the text outgrows it), or a parent too small for the content (the field shrinks to fit rather than overflowing).

```jsx
<View layout={{ flexDirection: "column", height: 400 }}>
  <Text>Notes</Text>
  <TextInput multiline layout={{ flexGrow: 1, fontSize: 18 }} />
</View>
```
