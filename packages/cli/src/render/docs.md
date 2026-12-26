# sol render

{{ usage render }}

This command runs the app without a window and writes its frames as image
files. If you give a recorded script, the command replays it. Use the command
to make a video, or screenshots that are always the same.

The computer does not need a display. The GL context comes from the offscreen
driver of SDL. Where that driver cannot run without a display, SolidRT makes
its own EGL pbuffer. The renderer draws the frames into its own framebuffer,
which has the size of the render.

```sh
sol run --capture session.json
sol render --script session.json --fps 60 --duration 5
sol render --settle --strict --size 480x640 --duration 1 --fps 2
```

## Options

{{ options render }}

| Option | Description |
| --- | --- |
| `-o, --output <dir>` | The folder for the frames, which are PNG files. Refer to [The frames](#the-frames). |
| `--size <WxH>` | The size of a frame in physical pixels. The default is 1280x720. |
| `--fps <N>` | The number of frames per second. The default is 60. |
| `--duration <N>` | The duration in seconds. It can have a fraction. The default is 1. |
| `--script <file>` | A recorded script to replay. |
| `--link <link>` | Starts the app at a link. Refer to [Start at a link](#start-at-a-link). |
| `--settle` | Waits until the app is at rest before the first frame. |
| `--strict` | Makes the render fail when the app logs an error. |
| `--seed <n>` | Gives `Math.random()` a different sequence. The default is 0. |
| `-c, --client <N>` | The client number. Each number has its own data. The default is 0. |
| `--data-root <dir>` | The folder with the data of the local clients. The default is `~/.solidrt/clients`. |
| `--project` | Uses the file as the entry of the project in the current folder. |
| `--file` | Uses the file alone and ignores the project in the current folder. |
| `-- <args...>` | Everything after `--` goes to the app as its arguments. |

## Time

A render does not use the real time. The time is the frames, as in an app
test:

- A timer fires with the frame that its time falls in.
- `performance.now()` returns 0.
- The calendar starts at 2000-01-01T00:00:00Z and moves with the frames.
- `Math.random()` has a fixed seed. `--seed <n>` gives a different sequence.

Thus, two renders of one app write the same frames.

## Wait until the app is at rest

`--settle` runs the app until it is at rest, and then writes the first frame.
An app is at rest when all of these are true:

- All the work that the app started is complete, for example a fetch, a file
  read or a query.
- No timer is due.
- The app demands no frame. Thus, a transition that starts at the mount is
  complete.

App time passes while the app comes to rest. The frames start from that time.

Some apps never come to rest, because of a frame callback that never stops or
an animation that repeats. For such an app, the render fails after 5000 ms of
app time. The error names what still demanded frames. Render such an app
without `--settle`.

## Errors

`--strict` makes the render fail when the app logs an error. This includes an
error that the runtime contained. Thus, a scene that throws while it builds
does not pass as an empty frame.

Without `--strict`, exit code 0 means only that the command wrote every frame.

## Start at a link

`--link <link>` starts the app at a link (`env.launchLink`). An app with a
router then renders the screen that the link names. Use this to make one
screenshot for each screen, for documentation or to find visual changes.

## Record a script

`--capture` of `sol run` records the key events of the connected clients in a
script. It does not record pointer input yet.

## The frames

`--size` is the size of the output in physical pixels. The layout runs at
exactly that size. Thus, the frames are the same on every computer.

Each frame comes after a frame callback. Frame k shows the app after its
(k+1)th `onFrame` call, at time (k+1)/fps. The command draws the state before
the first callback, but does not write it.

Each render writes its frames to a new folder,
`renders/<app>-<YYYY-MM-DD-HHMMSS>/`, and prints the path. The frames are PNG
files with a number: `frame-000000.png`, `frame-000001.png`. The folder is in the
folder where you run the command. `<app>` is the last segment of the `appId`.
The time is the local time when the render started. A render never deletes the
frames of a different render, and never writes into its folder.

`--output <dir>` selects a different folder. That folder must be empty, or must not
exist.

## What the app gets

- **Files.** The command puts the bundle, the isolates and the assets in
  `.solidrt-data/render/`. Every render deletes this folder first, so do not
  keep files there. The assets are the output of
  [sol assets](../assets/docs.md).
- **Fonts.** The app has the default fonts of the runtime. The fonts of the
  project (`solidrt.fonts` in package.json) have priority over them. Thus, the
  text has the same fonts as with the dev server.
- **Data.** The app uses the same sandbox as with a dev client. The options
  `--data-root` and `--client` have the same defaults as in `sol run`. Thus, the
  frames show the state that a dev session made.
