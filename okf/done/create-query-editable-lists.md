---
title: createQuery rows remount the editors of an editable list on each write
description: A reactive query returns fresh row objects on every re-run, so a default (identity-keyed) For of editors over it remounts every editor on each write; createQuery keeps its shape, and the documented Solid 2.0 patterns (For keyed by the primary key, createProjection over the query) are pinned by a flux test, an app test and an example. Additive, docs and tests only.
created: 2026-09-21
completed: 2026-12-23
---

# createQuery rows remount the editors of an editable list on each write

## Symptom

An app with one editor per database row did not use `createQuery`
because each write re-runs the query, which returns fresh row objects, and
a keyed `<For>` over them remounts every editor, losing focus and caret.
It loaded the rows once into a store and wrote through instead. Inferred
from the code, not tried.

## Done looks like

First confirm the remount with a probe (a `<For>` of `TextInput`s over a
`createQuery`, type into one). If confirmed:

- a `key` option on `createQuery`/`createQueryRow` (e.g. `key: "id"`) that
  reconciles re-run results into a store by that key, so unchanged rows
  keep identity and changed rows update in place, the way Solid's
  `reconcile` does; or
- if that is not wanted, a note in the data docs pointing editable UIs at
  load-then-write-through.

Involves: `@solidrt/core/data`, its docs.

## Plan

### Probe (2026-12-09, confirmed)

A bun probe on `@solidjs/signals` 2.0.1 simulated `createQuery` (an async
memo returning fresh row copies on each version bump) and mapped it three
ways:

- `mapArray(rows, ...)` keyed by identity (what a plain `<For>` does):
  every row remounts on every write. The symptom is real.
- `mapArray(rows, ..., { keyed: (r) => r.id })` (`<For keyed>`): no row
  remounts on a write; an insert mounts only the new row. Each row is an
  accessor and every row's reads re-run per write (fresh objects), but
  the mappings, and so the editors, stay.
- `createProjection(() => rows(), [], { key: "id" })` mapped by identity:
  no remounts, stable row proxies, and only the changed field of the
  changed row notifies.

The same probe showed that `rows() ?? []` does NOT default a pending
query: the read throws `NotReadyError` before `??` runs. The current
`createQuery` doc comment ("or default with `?? []`") is wrong.

One more trap, read from `createTextBuffer.replace`
(`packages/core/src/text-input.ts`): a controlled editor whose `value`
comes straight from the query computes each edit from `value()`, which
stays the old row until the async write and re-run land. Keys in one
burst read the stale text and drop characters. The editor must own its
text while it is mounted.

### Decision

`createQuery` and `createQueryRow` keep their shape: an accessor over a
fresh snapshot of plain rows per run. The fix is documentation of the two
Solid 2.0 primitives that already answer row identity, pinned by a test
and shown in an example:

1. Editable list (the common case): key the `<For>` by the primary key.

   ```tsx
   let notes = createQuery(db, "SELECT id, title FROM notes ORDER BY id")
   <For each={notes()} keyed={(note) => note.id}>
     {(note) => (
       <TextInput
         defaultValue={note().title}
         onInput={(title) => db.run("UPDATE notes SET title = ? WHERE id = ?", [title, note().id])}
       />
     )}
   </For>
   ```

   The editor is uncontrolled (`defaultValue`): it owns its text, focus
   and caret while mounted, and the write echo does not touch it.

2. Stable row objects and field-level updates (a large list, or code that
   holds a row): project the query by key.

   ```tsx
   let notes = createProjection(() => query(), [], { key: "id" })
   <For each={notes}>{(note) => <text>{note.title}</text>}</For>
   ```

Nothing new is added, so there is no new knob or observable: the key is
the app's explicit choice at the `<For>` or the projection, and
`isPending(() => query())` already reports a re-run in flight.

Breaking or additive: additive. No signature, default or behaviour
changes. A later `key` option stays possible as an additive change if
real use asks for it.

### Rejected alternatives

- A `key` option on `createQuery` that reconciles into a store. The
  result is a `Store<Row[]>`, not an accessor, so one function would
  return two shapes by option, or hide a store behind an accessor whose
  own read is never pending (`isPending(() => rows())` stops reporting).
  It also forces an options argument after the optional `params`. The
  app-side composition is one line with a public Solid primitive.
- Always reconcile inside `createQuery`. A SQL result has no generic key
  (rowid is not selected unless asked; `WITHOUT ROWID` tables have none).
  A positional merge (`key: null`) keeps editors mounted but moves them to
  other rows on an insert or delete, which is worse than a remount. A
  default key of `"id"` would be a hidden policy. And it is a breaking
  return-type change on every caller.
