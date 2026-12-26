# Screens and navigation

This guide gives each part of the app its own screen. It starts at the end
of [Build a small app](/guides/first-app/). At the end, the app has a list
screen, a search screen and a screen for one book.

## 1. Add the router

```sh
bun add @solidrt/router
```

If `bun run dev` runs, stop it with Ctrl-C and start it again.

## 2. Make the routes

A route connects a path to a component. Replace the contents of
`src/index.tsx`:

```tsx file=src/index.tsx from=examples/reading-list
import { render } from "@solidrt/core"
import { theme, Window } from "@solidrt/components"
import { Route, Router } from "@solidrt/router"
import { App } from "./app"
import { Add } from "./routes/add"
import { BookDetails } from "./routes/book"
import { Home } from "./routes/home"
import { NotFound } from "./routes/not-found"

render(() => (
  <Window title="Reading List" style={{ backgroundColor: theme.color.background }}>
    <Router initial="/">
      <Route path="/" component={App}>
        <Route path="/" component={Home} />
        <Route path="/add" component={Add} />
        <Route path="/book/$key" component={BookDetails} />
        <Route path="/$" component={NotFound} />
      </Route>
    </Router>
  </Window>
))
```

- The first `Route` has routes in it. It is a layout: its component stays
  on the screen while the screens in it change.
- `$key` is a parameter. The path `/book/OL1W` opens `BookDetails`, and
  `key` is `OL1W`.
- `/$` is for all other paths. Put it last.

The dev server shows errors until you complete step 4, because the files of
the screens are not there yet.

The files do not make the routes. You can put a screen in any file. We
recommend one file in `src/routes/` for each screen.

## 3. Make the layout

Make the file `src/app.tsx`:

```tsx file=src/app.tsx from=examples/reading-list
import { SafeArea, View } from "@solidrt/components"
import { Outlet } from "@solidrt/router"

export function App() {
  return (
    <SafeArea top={16} bottom={16}>
      <View layout={{ flex: 1, paddingLeft: 16, paddingRight: 16 }}>
        <Outlet />
      </View>
    </SafeArea>
  )
}
```

The router puts the current screen at the `Outlet`. Without an `Outlet`,
the screens do not show.

The screens also have a common top part. Make the file `src/screen.tsx`:

```tsx file=src/screen.tsx from=examples/reading-list
import { Show } from "@solidrt/core"
import { Button, Text, View } from "@solidrt/components"
import { useRouter } from "@solidrt/router"

// Goes back. When there is no screen below this one, for example after a link
// started the app, it goes to the list.
export function useBack() {
  let router = useRouter()
  return async () => {
    if (!(await router.back())) await router.navigate("/", { reset: true })
  }
}

// The title of a screen, a back button on all screens except the list, and
// the content.
export function Screen(props: { title: string; children?: any }) {
  let router = useRouter()
  let back = useBack()
  return (
    <View layout={{ flex: 1, gap: 16 }}>
      <View layout={{ flexDirection: "row", alignItems: "center", gap: 12 }}>
        <Show when={router.location()?.path !== "/"}>
          <Button variant="ghost" onPress={back}>
            Back
          </Button>
        </Show>
        <Text variant="heading">{props.title}</Text>
      </View>
      {props.children}
    </View>
  )
}
```

`router.location()` is a signal with the current location. The Back button
shows on all screens except the list.

`router.back()` removes the top screen. When a link starts the app at a book,
there is no screen below it, and `router.back()` returns `false`. The same
occurs when the dev server loads the app again. In these cases,
`useBack` goes to the list.

## 4. Make the screens

The parts from the first guide do not change. Each screen uses one of these
parts.

The list screen, `src/routes/home.tsx`:

```tsx file=src/routes/home.tsx from=examples/reading-list
import { Button } from "@solidrt/components"
import { useNavigate } from "@solidrt/router"
import { BookList } from "../book-list"
import { Screen } from "../screen"

export function Home() {
  let navigate = useNavigate()
  return (
    <Screen title="Reading list">
      <Button onPress={() => navigate("/add")}>Add a book</Button>
      <BookList onOpen={(key) => navigate(`/book/${key}`)} />
    </Screen>
  )
}
```

