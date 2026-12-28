# Pack and share your app

This guide makes files that other people can use. One command makes a
program for the computer, or an APK for Android.

## 1. Give the app its identity

Open `package.json`. Find the `solidrt` key and set these values. Add
`version` above the key:

```json
"version": "1.0.0",
"solidrt": {
  "appId": "com.example.readinglist",
  "displayName": "Reading List",
  "windowSize": { "width": 480, "height": 800 },
  "icon": "./assets/icon.svg",
  "iconBackground": "#1a1a1a"
}
```

| Key | Use |
| --- | --- |
| `version` | The version that Android shows |
| `appId` | The unique name of the app. It gives the storage folder, the Android package, and the scheme of links. The last part is the name of the packed file |
| `displayName` | The name that the user sees |
| `windowSize` | The size of the window at the start, on a computer |
| `icon` | The icon in the dev window and in the player, an SVG file |
| `iconBackground` | The color behind the icon, on Android |

Use a domain name of your own for the `appId`. Do not change the `appId`
after you share the app. A new `appId` makes a different app, and the data of
the user stays with the old one.

## 2. Set the icon

A new project has two icon files in `assets/`. Replace both:

- `icon.svg` is for the dev window and the player. A packed file for a
  computer has no icon yet.
- `icon.png` is for Android. Make it square, with a side of 238 pixels or
  more. Draw to the edges of the picture. Do not add an empty border.
  Android cuts the corners.

## 3. Tell what the app uses

The `uses` key, in the `solidrt` key, lists the functions of the device that
the app can use. The packed app asks the system only for these. Set the names
that you do not use to `false`. The reading list needs only `internet`:

```json
"uses": {
  "camera": false,
  "microphone": false,
  "haptics": false,
  "internet": true,
  "wake": false,
  "exact-wake": false,
  "notify": false,
  "alarm": false
}
```

If the app uses `flux:discovery`, also list its service types in the
`discovery` key. Refer to [`sol pack`](/tools/pack/#discovery).

## 4. Pack for a computer

```sh
bun run pack
```

The result is one file, `dist/readinglist`. On Windows, it is
`dist/readinglist.exe`. It holds the app, the assets and the runtime. The
user installs nothing else, and there is no installer.

The command packs for the computer that you use. To make a file for Windows,
macOS and Linux, run the command on each of the three.

On Linux and macOS, a file that you send can lose the permission to run. The
user can set it again with `chmod +x readinglist`.

SolidRT does not sign these files yet. Windows can show a warning for a program
from an unknown source. macOS can refuse a file that comes from a different
computer.

## 5. Pack for Android

```sh
bun run pack --apk
```

You do not need the Android SDK. The first time, the command asks for the
type of device. For phones, select `arm64-v8a`. For many TVs, select
`armeabi-v7a`. There is one APK for each type, for example
`dist/readinglist-arm64-v8a.apk`.

To pack the app and install it on a connected device, run this command:

```sh
bun run android --apk
```

To share the app, send the APK file. The user must permit the installation
of apps from an unknown source.

The APK has a development signature. You can install it on any device, but
you cannot publish it on Google Play.

## 6. Make an update

1. Increase `version` in `package.json`.
2. Increase `versionCode` for Android. It is a whole number, and it must
   become larger with each update:

   ```json
   "android": { "versionCode": 2 }
   ```

3. Pack the app again and share the new file.

The data of the user stays. If the new version needs a different database
table, change the table when the app starts.

## Before you share it

- Run `bun run check` and `bun run test`.
- Start the packed file, not only the dev version. A packed app has its own
  storage, so you see what a new user sees.
- Install the APK on a real phone.

## What is not available

- Google Play and the App Store.
- Signatures and icons for programs on a computer.
- Packages for iOS devices. On a Mac with Xcode, `bun run pack --ios
  --simulator` makes an app for the iOS simulator.
- Updates that the app downloads itself.

## Next steps

- [Adapt to each screen](/guides/adapt/): use the app on a phone, a
  computer and a TV.
- [Build a custom runtime](/guides/custom-runtime/): make the file smaller,
  or add native code.