- Structural sharing (React Query's default `replaceEqualDeep`). It keeps
  unchanged rows but gives the edited row a new object, so exactly the
  editor being typed into remounts.
- Prior art agrees with the decision: React keys list children with
  `key={row.id}`, Flutter with `ValueKey(row.id)`; row identity is the
  list's key, and a normalised cache (Apollo, keyed by id) is the
  store-side answer, which here is `createProjection`.

### Steps

1. Test, `packages/core/tests/data.test.ts` (headless on flux, pure
   module, `sol test packages/core`): open `:memory:`, create a table,
   `createQuery` over it, map with `mapArray` from `@solidjs/signals`
   inside `createRoot`, read through `createEffect`, write with `db.run`.
   Cases: identity mapping remounts on a write (the snapshot contract);
   `keyed: (r) => r.id` keeps every mapping across an update and mounts
   only the inserted row; a delete disposes only that row's mapping;
   `createProjection(..., { key: "id" })` keeps row proxies and notifies
   only the changed field; reading the query before its first result is
   pending (no `?? []` default).
2. App test, `packages/components/tests/query-list.test.tsx`
   (`@solidrt/test`, dev client): a keyed `<For>` of uncontrolled
   `TextInput`s over a `createQuery`; focus the second row, type a burst
   of keys, settle. Assert the field is still focused, the caret is at the
   end, the database holds every typed character, and the row node id did
   not change. Follow `packages/components/tests/text-input.test.tsx` for
   driving keys.
3. Docs in `packages/core/src/data.ts` (the data docs; the scaffold
   AGENTS.md points agents at this file): the module header gains a "Rows
   and identity" paragraph (each run returns fresh plain rows; key a list
   by the primary key; project for stable rows). The `createQuery` doc
   comment replaces "or default with `?? []`" with `<Loading>` (or
   `isPending` for a re-run), states the two patterns in one line each,
   and warns against a controlled editor fed from the query. The
   `createQueryRow` doc comment notes that a non-keyed `<Show when={row()}>`
   keeps its editor across writes.
4. Example, `packages/components/examples/query-list.tsx` (components,
   since it needs `TextInput`; core does not depend on components): an
   in-memory notes table, the keyed list of editors, an "Add" button, a
   live count row from a second query to show the re-run. Add its line to
   `packages/components/examples/README.md` under a new "Data" heading.
5. `packages/cli/src/init/scaffold/AGENTS.md` line 77 (the
   `createQuery` index entry): add "an editable list keys its `<For>` by
   the primary key; see data.ts".
6. `bun run sol check` on the new example and tests; `bun run sol test
   packages/core` and the new components test.

Size: small (one test file each side, doc comments, one example).

### Answer

The maintainer confirmed docs-only: `createQuery` and `createQueryRow`
keep their shape and get no `key` option.

## Outcome

Steps 1 to 6 as planned:

- `packages/core/tests/data.test.ts` (flux): identity mapping remounts
  every row on an update; `keyed: (r) => r.id` keeps every mapping
  across an update and mounts only the inserted row; a delete disposes
  only its row; `createProjection(..., { key: "id" })` keeps the row
  proxy and notifies only the changed row's field; a read before the
  first result throws, so `?? []` does not default it. The keyed and
  projected cases fail with the key removed or pointed at another field.
- `packages/components/tests/query-list.test.tsx` (dev client): a burst
  of three text events in one frame into the second row's uncontrolled
  `TextInput`, then one more key. The field keeps its focus and its
  node, the database holds every character, and the last key lands at
  the end of the text, which is how the test reads "the caret is at the
  end" (the caret is not a node in the tree). With a plain identity
  `<For>` the test fails: the editor remounts and loses its focus.
- `packages/core/src/data.ts`: the module header's "Rows and identity"
  paragraph; the `createQuery` comment names `<Loading>` and `isPending`,
  the two patterns and the controlled-editor trap; the `createQueryRow`
  comment the non-keyed `<Show>`.
- `packages/components/examples/query-list.tsx` and its line under
  "Data" in the examples README. The example opens and seeds its
  in-memory database with a top-level `await` before `render()`: the
  render host (`sol render`) wants the window from the module's first
  evaluation, and a `render()` deferred into a `.then` renders no
  window there. Rendered offscreen with `sol render --settle --strict`.
- `packages/cli/src/init/scaffold/AGENTS.md`: the data entry says an
  editable list keys its `<For>` by the primary key.
