# sol pack

{{ usage pack }}

This command makes one executable file from your app. It bundles the app,
compiles the bundle to bytecode, and adds the result to the runner. The options
select a different form:

| Option | Output | Default path |
| --- | --- | --- |
| no option | one executable file | `dist/<name>` |
| `--folder` | a folder with the runner, the manifest, the bundle and the assets | `dist/pack/` |
| `--app` | the app without a runner | `dist/<name>.solapp` |
| `--apk` | one Android APK for each Android target | `dist/<name>-<abi>.apk` |
| `--ios --simulator` | an iOS app bundle for the simulator | `dist/<name>.app` |

`<name>` is the last segment of the `appId`. By default, each output goes into
the `dist/` folder, which git ignores. It never goes next to the source files.
`--output` selects a different path. With `--apk`, the command adds the ABI to
the name that you give: `app.apk` becomes `app-<abi>.apk`.

You can use only one of these options at a time.

`--flux` packs a script for the [Flux runtime](/runtime/) alone. It makes one
executable file, `dist/<script name>`, in the folder of the script. You cannot
use it together with `--folder`, `--app`, `--apk` or `--ios`.

Every form ships the assets as [sol assets](../assets/docs.md) builds them. A
converted file has the path of its source. A file that a conversion consumed
does not ship.

## Options

{{ options pack }}

