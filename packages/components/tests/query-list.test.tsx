// An editable list over a reactive query keeps its editors: a <For> keyed
// by the primary key, of uncontrolled TextInputs, survives the write each
// keystroke makes and the query's re-run after it. The field keeps its
// focus and its node, the caret stays at the end, and the database holds
// every character of a burst typed in one frame: a key typed after it lands
// at the end. Focus, keys and the database run in the client, so this is
// an app test.

import { test, expect } from "@solidrt/test"
import { For, focusedNode, untrack } from "@solidrt/core"
import { createQuery, Database } from "@solidrt/core/data"
import { TextInput } from "../src/index.ts"

const FIELD_WIDTH = 240
// The characters typed into the second row, one text event each, all in
// one frame, and the key typed after them.
const BURST = "xyz"
const AFTER = "!"

test("a keyed list of uncontrolled editors keeps the edited one across the writes", async app => {
  let db = await Database.open(":memory:", "rw+")
  await db.exec("CREATE TABLE notes (id INTEGER PRIMARY KEY, title TEXT)")
  await db.run("INSERT INTO notes (title) VALUES (?)", ["first"])
  await db.run("INSERT INTO notes (title) VALUES (?)", ["second"])
  let ids = new Map<number, number>()
  await app.mount(() => {
    let notes = createQuery(db, "SELECT id, title FROM notes ORDER BY id")
    return (
      <view flexDirection="column">
        <For each={notes()} keyed={(note) => note.id}>
          {(note) => (
            <TextInput
              // The id is the row's key, fixed for the row's life.
              ref={(n) => ids.set(untrack(() => note().id as number), n.id)}
              defaultValue={note().title as string}
              onInput={(title) => db.run("UPDATE notes SET title = ? WHERE id = ?", [title, note().id as number])}
              layout={{ width: FIELD_WIDTH }}
            />
          )}
        </For>
      </view>
    )
  })
  await app.settle()
  let second = ids.get(2)!
  await app.tap(app.find({ text: "second" }))
  await app.key("End")
  await app.input([...BURST].map((text) => ({ type: "text" as const, text })))
  await app.settle()
  expect(focusedNode()).toBe(second)
  expect(ids.get(2)).toBe(second)
  expect(await db.query("SELECT title FROM notes WHERE id = 2").get()).toEqual({ title: "second" + BURST })

  await app.type(AFTER)
  await app.settle()
  expect(focusedNode()).toBe(second)
  expect(ids.get(2)).toBe(second)
  expect(app.find({ text: "second" + BURST + AFTER }).visible).toBe(true)
  expect(await db.query("SELECT title FROM notes WHERE id = 2").get()).toEqual({ title: "second" + BURST + AFTER })
  await db.close()
})
