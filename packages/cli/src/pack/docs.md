# sol pack

{{ usage pack }}

Bundles, compiles to bytecode and appends the result to the runner as one
standalone executable; `--folder` writes the flat runner + manifest +
bundle + assets folder to `dist/pack/` instead. `--flux` packs a script for
the bare [Flux runtime](/runtime/).

Every form ships the assets as [sol assets](../assets/docs.md) builds them:
a converted file under its source's path, and nothing a conversion
consumed.

One output rule: every deliverable defaults into the gitignored `dist/`
build root - the executable, `.solapp` and `.apk` as `dist/<name>` files
named by the appId's last segment (an APK also by its ABI), flow folders (`pack/`, `render/`,
`bundle/`) below it - never next to the sources. `--output` overrides.

`--app` writes the app alone, without a runner: one `<name>.solapp` holding
the manifest, the bytecode and the assets, which any `solidrt` runner of the
same version runs as `solidrt <file>.solapp`. The runner is used in place,
so a signed runner stays signed; the file is platform-independent. This is
how the CLI ships the [console](../console/docs.md).

`--apk` writes installable Android APKs, with no Android SDK on the
machine: one per Android target the project has (its
`@solidrt/android-<abi>` dev dependencies; the first time, a picker asks
which to add), as `dist/<name>-<abi>.apk`. For each, a copy of the target's
runner APK is patched in place - application id (from `appId`) and label
rewritten, the `.solapp` payload added - then re-aligned and re-signed with
a fixed development key, so the result sideloads out of the box
(publishing will need a real key). It is the key Player.dev is signed
with, so Player.dev and every APK sol signs share one signer. The runner
boots the payload directly - no player, no dev server. Every
`@solidrt/android-<abi>` package carries
it; in a checkout, `make android-runtime` stages it, and a target with no
runner staged is skipped with a note. `sol android --apk` packs and
installs in one step.

`--ios --simulator` writes an iOS app bundle for the simulator, as
`dist/<name>.app`, on a Mac with Xcode (a preview). The base is the runner
of the project's `@solidrt/ios-arm64-sim` dev dependency; a project
without it is asked to add it. A project with its own runtime packs its
own runner when the runtime is built for the simulator (`make -C runtime
ios-runtime`); the frameworks come from the dependency. The pack folder goes into the bundle next
to the runner, which boots it, with no player and no dev server. The
bundle identifier is `appId`, which iOS allows only letters, digits,
hyphens and periods in: an `appId` with an underscore is refused. The
version is the package `version`, one to three dotted numbers.
`assets/icon.png` becomes the app icon, scaled to 1024 x 1024 and
compiled into an asset catalog. The bundle is signed ad hoc, which the
simulator accepts. Install it with `xcrun simctl install booted
dist/<name>.app`. A pack for a device needs the signature of your Apple
team, and is not available yet.

