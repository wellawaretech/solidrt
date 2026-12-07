# Building for Android

## Prerequisites

### Java (via mise)

```bash
mise use java@24
```

Gradle 9.x requires Java 21-24. Java 25+ is not supported.

### Android SDK

On Arch Linux, install the base SDK:

```bash
yay -S android-sdk
```

This installs to `/opt/android-sdk`. Individual components must be installed via `sdkmanager` (with `sudo` since the directory is root-owned):

```bash
sudo sdkmanager "platforms;android-36"
sudo sdkmanager "build-tools;36.1.0"
sudo sdkmanager "ndk;29.0.14206865"
```

### Environment variables

```bash
export ANDROID_HOME=/opt/android-sdk
export PATH=$ANDROID_HOME/cmdline-tools/latest/bin:$PATH
```

## Building

```bash
cd engine/android-project
./gradlew assembleDebug
```

Gradle 9.6.0 is downloaded automatically by the wrapper on first run.

The APK is output to `app/build/outputs/apk/debug/app-debug.apk`.