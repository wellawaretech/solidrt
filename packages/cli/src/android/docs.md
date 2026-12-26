# sol android

{{ usage android }}

This command uses adb to start the SolidRT client on a connected Android
device or emulator. The client connects to the dev server of the project (or
file) in the current folder. `--port` selects a different local server.

If the client already runs, the command starts it again, so that it connects to
the server. Then the command waits a few seconds for the client to connect. It
prints the id of the client.

- **A device.** Start the server with `--lan`. Without it, the device cannot
  connect to the server.
- **An emulator.** The server does not need `--lan`. The emulator has a special
  address for the computer that it runs on.
- **No running server.** The client starts on its own and shows the player.
  With `--port`, the server must run.

## Options

{{ options android }}

| Option | Description |
| --- | --- |
| `--device <serial>` | Selects one device. Refer to [Select a device](#select-a-device). |
| `--port <N>` | Selects the dev server on this port of this computer. |
| `--env NAME=value` | Sets an environment variable for the client. You can use it more than one time. |
| `--install` | Installs the client again, also when it is up to date. |
| `--restart` | Stops the client and starts it again. Refer to [Restart the client](#restart-the-client). |
| `--apk` | Packs, installs and starts the app, not the client. Refer to [Install the app](#install-the-app). |
| `--force` | Uninstalls an app that blocks the installation, without a question. This deletes the data of that app. |
| `--census` | Measures the frames on the screen. Refer to [Measure the frames on the screen](#measure-the-frames-on-the-screen). |

You cannot use `--restart` together with `--apk`, `--install`, `--force`,
`--census` or an APK file. You cannot use `--apk` together with `--install` or
`--census`.

## Select a device

When more than one device is connected, the command asks which devices to use.
All of them are selected at first. Thus, if you only push Enter, the client
starts on every device.

`--device` selects one device by its serial number, or by the first characters
of it. They must match one device only. A script must use this option when more
than one device is connected.

## Set environment variables

`--env NAME=value` sets a variable in the environment of the client before the
client starts. You can use the option more than one time. It does the same as a
shell export for a client on the desktop. Use it for the settings of the
runtime, for example `SOLIDRT_CADENCE_HOLD=off` for a measurement. You do not
have to write an `am start` command.

## Restart the client

`--restart` stops the installed client and starts it again. The client then
connects to the server. This is a true cold start. A reload replaces only the
engine in the running process, and can hide a startup error.

`--restart` never installs or updates the client. If the device does not have
the client, the command fails.

The control API does the same restart with
`POST /__control__/android-restart`. Thus, a script can test how the app
starts.

## Install the client

If a device does not have the client, the command installs it first. The client
comes from the Android target of the project for the ABI of the device. A target
is a dev dependency, `@solidrt/android-<abi>`. It contains the client for that
ABI, and the runner that `sol pack --apk` uses as its base.

If the project has no target, the command first asks which devices the project
targets. It asks this before it looks for a device:

| Target | Devices |
| --- | --- |
| arm64-v8a | current phones and tablets |
| armeabi-v7a | older phones and many Android TVs |
| x86_64 | emulators and Chromebooks |

If the project has targets, but none for the ABI of the device, the command
offers to add the package for that ABI. The targets are normal dev dependencies.
To change them later, use `bun add -d` and `bun remove`.

The version of the installed client can be different from the version in the
package of the project. Then the command asks if it must update the client.
Thus, a client that you built and installed yourself stays until you agree to
the update. `--install` always installs the client again.

A device can refuse the installation for one of these reasons:

- The installed app is signed with a different key.
- The installed app is a newer version.

In these cases, you must uninstall the installed app first. This deletes the
data of that app. The command asks before it uninstalls the app. `--force`
uninstalls it without a question.

## Install the app

`--apk` uses the app and not the client. It packs the app with
[sol pack --apk](../pack/docs.md), which makes one APK for each target. On each
device, it installs and starts the APK for the ABI of that device. This app has
no development parts.

`sol android <file.apk>` installs and starts an APK that you already have.

## Measure the frames on the screen

`--census` starts nothing. It reads the record that the compositor of Android
keeps of the frames of the client (`dumpsys SurfaceFlinger --latency`). It
prints these figures:

- The intervals between the frames, in refreshes. This is the cadence that the
  screen showed.
- The p50 and the p90 of the intervals.
- The GPU span of each frame: the frameReady time minus the queue time. On a
  tiled GPU, this is the GPU work of the frame.

SolidRT uses these figures for every decision about frame pacing and paint
cost on Android. The compositor makes the record, so an error in a counter of
the runtime cannot change it.

These options are for `--census` only:

{{ options android }}

| Option | Description |
| --- | --- |
| `--clear` | Deletes the history before the measurement. |
| `--seconds <N>` | Waits this number of seconds before it reads the record. |
| `--layer <name>` | Selects a layer by a part of its name, to measure a different surface. |
| `--json` | Prints the figures as JSON. |

To measure one interaction, run `sol android --census --clear --seconds 5`.
Use the app during this time, by hand or with the control API. Without
`--clear` and `--seconds`, you get what is still in the short history of the
compositor.

In a project folder, the default is the layer of the packed app of the project.
If that app has no layer, or in a different folder, the default is the layer of
the client. The layer exists only while the app is on the screen. An app has
more than one layer, but only one of them has its frames. From the layers that
match, the command reads the one whose history contains frames. This was tested
on Android 12 and 17, which have different forms of the layer list.

## adb

adb is a system tool from the Android Platform Tools. SolidRT never ships it.
The command looks for adb in these places, in this order:

1. The PATH.
2. `$ANDROID_HOME`, then `$ANDROID_SDK_ROOT`.
3. `~/.solidrt/platform-tools`.

If adb is in none of these places and the command runs in a terminal, it offers
a download. The download is the platform-tools zip file from Google, about
15 MB. The files go into `~/.solidrt/platform-tools`. To uninstall them, delete
this folder.

In these cases, the command prints how to install adb on your operating system
instead:

- On Linux ARM, because the Linux build from Google is only for x86-64.
- When the command does not run in a terminal.
