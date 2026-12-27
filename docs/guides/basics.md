# Basics

This guide shows how to make an app, run it, change it, and pack it into
one executable file. It takes approximately five minutes.

Before you start, install [Bun](https://bun.com/). The project contains all
other necessary software. SolidRT runs on these systems:

- Linux (x64 and arm64).
- macOS (Apple silicon).
- Windows (x64).

## 1. Make a project

```sh
bun create solidrt my-app
cd my-app
```

A picker asks which extensions the app uses. For this guide, push enter.
You then get [Core](/core/), which is in all SolidRT apps. Later, you can
add extensions as usual dependencies. To select them without the picker,
use `--with`, for example `--with router,components`.

The command also installs the dependencies. Thus, you do not do a separate
install step.

## 2. Run the app

```sh
bun run dev
```

This command starts the dev server. It also opens a native window that
connects to the server. Keep the server and the window open. The server
monitors your source files. When a source file changes, the window loads
the app again.

## 3. Change the app

Open `src/index.tsx`. This file contains all of the app:

```tsx
import {
  render,
  createLinearGradient,
  createSignal,
  createTap,
  safeArea,
  windowSize,
  Logo,
} from "@solidrt/core"

// Sizes as a part of the window's shorter side, so the screen fits a phone
// in both orientations.
const LOGO_SIZE = 0.4
const TITLE_SIZE = 0.06

function App() {
  let backgroundColor = createLinearGradient(0, 0, 1, 1, [
    { offset: 0, color: "#080b16" },
    { offset: 1, color: "#1d2a52" },
  ])
  let shortSide = () => Math.min(windowSize().width, windowSize().height)

  let [taps, setTaps] = createSignal(0)
  let tap = createTap({ onTap: () => setTaps(n => n + 1) })

  return (
    <window title="The Solid Runtime">
      <d-rect color={backgroundColor} />
      <view
        flex={1}
        gap={20}
        alignItems="center"
        justifyContent="center"
        paddingTop={safeArea().top}
        paddingBottom={safeArea().bottom}
        paddingLeft={safeArea().left}
        paddingRight={safeArea().right}
      >
        <Logo size={shortSide() * LOGO_SIZE} animation="once" />
        <text fontSize={shortSide() * TITLE_SIZE} color="#ccc">The Solid Runtime</text>
        <view ref={tap.ref} {...tap.handlers} padding={12} cursor="pointer">
          <d-rect color={tap.pressed() ? "#2b5696" : "#3f5494"} radius={8} />
          <text fontSize={18} color="#fff">{`Taps: ${taps()}`}</text>
        </view>
      </view>
    </window>
  )
}

render(() => <App />)
```

The app has these parts:

- A `<window>` root.
- A gradient behind all other content.
- A column in the center. The column does not go behind the notch.
- A logo and a title. Their sizes come from the size of the window. Thus,
  they fit a phone and a desktop window.
- A button. `createTap` finds the taps. Each tap changes the signal `taps`,
  and the text that reads the signal changes with it.

Change the title and save the file. The same window loads the app again and
shows the change.

## 4. Pack the app

First, give the app an id that does not change. The last part of the id is
the name of the output file. On Android, the id is the package name. The
app's storage also uses the id as its key. In `package.json`, replace the
`null` value of `appId`:

```json
"solidrt": {
  "appId": "com.example.myapp",
  ...
}
```

Then run this command:

```sh
bun run pack
```

This command writes `dist/myapp` (`dist/myapp.exe` on Windows). This is
one executable file that contains
the runtime and your app. Run it as you run other programs. To make an
Android APK, use `bun run pack --apk`. An APK must have an `appId` with a
minimum of two parts, as in the example. The
[sol pack](/tools/pack/) reference gives more data about the icon, the
features that the app uses, and the other outputs.

## Next steps

- [Dev loop](/guides/dev-loop/): change how the app responds to input, and
  run it on your phone. This guide also shows more about the edit, save and see
  loop.
- [Build a small app](/guides/first-app/): make a reading list with a
  search and a database.
- Do you know a different framework? These guides compare it to SolidRT:
  [Coming from HTML](/guides/coming-from-html/),
  [Coming from React](/guides/coming-from-react/),
  [Coming from Expo/React Native](/guides/coming-from-react-native/) and
  [Coming from Electron](/guides/coming-from-electron/).
- [Core](/core/): the elements, layout, input, and how reactive props get
  to native nodes.
