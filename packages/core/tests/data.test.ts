// Row identity under createQuery (src/data.ts): each run of a query returns
// fresh plain rows, so a list mapped by identity (a plain <For>) remounts
// every row on each write, a list keyed by the primary key keeps every
// mapping across an update and mounts or disposes only the rows that came
// or went, and a projection keyed by the primary key keeps its row proxies
// and notifies only the changed field. A query read before its first result
// is pending: `?? []` does not default it. Pure module over an in-memory
// database, so it runs headless on flux: `sol test packages/core`.

import { test, expect, settle } from "flux:test"
import { Database } from "flux:sqlite"
import { createEffect, createProjection, createRoot, flush, mapArray, onCleanup } from "@solidjs/signals"
import type { Row } from "flux:sqlite"
import { createQuery } from "../src/data.ts"

type Note = { id: number; title: string }

// An in-memory notes table with two rows.
async function notes(): Promise<Database> {
  let db = await Database.open(":memory:", "rw+")
  await db.exec("CREATE TABLE notes (id INTEGER PRIMARY KEY, title TEXT)")
  await db.run("INSERT INTO notes (title) VALUES (?)", ["first"])
  await db.run("INSERT INTO notes (title) VALUES (?)", ["second"])
  return db
}

// Lets a write's re-run land: the query in flight finishes, then the graph
// flushes what it woke.
async function landed(): Promise<void> {
  await settle()
  flush()
  await settle()
  flush()
}

// The mounts and disposals of a mapped list, by the id each mapping was
// made for, and the ids it shows now.
type Ledger = { mounted: number[]; disposed: number[]; shown: () => number[] }

// Maps the query with `mapArray` under a root (the mapping a <For> makes),
// `keyed` as the <For> would pass it, and reads it through an effect so it
// stays live. Returns the ledger and the root's disposer.
function mapped(rows: () => Row[], keyed?: (row: Row) => unknown): { ledger: Ledger; dispose: () => void } {
  let ledger: Ledger = { mounted: [], disposed: [], shown: () => [] }
  let dispose = createRoot(dispose => {
    // A keyed mapping hands the row as an accessor, an identity one as is.
    let mount = (row: Row | (() => Row)) => {
      let id = (typeof row === "function" ? row() : row).id as number
      ledger.mounted.push(id)
      onCleanup(() => ledger.disposed.push(id))
      return id
    }
    let list = keyed ? mapArray(rows, mount, { keyed }) : mapArray(rows, mount)
    let shown: number[] = []
    createEffect(
      () => list(),
      ids => {
        shown = [...ids]
      },
    )
    ledger.shown = () => shown
    return dispose
  })
  return { ledger, dispose }
}

test("mapped by identity, every row remounts on a write: each run returns fresh rows", async () => {
  let db = await notes()
  let rows = createQuery(db, "SELECT id, title FROM notes ORDER BY id")
  let { ledger, dispose } = mapped(rows)
  await landed()
  expect(ledger.shown()).toEqual([1, 2])
  expect(ledger.mounted).toEqual([1, 2])

  await db.run("UPDATE notes SET title = ? WHERE id = ?", ["first, edited", 1])
  await landed()
  expect(ledger.mounted).toEqual([1, 2, 1, 2])
  // Solid does not promise the order in which it disposes removed rows.
  expect(ledger.disposed.toSorted()).toEqual([1, 2])
  dispose()
  await db.close()
})

test("keyed by the primary key, an update keeps every mapping and an insert mounts only the new row", async () => {
  let db = await notes()
  let rows = createQuery(db, "SELECT id, title FROM notes ORDER BY id")
  let { ledger, dispose } = mapped(rows, row => row.id)
  await landed()
  expect(ledger.mounted).toEqual([1, 2])

  await db.run("UPDATE notes SET title = ? WHERE id = ?", ["first, edited", 1])
  await landed()
  expect(ledger.mounted).toEqual([1, 2])
  expect(ledger.disposed).toEqual([])

  await db.run("INSERT INTO notes (title) VALUES (?)", ["third"])
  await landed()
  expect(ledger.shown()).toEqual([1, 2, 3])
  expect(ledger.mounted).toEqual([1, 2, 3])
  expect(ledger.disposed).toEqual([])
  dispose()
  await db.close()
})

test("keyed by the primary key, a delete disposes only that row's mapping", async () => {
  let db = await notes()
  let rows = createQuery(db, "SELECT id, title FROM notes ORDER BY id")
  let { ledger, dispose } = mapped(rows, row => row.id)
  await landed()

  await db.run("DELETE FROM notes WHERE id = ?", [1])
  await landed()
  expect(ledger.shown()).toEqual([2])
  expect(ledger.mounted).toEqual([1, 2])
  expect(ledger.disposed).toEqual([1])
  dispose()
  await db.close()
})

test("projected by the primary key, the row proxies stay and only the changed field notifies", async () => {
  let db = await notes()
  let query = createQuery(db, "SELECT id, title FROM notes ORDER BY id")
  // The titles each row's effect saw, in order.
  let titles: string[][] = [[], []]
  let list: Note[] = []
  let dispose = createRoot(dispose => {
    list = createProjection(() => query() as Note[], [] as Note[], { key: "id" })
    for (let i = 0; i < titles.length; i++) {
      createEffect(
        () => list[i]?.title,
        title => {
          if (title !== undefined) titles[i]!.push(title)
        },
      )
    }
    return dispose
  })
  await landed()
  let first = list[0]
  expect(titles).toEqual([["first"], ["second"]])

  await db.run("UPDATE notes SET title = ? WHERE id = ?", ["first, edited", 1])
  await landed()
  expect(list[0]).toBe(first)
  expect(titles).toEqual([["first", "first, edited"], ["second"]])
  dispose()
  await db.close()
})

test("a query read before its first result is pending, so `?? []` does not default it", async () => {
  let db = await notes()
  let rows = createQuery(db, "SELECT id, title FROM notes ORDER BY id")
  let dispose = createRoot(dispose => {
    // A reader keeps the query live until its result lands.
    createEffect(
      () => rows(),
      () => {},
    )
    return dispose
  })
  let defaulted: unknown
  let threw = false
  try {
    defaulted = rows() ?? []
  } catch {
    threw = true
  }
  expect(threw).toBe(true)
  expect(defaulted).toBe(undefined)
  await landed()
  expect(rows()).toEqual([
    { id: 1, title: "first" },
    { id: 2, title: "second" },
  ])
  dispose()
  await db.close()
})