Set a stable `appId` in the `solidrt` key of package.json before
distributing (it keys the app's storage folder); `pack` warns while it is
defaulted from the package name.

What the app is and intends sits at the top level of that key, in
platform-neutral terms; the `android` group holds what only Android needs:

```json
"solidrt": {
  "appId": "com.example.app",
  "windowSize": { "width": 900, "height": 600 },
  "icon": "./assets/icon.svg",
  "iconBackground": "#1a1a1a",
  "uses": {
    "camera": true,
    "microphone": true,
    "haptics": true,
    "internet": true,
    "wake": true,
    "exact-wake": false,
    "notify": true,
    "alarm": false
  },
  "backup": false,
  "android": {
    "versionCode": 1,
    "permissions": ["com.android.vending.BILLING"]
  },
  "background": "src/background.ts",
  "runtime": "runtime/dist"
}
```

`windowSize` is the size the desktop window opens at, in logical points:
the unit `windowSize()` reports. The window has the same size at every
display scale. `run` opens the local client at this size, and `--size`
wins over it. Android and the TV ignore it, because the app is the whole
screen. The size is not clamped: a size larger than the display goes to
the OS as asked, and the window manager decides. To change the size while
the app runs, declare `<window size>`.

`background` is the path of the background entry of the app, relative to
the project. The background entry is plain TypeScript over the flux
modules: no Solid and no window. On each wake, the runtime runs it in a
JavaScript engine of its own, and the entry gets the `wake` event from
`sol:events`. Pack bundles the entry, compiles it, and puts it in the pack
as `background.fluxbc`. The manifest lists it as `background`. Without the
key, the app has no background entry, and a wake runs no code. `run` does
not push the background entry to a client. To test the entry on the
desktop, start the runtime with `--windowless` (see the runtime docs, "Run
a program").

`runtime` names the project's own runtime binaries, when the project builds
a custom runtime (a cargo project over lattice with the project's native
modules; see the runtime docs, "Native code"): a directory in the same
layout as a checkout's `dist/`. `pack`, `run`, `android` and `test` take the
app runtime from there first, `solidrt`, `solidrt-go` and the Android APKs
alike, and fall back to the stock binary for a target the project did not
build. The APKs are derived from the stock ones with the project's `.so`
files swapped in, so the project never carries the Android shell; the
derived Player is `<appId>.player` labelled "<displayName> Player", its
own app beside the stock Player, which is why a project with a runtime
needs `appId` to be an Android application id (`sol init --runtime` sets
one).

`iconBackground` is the ground behind the icon's transparent foreground
(the adaptive icon's background layer behind `assets/icon.png`), and the
color of the Android 12+ splash, which shows the icon on it until the
app's first frame.

`assets/icon.png` is the Android launcher icon's foreground. Draw the art
edge to edge: do not pad it for the adaptive icon's safe zone. The APK
insets the file by 22.5% on each side, so its side becomes 59.4dp of the
108dp icon. The 66dp circle that every launcher mask keeps has a radius of
0.555 of the file's side, so art inside that circle is never cut, and the
file's corners can be. A file padded to the 108/66dp rule gets the padding
twice and shows at about half the size. Use at least 238 px square (59.4dp
at xxxhdpi). The Play Console store listing needs its own 512x512 PNG icon;
pack does not make it.
`uses` tells what the app uses. Its names are the same on all platforms.
Almost all names are on by default, so a packed app can do the same things
that it did in the player. `exact-wake` is off by default: Android denies
its permission (`SCHEDULE_EXACT_ALARM`) by default, and Google Play asks
for a reason for it. Set it to `true` only when the app must wake at the
exact time (a reminder at a set minute, a calendar). `alarm` is off by
default: Android 14 gives its permission (`USE_FULL_SCREEN_INTENT`) by
default only to alarm and call apps, and Google Play examines it. An
alarm clock sets `exact-wake` and `alarm` to `true`. The scaffold lists
all the names. To drop a name, set it to `false` (`"camera": false`) or
delete its line. To add `exact-wake` or `alarm`, set it to `true`. Each packer changes a
name that is on into the declaration of its platform. The runner declares
no permission of its own, and the app can only ask for a permission that
the APK declares. The manifest also holds the names that are on. The
runtime removes a dropped name from `Flux.capabilities`, so the app sees
the same list on all platforms. A dropped name also does not get to
`Flux.permission`: a read of it throws a `TypeError`.

The Android packer and the iOS packer (for the simulator) are available
now. The other columns show what each packer will declare when it is
available. On iOS, the camera and microphone purpose strings name the app:
"<displayName> uses the camera."

| Name | Android | iOS and macOS | Windows (MSIX) | Flatpak | Snap |
|---|---|---|---|---|---|
| `camera` | `CAMERA` | `NSCameraUsageDescription`; sandbox `com.apple.security.device.camera` | `webcam` | camera portal | `camera` plug |
| `microphone` | `RECORD_AUDIO` | `NSMicrophoneUsageDescription`; sandbox `com.apple.security.device.audio-input` | `microphone` | `--socket=pulseaudio` | `audio-record` plug |
| `haptics` | `VIBRATE` | nothing | nothing | nothing | nothing |
| `internet` | `INTERNET` | sandbox `com.apple.security.network.client`; iOS nothing | `internetClient` | `--share=network` | `network` plug |
| `wake` | `RECEIVE_BOOT_COMPLETED` | iOS `UIBackgroundModes` `fetch` and `BGTaskSchedulerPermittedIdentifiers` (later); macOS nothing | nothing | nothing | nothing |
| `exact-wake` | `SCHEDULE_EXACT_ALARM` | nothing | nothing | nothing | nothing |
| `notify` | `POST_NOTIFICATIONS` | iOS nothing (the app asks for the `UNUserNotificationCenter` authorization when it runs); macOS nothing | nothing | nothing | nothing |
| `alarm` | `USE_FULL_SCREEN_INTENT` | iOS the AlarmKit entitlement (later); macOS nothing | nothing | nothing | nothing |

`android.permissions` adds fully qualified `<uses-permission>` names
beyond those (billing, push, vendor).
`android.versionCode` orders updates and must only ever grow; `versionName`
is the package `version`.

A packed APK keeps its data on the device: it is not debuggable (no `adb
shell run-as` into its files), and neither cloud backup nor device-to-device
transfer copies anything out of it. `backup: true` lets the OS back up the
app's `data/` folder (sqlite, `file()` writes); the fetch cache, logs and the
p2p identity stay out either way.

The appId is also the scheme the packed app answers to: a link like
`com.example.app://settings` opens it (`env.launchLink` on a cold start,
`onLink` while it runs). The APK declares the scheme in its manifest; a
desktop executable registers itself when the app calls
`registerProtocolHandler()`, and a second instance the OS starts with a link
hands the link to the running one and exits.
