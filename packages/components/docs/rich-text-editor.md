# RichTextEditor

Edits a rich text `Document` (styled runs, paragraph attributes) in the same field as `TextInput`: always multiline, same caret, keys, wrapping, scrolling and sizing, and the same font fields on `layout` (the base font the document's runs style from). Controlled via `value`/`onInput`, or uncontrolled via `defaultValue` (start from `plainDocument("")`). `capitalize` and `autocorrect` set the keyboard, as on `TextInput`. Formatting is driven through `editorRef`, which hands you the document buffer - the component ships no toolbar; the app renders its own controls. What is typed shows at once, also while the rest of the app waits for asynchronous work that the edit started (a search, a query that runs again).

```jsx
import { RichTextEditor, plainDocument } from "@solidrt/components"

function Notes() {
  let editor
  return (
    <>
      <Button onPress={() => editor.format({ bold: editor.attributes().bold ? null : true })}>B</Button>
      <RichTextEditor
        defaultValue={plainDocument("Start typing...")}
        editorRef={(e) => (editor = e)}
        layout={{ width: 320 }}
        maxRows={10}
      />
    </>
  )
}
```

Drawn attributes - inline: `bold`, `italic`, `underline`, `code` (mono), `color` (a color string), `link` (a URL string: primary color, underlined); block: `heading: 1 | 2 | 3`, `list: "bullet" | "ordered"`, `indent: 1..8`. Other attributes are carried in the document and ignored by the drawing; font-affecting ones feed the text geometry too, so caret and wrap follow the drawn glyphs. Inline atoms (U+FFFC) render as their placeholder character for now.

A paragraph with `list` is a list item: it shows a bullet or a number, and its text starts one step (2 em) to the right. Each `indent` level adds a step, also to a paragraph that is not in a list. Numbers count per level and show as 1, a, i by level. A bullet item does not interrupt the numbers of its level; a paragraph outside a list restarts them. The marker is not part of the text: the caret, the selection and a copy skip it. A list gets a wider indent when a number needs the room.

| Key, while the user edits | Result |
| --- | --- |
| Enter in an empty item | The paragraph leaves the list. |
| Backspace at the start of a paragraph | One `indent` level less, then out of the list, then the paragraph joins the one above. |
| Tab, Shift+Tab with a list item in the selection | One level more or less for every selected paragraph. With no level to take back, Shift+Tab moves the focus. |

Set `tabIndents={false}` to leave Tab to the focus navigation. A keyboard user then leaves a list with Tab; Escape always leaves the field.

A toolbar uses the document buffer. The keys above are the editor's own: a call on the buffer does only what it says.

```jsx
let toggle = (list) => editor.formatBlock({ list: editor.blockAttributes().list === list ? null : list })

<Button onPress={() => toggle("ordered")}>Numbers</Button>
<Button onPress={() => editor.formatBlock(indentBy(1))}>In</Button>
```

There are no check lists, no start number and no right-to-left lists. Typing "- " does not start a list.
