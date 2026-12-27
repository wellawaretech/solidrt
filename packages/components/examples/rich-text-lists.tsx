// Lists in a RichTextEditor: bullets, numbers and three levels, with a small
// toolbar over the editor's document buffer. Click into the text to edit:
// Enter in an item adds an item and in an empty one ends the list, Tab and
// Shift+Tab change the level, Backspace at the start of an item takes it back
// a level and then out of the list. The buttons keep the field focused, so
// the selection stays while they are pressed.
import { render } from "@solidrt/core"
import {
  Window,
  View,
  Text,
  Button,
  RichTextEditor,
  indentBy,
  plainDocument,
  theme,
} from "@solidrt/components"
import type { Attributes, Document, DocumentBuffer } from "@solidrt/components"

const EDITOR_WIDTH = 440
const EDITOR_ROWS = 14

// A document is plain data: the text, and one set of block attributes per
// paragraph.
const PARAGRAPHS: [text: string, block: Attributes][] = [
  ["Weekend trip", { heading: 2 }],
  ["Pack", { list: "ordered" }],
  [
    "Rain jacket, in case the forecast is wrong again as it was last time",
    { list: "ordered", indent: 1 },
  ],
  ["Chargers", { list: "ordered", indent: 1 }],
  ["Phone", { list: "ordered", indent: 2 }],
  ["Camera", { list: "ordered", indent: 2 }],
  ["Check the train times", { list: "ordered" }],
  ["To buy", { heading: 3 }],
  ["Bread and cheese", { list: "bullet" }],
  ["Fruit", { list: "bullet" }],
  ["Apples", { list: "bullet", indent: 1 }],
]

let trip: Document = {
  ...plainDocument(PARAGRAPHS.map(([text]) => text).join("\n")),
  blocks: PARAGRAPHS.map(([, block]) => block),
}

function App() {
  let editor!: DocumentBuffer
  // A list button turns its list on, or off when the caret is in one already.
  let toggle = (list: string) =>
    editor.formatBlock({ list: editor.blockAttributes().list === list ? null : list })

  return (
    <Window
      title="Lists in rich text"
      layout={{ flexDirection: "column", alignItems: "center", justifyContent: "center", gap: 12 }}
      style={{ backgroundColor: theme.color.background }}
    >
      <View layout={{ flexDirection: "row", gap: 8 }}>
        <Button onPress={() => toggle("bullet")}>Bullets</Button>
        <Button onPress={() => toggle("ordered")}>Numbers</Button>
        <Button onPress={() => editor.formatBlock(indentBy(-1))}>Out</Button>
        <Button onPress={() => editor.formatBlock(indentBy(1))}>In</Button>
      </View>
      <RichTextEditor
        defaultValue={trip}
        editorRef={(e) => (editor = e)}
        layout={{ width: EDITOR_WIDTH }}
        maxRows={EDITOR_ROWS}
      />
      <Text muted>Tab and Shift+Tab change the level</Text>
    </Window>
  )
}

render(() => <App />)
