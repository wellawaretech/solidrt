// An editable list over a reactive query: one TextInput per row of a
// notes table, each keystroke written straight back to the database. The
// query re-runs after every write and returns fresh row objects, so the
// <For> is keyed by the primary key: the editors stay mounted (focus and
// caret included) and an added row mounts only its own editor. Each editor
// is uncontrolled (defaultValue), so it owns its text while it is mounted.
// The count line is a second query over the same table; it re-runs on the
// same writes.
import { render, For, Loading } from "@solidrt/core"
import { createQuery, createQueryRow, Database } from "@solidrt/core/data"
import { Window, View, Text, TextInput, Button, theme } from "@solidrt/components"

const FIELD_WIDTH = 320

// The row shape the notes query selects.
type Note = { id: number; title: string }

function App(props: { db: Database }) {
  let notes = createQuery(props.db, "SELECT id, title FROM notes ORDER BY id")
  let count = createQueryRow(props.db, "SELECT COUNT(*) AS n FROM notes")
  let add = () => props.db.run("INSERT INTO notes (title) VALUES (?)", ["New note"])

  return (
    <Window
      title="Query list"
      layout={{ flexDirection: "column", alignItems: "center", justifyContent: "center", gap: 12 }}
      style={{ backgroundColor: theme.color.background }}
    >
      <Loading fallback={<Text muted>Loading</Text>}>
        <Text muted>{`${count()?.n ?? 0} notes`}</Text>
        <View layout={{ flexDirection: "column", gap: 8 }}>
          <For each={notes() as Note[]} keyed={(note) => note.id}>
            {(note) => (
              <TextInput
                defaultValue={note().title}
                onInput={(title) => props.db.run("UPDATE notes SET title = ? WHERE id = ?", [title, note().id])}
                layout={{ width: FIELD_WIDTH }}
              />
            )}
          </For>
        </View>
      </Loading>
      <Button onPress={add}>Add</Button>
    </Window>
  )
}

// An in-memory database, seeded before the first render.
let db = await Database.open(":memory:", "rw+")
await db.exec("CREATE TABLE notes (id INTEGER PRIMARY KEY, title TEXT)")
await db.run("INSERT INTO notes (title) VALUES (?)", ["Groceries"])
await db.run("INSERT INTO notes (title) VALUES (?)", ["Call the plumber"])

render(() => <App db={db} />)
