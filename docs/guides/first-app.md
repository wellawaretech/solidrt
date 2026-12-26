# Build a small app

This guide makes a reading list. You search for a book in a public catalog,
and add it to your list. You mark a book when you have read it. The app
keeps the list on the device.

You use these parts of SolidRT:

- Components for the UI.
- SQLite for the list.
- A file for a setting.
- `fetch` for the search.

Do [Basics](/guides/basics/) first. If signals are new to you, read
[Coming from React](/guides/coming-from-react/) also.

<img src="/images/reading-list.png" alt="The app on a phone: the search screen and the reading list" width="1608" height="964">

The picture shows the app after the guide
[Screens and navigation](/guides/screens/). In this guide, all parts are on
one screen.

## 1. Make the project

```sh
bun create solidrt reading-list
cd reading-list
bun run dev
```

In the picker, go to `components` with the arrow keys. Push Space to select
it, then push Enter.

Keep the window open. It does not change until step 6, because the app does
not import the new files before that step.

## 2. Keep the books in a database

Make the file `src/books.ts`:

```tsx file=src/books.ts from=examples/reading-list
// The books of the app: the database that keeps them, and the search in the
// public catalog of Open Library.
import { createQuery, createQueryRow, Database } from "@solidrt/core/data"

export type Book = { key: string; title: string; author: string }

let db = await Database.open("books.db", "rw+")
await db.exec(`
  create table if not exists books (
    key text primary key,
    title text not null,
    author text not null,
    read integer not null default 0
  )
`)

export function createBooks() {
  return createQuery(db, "select key, title, author, read from books order by title")
}

export function createBook(key: () => string) {
  return createQueryRow(db, "select key, title, author, read from books where key = ?", () => [key()])
}

export function addBook(book: Book) {
  return db.run("insert or ignore into books (key, title, author) values (?, ?, ?)", [
    book.key,
    book.title,
    book.author,
  ])
}

export function setRead(key: string, read: boolean) {
  return db.run("update books set read = ? where key = ?", [read, key])
}

export function removeBook(key: string) {
  return db.run("delete from books where key = ?", [key])
}

// A test gives a different address.
export let catalog = { url: "https://openlibrary.org" }

const MAX_RESULTS = 20

type SearchAnswer = { docs: { key: string; title: string; author_name?: string[] }[] }

export async function searchBooks(text: string): Promise<Book[]> {
  let params = new URLSearchParams({
    q: text,
    limit: String(MAX_RESULTS),
    fields: "key,title,author_name",
  })
  let response = await fetch(`${catalog.url}/search.json?${params}`)
  if (!response.ok) throw new Error(`The catalog gave status ${response.status}`)
  let answer: SearchAnswer = await response.json()
  return answer.docs.map((doc) => ({
    // "/works/OL893414W" becomes "OL893414W".
    key: doc.key.slice(doc.key.lastIndexOf("/") + 1),
    title: doc.title,
    author: doc.author_name?.[0] ?? "Unknown author",
  }))
}
```

The first part opens a database:

- `books.db` is a relative path. A relative path is in the storage of the
  app. The storage stays there when you update the app.
- `"rw+"` opens the file to read and write, and makes it if it is not there.
- The `await` at the top level is correct. The app starts when the database
  is ready.

`createBooks` returns a query as a signal. When you write to the `books`
table, the query runs again and the UI changes. You do not write code to
refresh the list.

The question marks in the SQL are parameters. Always give a value as a
parameter. Do not put it into the SQL text.

`searchBooks` gets data from the network. `fetch` is the same as in a
browser. The function throws an error when the server gives an error status.
Step 5 shows that error to the user.

The guide [Screens and navigation](/guides/screens/) uses `createBook` and
`removeBook`.

## 3. Keep a setting in a file

The app has a switch that hides the finished books. The app must remember the
switch. For one value, a file is sufficient. Make the file
`src/settings.ts`:

```tsx file=src/settings.ts from=examples/reading-list
// The settings of the app, in a JSON file in its storage.
import { createSignal } from "@solidrt/core"
import { file } from "flux:fs"

let settingsFile = file("settings.json")
let saved = (await settingsFile.exists()) ? await settingsFile.json() : {}

let [hideRead, setHideRead] = createSignal<boolean>(saved.hideRead ?? false)
export { hideRead }

export async function saveHideRead(hide: boolean) {
  setHideRead(hide)
  await settingsFile.write(JSON.stringify({ hideRead: hide }))
}
```

The other files can read `hideRead`, but only `saveHideRead` changes it.
Thus, the signal and the file always have the same value.

## 4. Show the list

Make the file `src/book-list.tsx`:

```tsx file=src/book-list.tsx from=examples/reading-list
import { For, Loading, Show } from "@solidrt/core"
import { Checkbox, Item, ScrollView, Switch, Text, View } from "@solidrt/components"
import { createBooks, setRead } from "./books"
import { hideRead, saveHideRead } from "./settings"

export function BookList(props: { onOpen?: (key: string) => void }) {
  let books = createBooks()
  let shown = () => books().filter((book) => !hideRead() || !book.read)

  return (
    <View layout={{ flex: 1, gap: 12 }}>
      <View layout={{ flexDirection: "row", alignItems: "center", gap: 12 }}>
        <view label="hide finished">
          <Switch value={hideRead()} onChange={saveHideRead} />
        </view>
        <Text>Hide finished books</Text>
      </View>
      <Loading fallback={<Text>Loading...</Text>}>
        <Show when={shown().length > 0} fallback={<Text>No books to show.</Text>}>
          <ScrollView layout={{ flex: 1 }}>
            <For each={shown()} keyed={(book) => book.key}>
              {(book) => (
                <Item
                  startContent={
                    <Checkbox
                      checked={Boolean(book().read)}
                      onChange={(read) => setRead(String(book().key), read)}
                    />
                  }
                  label={book().title}
                  description={book().author}
                  onPress={props.onOpen && (() => props.onOpen?.(String(book().key)))}
                />
              )}
            </For>
          </ScrollView>
        </Show>
      </Loading>
    </View>
  )
}
```

