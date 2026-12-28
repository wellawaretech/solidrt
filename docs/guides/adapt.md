# Adapt to each screen

The same app runs on a phone, a computer and a TV. The window can be small
or large, and the user can have a finger, a mouse or a remote control. This
guide shows how one app fits all of them.

## Use the space of the window

Do not write the size of a screen in your layout. Use values that follow the
window:

- `flex: 1` takes the space that is left.
- `pct(50)` is half of the parent.
- `flexWrap: "wrap"` moves the items that do not fit to the next line.

`windowSizeClass` tells you how wide the window is:

| Value | Width in points | Usual device |
| --- | --- | --- |
| `"compact"` | Less than 600 | A phone |
| `"medium"` | 600 to 839 | A small tablet |
| `"expanded"` | 840 or more | A computer, a large tablet, a TV |

```tsx
import { capabilities, For, pct } from "@solidrt/core"

function Grid(props: { names: string[] }) {
  let columns = () => (capabilities.windowSizeClass === "compact" ? 2 : 4)
  return (
    <view flexDirection="row" flexWrap="wrap">
      <For each={props.names}>
        {(name) => (
          <view width={pct(100 / columns())} padding={8}>
            <text>{name}</text>
          </view>
        )}
      </For>
    </view>
  )
}
```

The value is reactive. When the user changes the size of the window, the
grid changes too.

For a game or a slide, the layout must not change. Give the view a
`designSize`. SolidRT then scales the content to the box of that view, and
keeps the proportions.

## Show one part or two parts

A list with details is one screen on a phone, and two parts side by side on
a computer. `SplitView` does this. The example also follows the light or dark
setting of the system. To try it, make a new project with `components`, and
replace the contents of `src/index.tsx`:

```tsx
import { createEffect, createSignal, env, For, onBack, render, Show } from "@solidrt/core"
import {
  Button,
  darkTheme,
  Item,
  lightTheme,
  policy,
  SafeArea,
  ScrollView,
  setTheme,
  SplitView,
  Text,
  theme,
  View,
  Window,
} from "@solidrt/components"

let books = [
  { key: "1", title: "Dune", author: "Frank Herbert" },
  { key: "2", title: "Emma", author: "Jane Austen" },
  { key: "3", title: "Ulysses", author: "James Joyce" },
]

let [selected, setSelected] = createSignal<string | null>(null)

function List() {
  return (
    <ScrollView layout={{ flex: 1 }}>
      <For each={books}>
        {(book) => <Item label={book.title} onPress={() => setSelected(book.key)} />}
      </For>
    </ScrollView>
  )
}

function Details() {
  let book = () => books.find((book) => book.key === selected())
  return (
    <View layout={{ flex: 1, gap: 12, padding: 16, alignItems: "flex-start" }}>
      <Show when={policy.layout === "singlePane"}>
        <Button variant="ghost" onPress={() => setSelected(null)}>
          Back
        </Button>
      </Show>
      <Show when={book()} fallback={<Text>Select a book.</Text>}>
        {(book) => (
          <>
            <Text variant="heading">{book().title}</Text>
            <Text>{book().author}</Text>
          </>
        )}
      </Show>
    </View>
  )
}

function App() {
  createEffect(
    () => env.systemTheme,
    (system) => {
      setTheme(system === "light" ? lightTheme : darkTheme)
    },
  )
  onBack((event) => {
    if (policy.layout !== "singlePane" || selected() === null) return
    event.preventDefault()
    setSelected(null)
  })
  return (
    <SafeArea>
      <SplitView
        layout={{ flex: 1 }}
        list={<List />}
        detail={<Details />}
        showDetail={selected() !== null}
      />
    </SafeArea>
  )
}

render(() => (
  <Window title="Books" style={{ backgroundColor: theme.color.background }}>
    <App />
  </Window>
))
```

- `policy.layout` is `"twoPane"` in an expanded window, and `"singlePane"`
  in all others. `SplitView` uses it. The Back button uses it too, because
  only one part needs that button.
- `onBack` runs when the user pushes Back, for example on an Android phone or
  on a gamepad. `preventDefault` stops the default, which is to leave the app.
- `selected` is outside the components. Thus, the selection stays when the
  window becomes smaller or larger.
- `env.systemTheme` changes when the user changes the setting.
- `SafeArea` keeps the content away from the notch and the system bars, at the
  top and the bottom. For a phone on its side, set `left` and `right` too.

For the main sections of an app, use `NavShell`. It draws tabs at the bottom
of a small window, and a bar at the side of a large one.

## Finger, mouse and remote control

| Read | True when |
| --- | --- |
| `capabilities.touch` | There is a touch screen |
| `capabilities.hover` | A pointer can stay above an element, as a mouse does |
| `capabilities.precisePointer` | The pointer is exact, as a mouse is |
| `capabilities.keyboardNav` | A keyboard is connected |

The components use these values. A tooltip, for example, shows on hover with
a mouse. It does not show with a finger. Thus, do not put necessary text in a
tooltip.

Do not put a function only behind hover. A finger cannot hover. Give the
same function a button or a long press.

A TV has a remote control, and a computer has a keyboard. For both, add
focus navigation one time, at the window:

```tsx
import { Button, createFocusNav, Window } from "@solidrt/components"
import { render } from "@solidrt/core"

function App() {
  let nav = createFocusNav()
  return (
    <Window {...nav.handlers}>
      <Button>First</Button>
      <Button>Second</Button>
    </Window>
  )
}

render(() => <App />)
```

Then the arrow keys, Tab, a gamepad and the remote control move the focus
between the components. Enter and the south button of a gamepad select. Escape
and the east button go back.

## Functions that a device does not have

Not all devices can share a file or have a camera. Ask before you show the
button:

```tsx
import { availability, Show } from "@solidrt/core"
import { Button } from "@solidrt/components"

async function share() {
  try {
    await navigator.share({ text: "My reading list" })
  } catch (error) {
    let name = (error as Error).name
    // The user closed the sheet, or the device has none.
    if (name !== "AbortError" && name !== "NotSupportedError") throw error
  }
}

function ShareButton() {
  return (
    <Show when={availability("share") !== "unavailable"}>
      <Button onPress={share}>Share</Button>
    </Show>
  )
}
```

The answer can also be `"unknown"`. Then show the button. Hide it only for
`"unavailable"`.

`permission("camera")` tells what the user permits: `"granted"`, `"denied"`
or `"prompt"`. With `"prompt"`, the system asks the user when you open the
camera. The call throws an error if `uses.camera` is `false` in
`package.json`.

## Try the sizes on your computer

Keep `bun run dev` open. Then open one more window with the size of a phone:

```sh
bun run client --client 1 --size 390x844
```

`--client 1` gives this window its own storage. Two windows cannot use the
same storage.

All windows load the app again when you save. In a test, the third argument
sets the size: `{ size: [390, 844] }`.

A window with the size of a phone does not show all problems. Before you
share the app, use it on a real phone, with your finger.

## Next steps

- [Test your app](/guides/testing/): test the app at two sizes.
- [Pack and share your app](/guides/shipping/): make a file for each
  device.