| Option | Description |
| --- | --- |
| `-o, --output <name>` | The path of the output. |
| `-m, --minify` | Makes the bundle smaller. |
| `--folder` | Makes a folder and not one file. |
| `--app` | Makes a `.solapp` file. Refer to [The app without a runner](#the-app-without-a-runner). |
| `--apk` | Makes APKs. Refer to [Android](#android). |
| `--ios --simulator` | Makes an iOS app bundle. Refer to [iOS simulator](#ios-simulator). |
| `-f, --flux` | Packs a script for the Flux runtime alone. The entry must be a `.ts` or `.js` file. |
| `--project` | Uses the file as the entry of the project in the current folder. |
| `--file` | Uses the file alone and ignores the project in the current folder. |

## The app without a runner

`--app` writes one `<name>.solapp` file. It contains the manifest, the bytecode
and the assets. Any `solidrt` runner of the same version can run it with
`solidrt <file>.solapp`. The file is the same for all platforms. The command
does not change the runner, so a signed runner stays signed. The CLI ships the
[console](../console/docs.md) in this form.

## Android

`--apk` writes APKs that you can install. You do not need the Android SDK. The
command makes one APK for each Android target of the project. The targets are
the `@solidrt/android-<abi>` dev dependencies. The first time, the command asks
which targets to add.

For each target, the command copies the runner APK of the target and changes
the copy:

1. It writes the application id (from the `appId`) and the label.
2. It adds the `.solapp` file of the app.
3. It aligns the APK and signs it with a fixed development key.

Thus, you can install the APK on a device immediately. To publish the app, you
will need a real key. Player.dev is signed with the same development key. Thus,
Player.dev and every APK that sol signs have the same signer.

The runner starts the app directly, with no player and no dev server. Every
`@solidrt/android-<abi>` package contains the runner APK. In a checkout of the
repository, `make android-runtime` builds it. If a target has no runner APK,
the command skips the target and prints a note.

`sol android --apk` packs and installs in one step.

## iOS simulator

`--ios --simulator` writes an iOS app bundle for the simulator. You need a Mac
with Xcode. This is a preview.

The base is the runner of the dev dependency `@solidrt/ios-arm64-sim` of the
project. If the project does not have it, the command asks if it must add it.

A project with its own runtime can pack its own runner. Build the runtime for
the simulator first, with `make -C runtime ios-runtime`. Without that build,
the command packs the standard runner. An app that imports a module of its own
runtime needs the build. The frameworks still come from the dependency.

The command puts the pack folder into the bundle, next to the runner. The
runner starts it, with no player and no dev server.

- **Identifier.** The bundle identifier is the `appId`. iOS permits only
  letters, digits, hyphens and periods. Thus, the command refuses an `appId`
  with an underscore.
- **Version.** The version is the `version` of the package. It must be one to
  three numbers with periods between them.
- **Icon.** `assets/icon.png` becomes the icon of the app. The command scales
  it to 1024 x 1024 and compiles it into an asset catalog.
- **Signature.** The bundle is signed ad hoc, which the simulator accepts.

To install the bundle, run `xcrun simctl install booted dist/<name>.app`. A
pack for a device needs the signature of your Apple team. It is not available
yet.

## Settings

Set an `appId` in the `solidrt` key of package.json before you distribute the
app, and do not change it later. The storage folder of the app gets its name
from the `appId`. If you do not set it, `pack` uses a default from the name of
the package and prints a warning.

The top level of the `solidrt` key tells what the app is and what it uses. The
terms are the same for all platforms. The `android` group contains what only
Android needs:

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
  "discovery": ["_mygame._tcp"],
  "backup": false,
  "android": {
    "versionCode": 1,
    "permissions": ["com.android.vending.BILLING"]
  },
  "background": "src/background.ts",
  "runtime": "runtime/dist"
}
```

### windowSize

`windowSize` is the size of the desktop window when it opens. The unit is the
logical point, as in `windowSize()`. The window has the same size at every
display scale.

`sol run` opens the local client at this size. `--size` has priority over it.
Android and the TV ignore the setting, because the app fills the screen there.

The runtime does not limit the size. If the size is larger than the display,
the runtime still asks the OS for that size, and the window manager decides. To
change the size while the app runs, declare `<window size>`.

### background

`background` is the path of the background entry of the app, relative to the
project. The background entry is plain TypeScript that uses the flux modules.
It has no Solid and no window.

On each wake, the runtime runs the entry in its own JavaScript engine. The
entry gets the `wake` event from `sol:events`.

`pack` bundles and compiles the entry, and puts it in the pack as
`background.fluxbc`. The manifest lists it as `background`. Without this key,
the app has no background entry, and a wake runs no code.

`sol run` does not send the background entry to a client. To test the entry on
the desktop, start the runtime with `--windowless`. Refer to "Run a program" in
the runtime docs.

### runtime

A project can build a custom runtime. This is a cargo project over lattice with
the native modules of the project. Refer to "Native code" in the runtime docs.
`runtime` is the folder with the binaries of that runtime. The folder has the
same layout as the `dist/` folder of a checkout of the repository.

`pack`, `run`, `android` and `test` look for the app runtime in this folder
first. This applies to `solidrt`, `solidrt-go` and the Android APKs. For a
target that the project did not build, they use the standard binary.

The command makes the APKs from the standard ones, and puts the `.so` files of
the project in them. Thus, the project never contains the Android shell. The
Player that it makes has the id `<appId>.player` and the label
`<displayName> Player`. It is a separate app next to the standard Player. For
this reason, the `appId` of a project with a runtime must be a valid Android
application id. `sol init --runtime` sets one.

### The icon

`assets/icon.png` is the foreground of the Android launcher icon.
`iconBackground` is the color behind the transparent parts of the icon. It is
the background layer of the adaptive icon. It is also the color of the splash
screen on Android 12 and later. The splash screen shows the icon on this color
until the first frame of the app.

Draw the picture up to the edges of the file. Do not add the margin for the
safe zone of the adaptive icon, because the APK adds it:

- The APK adds a margin of 22.5% on each side. Thus, the side of the file
  becomes 59.4dp of the 108dp icon.
- Every launcher mask keeps a circle of 66dp. The radius of this circle is
  0.555 of the side of the file. No mask cuts the picture inside this circle.
  A mask can cut the corners of the file.
- A file that already has the margin of the 108/66dp rule gets the margin two
  times. Its picture shows at about half the size.

Use a square file of at least 238 px (59.4dp at xxxhdpi). The store listing in
the Play Console needs its own PNG icon of 512x512. `pack` does not make it.

### uses

`uses` tells what the app uses. Its names are the same on all platforms. Almost
all names are on by default. Thus, a packed app can do the same things that it
did in the player. Two names are off by default:

| Name | Why it is off | When to set it to `true` |
| --- | --- | --- |
| `exact-wake` | Android denies its permission (`SCHEDULE_EXACT_ALARM`) by default, and Google Play asks for a reason for it. | only when the app must wake at the exact time, for example for a reminder at a set minute, or in a calendar |
| `alarm` | Android 14 gives its permission (`USE_FULL_SCREEN_INTENT`) by default only to alarm and call apps, and Google Play examines it. | in an alarm clock, together with `exact-wake` |

A new project lists all the names. To drop a name, set it to `false`
(`"camera": false`) or delete its line. To add `exact-wake` or `alarm`, set it
to `true`.

Each packer changes a name that is on into the declaration of its platform. The
runner declares no permission of its own. The app can only ask for a permission
that the APK declares.

The manifest also contains the names that are on. The runtime removes a dropped
name from `Flux.capabilities`, so the app sees the same list on all platforms.
`Flux.permission` does not have a dropped name either: a read of it throws a
`TypeError`.

The Android packer and the iOS packer (for the simulator) are available now.
The other columns show what each packer will declare when it is available. On
iOS, the texts that ask for the camera, the microphone and the local network
name the app: `<displayName> uses the camera.` iOS asks for the local network at
the first connection to an address there. That connection can fail before the
user answers, so an app must let the user try again.

| Name | Android | iOS and macOS | Windows (MSIX) | Flatpak | Snap |
|---|---|---|---|---|---|
| `camera` | `CAMERA` | `NSCameraUsageDescription`; sandbox `com.apple.security.device.camera` | `webcam` | camera portal | `camera` plug |
| `microphone` | `RECORD_AUDIO` | `NSMicrophoneUsageDescription`; sandbox `com.apple.security.device.audio-input` | `microphone` | `--socket=pulseaudio` | `audio-record` plug |
| `haptics` | `VIBRATE` | nothing | nothing | nothing | nothing |
| `internet` | `INTERNET` | `NSLocalNetworkUsageDescription`; sandbox `com.apple.security.network.client` | `internetClient` | `--share=network` | `network` plug |
| `wake` | `RECEIVE_BOOT_COMPLETED` | iOS `UIBackgroundModes` `fetch` and `BGTaskSchedulerPermittedIdentifiers` (later); macOS nothing | nothing | nothing | nothing |
| `exact-wake` | `SCHEDULE_EXACT_ALARM` | nothing | nothing | nothing | nothing |
| `notify` | `POST_NOTIFICATIONS` | iOS nothing (the app asks for the `UNUserNotificationCenter` authorization when it runs); macOS nothing | nothing | nothing | nothing |
| `alarm` | `USE_FULL_SCREEN_INTENT` | iOS the AlarmKit entitlement (later); macOS nothing | nothing | nothing | nothing |

### discovery

`discovery` is the list of the service types that the app announces and finds
on the local network, with `flux:discovery`. Refer to
[Services on the local network](/runtime/#services-on-the-local-network).

The manifest contains the list. The runtime rejects a type that is not in it,
on all platforms. Without the key, `Flux.availability("discovery")` is
`"unavailable"`. A list with `"internet": false` in `uses` is an error.

| Platform | Declaration |
| --- | --- |
| iOS and macOS | `NSBonjourServices`, with each type, and `NSLocalNetworkUsageDescription` |
| Flatpak | `--system-talk-name=org.freedesktop.Avahi` |
| Snap | `avahi-control` plug |
| Android and Windows | nothing |

### android

| Key | Meaning |
| --- | --- |
| `android.permissions` | more `<uses-permission>` names, for example for billing, push or a vendor. Write the full name of each permission. |
| `android.versionCode` | the number that puts updates in order. Increase it for each update, and never decrease it. |

The `versionName` of the APK is the `version` of the package.

### backup

The data of a packed APK stays on the device:

- The APK is not debuggable. Thus, `adb shell run-as` cannot read its files.
- A cloud backup copies nothing from the app. A transfer to a different device
  also copies nothing.

With `backup: true`, the OS can back up the `data/` folder of the app. This
folder contains the sqlite databases and the files that the app writes with
`file()`. The fetch cache, the logs and the p2p identity are never in the
backup.

## Links into the app

The `appId` is also the scheme of the links into the packed app. For example,
`com.example.app://settings` opens the app. On a cold start, the app reads the
link from `env.launchLink`. While the app runs, `onLink` gets the link.

- **Android.** The APK declares the scheme in its manifest.
- **Linux and Windows.** The executable registers itself when the app calls
  `registerProtocolHandler()`. When the OS starts a second instance with a
  link, this instance gives the link to the first one and exits.
- **macOS and iOS.** The packed app does not declare the scheme yet. Thus,
  these links do not open it. On macOS, `registerProtocolHandler()` throws an
  error.