- `Loading` shows its `fallback` until the first result of the query is
  there.
- `shown` is a plain function, not a signal. It reads two signals, so the list changes
  when the query or the switch changes.
- `keyed` tells `For` which value identifies a row. Each time the query
  runs, it makes new row objects. With a key, the rows on the screen stay.
  Without a key, `For` makes all rows again. With `keyed`, the row is a
  signal, so you read it as `book()`.
- SQLite has no boolean type. It keeps `read` as 0 or 1, and `Boolean`
  converts it.
- `ScrollView` needs a size. Here, `flex: 1` gives it the space that is
  left.
- `label` gives a name to the switch. The name does not show. The guide
  [Test your app](/guides/testing/) uses it.

The `layout` prop has the values for position and size. The `style` prop
has the values for paint. All components use these two props.

## 5. Search for a book

Make the file `src/add-book.tsx`:

```tsx file=src/add-book.tsx from=examples/reading-list
import { createMemo, createSignal, Errored, For, Loading } from "@solidrt/core"
import { Button, Item, ScrollView, Spinner, Text, TextInput, View } from "@solidrt/components"
import { addBook, searchBooks, type Book } from "./books"

export function AddBook(props: { onAdded?: () => void }) {
  let [text, setText] = createSignal("")
  let [search, setSearch] = createSignal("")
  let results = createMemo(() => (search() ? searchBooks(search()) : []))

  async function add(book: Book) {
    await addBook(book)
    props.onAdded?.()
  }

  return (
    <View layout={{ flex: 1, gap: 12 }}>
      <Text>Title or author</Text>
      <View layout={{ flexDirection: "row", alignItems: "center", gap: 12 }}>
        <TextInput
          autoFocus
          onInput={setText}
          onSubmit={setSearch}
          layout={{ flex: 1 }}
        />
        <Button onPress={() => setSearch(text())}>Search</Button>
      </View>
      <Errored
        fallback={(error, reset) => (
          <View layout={{ gap: 12, alignItems: "flex-start" }}>
            <Text>{`The search failed: ${error()}`}</Text>
            <Button onPress={reset}>Try again</Button>
          </View>
        )}
      >
        <Loading on={search()} fallback={<Spinner />}>
          <ScrollView layout={{ flex: 1 }}>
            <For each={results()}>
              {(book) => (
                <Item
                  label={book.title}
                  description={book.author}
                  endContent={<Button onPress={() => add(book)}>Add</Button>}
                />
              )}
            </For>
          </ScrollView>
        </Loading>
      </Errored>
    </View>
  )
}
```

`results` is a memo that returns a promise. Solid waits for the promise,
and three components show the three states:

| State | What the user sees |
| --- | --- |
| The search runs | The `fallback` of `Loading` |
| The search failed | The `fallback` of `Errored`. `reset` runs the search again |
| The search is complete | The list of results |

The `on` prop of `Loading` shows the spinner again for each new search.
Without it, the results of the last search stay until the new results are
there.

There are two signals for the text. `text` changes with each key. `search`
changes only when the user pushes the button or the Enter key. Thus, the
app does not search for each letter.

## 6. Put the parts together

Replace the contents of `src/index.tsx`:

```tsx file=src/index.tsx
import { render } from "@solidrt/core"
import { SafeArea, Text, theme, View, Window } from "@solidrt/components"
import { AddBook } from "./add-book"
import { BookList } from "./book-list"

function App() {
  return (
    <SafeArea top={16} bottom={16}>
      <View layout={{ flex: 1, gap: 16, paddingLeft: 16, paddingRight: 16 }}>
        <Text variant="heading">Reading list</Text>
        <AddBook />
        <BookList />
      </View>
    </SafeArea>
  )
}

render(() => (
  <Window title="Reading List" style={{ backgroundColor: theme.color.background }}>
    <App />
  </Window>
))
```

`SafeArea` keeps the content away from the notch and the system bars of a
phone. It covers the top and the bottom. For a phone on its side, set `left`
and `right` too. A `Window` paints no background, so you give it the background color
of the theme.

Save the file. Then do this procedure:

1. Type a title and click **Search**.
2. Click **Add** for one of the results. The book goes on the list below.
3. Select the check box of the book.
4. Set the switch. The book is not on the list now.
5. Close the window. Then run `bun run client`. The book and the switch are
   as you left them.

## Run it on your phone

Keep `bun run dev` open. Connect an Android phone, and run `bun run
android` in a second terminal. The phone has its own list, because each
device has its own storage. [Dev loop](/guides/dev-loop/) tells more about
devices.

## The full example

The code of the app is in
[examples/reading-list](https://github.com/wellawaretech/solidrt/tree/main/examples/reading-list).
It is the version with screens, from the next guide.

## Next steps

- [Screens and navigation](/guides/screens/): give each part its own
  screen.
- [Test your app](/guides/testing/): test this app without a window.
- [Pack and share your app](/guides/shipping/): make one executable file,
  or an APK.