The search screen, `src/routes/add.tsx`. It goes back when you add a book:

```tsx file=src/routes/add.tsx from=examples/reading-list
import { AddBook } from "../add-book"
import { Screen, useBack } from "../screen"

export function Add() {
  let back = useBack()
  return (
    <Screen title="Add a book">
      <AddBook onAdded={back} />
    </Screen>
  )
}
```

The screen for one book, `src/routes/book.tsx`:

```tsx file=src/routes/book.tsx from=examples/reading-list
import { Loading, Show } from "@solidrt/core"
import { Button, Text, View } from "@solidrt/components"
import { useParams } from "@solidrt/router"
import { createBook, removeBook, setRead } from "../books"
import { Screen, useBack } from "../screen"

export function BookDetails() {
  let back = useBack()
  let params = useParams()
  let key = () => params().key ?? ""
  let book = createBook(key)

  async function remove() {
    await removeBook(key())
    await back()
  }

  return (
    <Screen title="Book">
      <Loading fallback={<Text>Loading...</Text>}>
        <Show when={book()} fallback={<Text>This book is not on your list.</Text>}>
          {(row) => (
            <View layout={{ gap: 12, alignItems: "flex-start" }}>
              <Text variant="title">{row().title}</Text>
              <Text>{row().author}</Text>
              <Button onPress={() => setRead(key(), !row().read)}>
                {row().read ? "Mark as not read" : "Mark as read"}
              </Button>
              <Button variant="danger" onPress={remove}>
                Remove
              </Button>
            </View>
          )}
        </Show>
      </Loading>
    </Screen>
  )
}
```

The screen for an unknown path, `src/routes/not-found.tsx`:

```tsx file=src/routes/not-found.tsx from=examples/reading-list
import { Text } from "@solidrt/components"
import { Screen } from "../screen"

export function NotFound() {
  return (
    <Screen title="Not found">
      <Text>This screen does not exist.</Text>
    </Screen>
  )
}
```

Save the files. Add a book, click it in the list, and go back.

## How to go to a screen

| Call | Result |
| --- | --- |
| `navigate("/add")` | Puts the screen on top of the current one |
| `navigate("/add", { replace: true })` | Puts the screen in the place of the current one |
| `navigate("/", { reset: true })` | Removes all screens and starts again at this one |
| `router.back()` | Removes the top screen. The result is `false` when there is no screen below |

You get `navigate` from `useNavigate()`, and `router` from `useRouter()`.
Call these two functions in a component, not in an event handler.

## The parameters of a path

`useParams()` returns a signal with the parameters as text. A link can open
the screen of a book that is not on the list. Thus, the screen must show
something for a key that it does not know. Here, that is the `fallback` of
`Show`.

If a parameter must be a number, or have a special form, use `createRoute`
with a `parse` function. A path that `parse` refuses does not open the
screen.

## The Back button of the device

The router does this for you. On Android, the Back button and the back
gesture remove the top screen. On the first screen, the app goes to the
background.

## Links

A link can open a screen of your app. The scheme of the link is the `appId`
from `package.json`. For the `appId` `com.example.readinglist`, this link
opens a book:

```
com.example.readinglist://book/OL1W
```

The router changes the link into the path `/book/OL1W`. You write no code
for this.

- An APK tells Android about the scheme when you install it.
- On Linux and Windows, a packed app must call `registerProtocolHandler()`.
  Call it again after the file moves. Do not call it on macOS: there, it
  throws an error.
- On macOS and iOS, a packed app cannot open links yet.

[Core](/core/) tells more about links.

## Tabs

For an app with tabs, put `tabs` on a layout route. Then each child route is
a tab, and each tab has its own stack of screens. `useTabs()` gives you the
tabs and the active tab. `NavShell` from the components draws them: at the
bottom of a small window, at the side of a large window.

## Next steps

- [Test your app](/guides/testing/): test the screens and a link.
- [Adapt to each screen](/guides/adapt/): show the list and a book
  side by side on a large window.
- [Animation](/guides/animation/): animate a change on the screen.
