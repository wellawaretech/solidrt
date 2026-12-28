# Release toolchain

Everything a release is built with, where it is pinned, who supports it and
until when. The rules are in CLAUDE.md ("Release toolchain"); the audit
check is in AUDIT.md. Update this file in the same commit as any bump.

Status as of 2026-12-25. "Out" is a rule violation to fix before the next
release; "At risk" ends support within three months.

## Pinned in the repository

| What | Version | Pinned in | Supported while | Status |
|---|---|---|---|---|
| Rust | 1.101.0 | `rust-toolchain.toml`, `packages/cli/runtime/rust-toolchain.toml` (custom runtimes) | Only the latest stable gets fixes (1.101.0, 2026-12-22) | OK |
| Bun | 1.5.0 | `.bun-version` | Only the latest release (1.5.0, 2026-12-18) | OK |
| Node (pack job) | 26.15.1 | `release.yml` `node-version` | Active LTS until 2027-10-20, end of life 2029-04-30 | OK |
| JDK | Temurin 21.0.13.1+2, written `21.0.13+1.2` (setup-java matches an exact Temurin build as `<version>+<patch>.<build>`) | `release.yml` `setup-java` | LTS, Temurin updates to at least 2029-12 | OK |
| Gradle | 9.9.4 | `lattice/android/gradle/wrapper/gradle-wrapper.properties` (with sha256), jar committed | Latest release of the current major (9.9.4) | OK |
| Android Gradle plugin | 9.5.3 | `lattice/android/build.gradle` | Latest stable only (9.5.3) | OK |
| Android SDK levels | compileSdk and targetSdk 36, build-tools 36.1.0, minSdk 26 | `lattice/android/app/build.gradle`; minSdk also `ANDROID_MIN_API` in `packages/cli/runtime/platform.mk` | Google Play takes a targetSdk up to a year behind the newest (37) | OK until 2027-08 |
| Android NDK | 30.0.16248370 (r30) | `lattice/android/app/build.gradle` `ndkVersion`, used by release.yml for the Rust side too | The latest stable (r30) and the current LTS | OK |
| cargo-ndk | 4.1.2 | `release.yml` | Latest release (4.1.2) | OK; its bindgen target misses the API level, which NDK r30 refuses (fixed upstream in ee7329a3, unreleased): `runtime.mk` sets the variable bindgen reads first. Drop that once a release has the fix |
| Xcode | 26.3, with the macOS and iOS SDKs it brings | `release.yml` and `ci.yml` `DEVELOPER_DIR`, `angle.yml` | Newest Xcode on the macos-15 image; Apple publishes no support window | Check Apple's latest at each release |
| ANGLE | 71dd013cb359, the ANGLE of Electron v45.7.0, built from source per platform (`scripts/build-angle.sh`), zips held to their sha256 | `ELECTRON_VERSION`, `ANGLE_REVISION` in `lattice/Makefile`; `ANGLE_WIN_SHA256`, `ANGLE_DARWIN_SHA256`, `ANGLE_IOS_SHA256` in its platform Makefiles; release `angle-71dd013cb359` | Electron supports its latest three majors (45, 44, 43): the ANGLE follows a supported one | OK; Electron ships no ANGLE libraries since 44, so every platform is built by `angle.yml` |
| Windows SDK (ANGLE's Windows build) | 10.0.28000.2270, Microsoft's offline ISO held to its sha256 | `WINDOWS_SDK_*` in `angle.yml` | The SDK Chromium's build at the pinned ANGLE asks for (`SDK_VERSION` in its `build/vs_toolchain.py`); Microsoft services the 28000 SDK (newest build 10.0.28000.3231) | OK; moves with the ANGLE revision, not on its own |
| MSYS2 packages (make, diffutils, nasm, zlib, unzip, libbz2) | exact files + sha256 | `.github/actions/windows-msys2-tools/action.yml` | Rolling: only the current package | OK at pin time; bump with the image |
| GitHub actions | commit SHA | every workflow | The latest release of each action | OK (dependabot, weekly) |
| Rust crates | exact `=x.y.z` | `Cargo.toml`, `Cargo.lock` | Maintained upstream (CLAUDE.md "Dependencies") | Audit per crate |
| russh (`forge::ssh`) | 0.67.1 | `forge/Cargo.toml`, `Cargo.lock` | The latest release only. One publisher, a named exception (`okf/done/flux-ssh.md`, "The library"). Its advisories: [RustSec](https://rustsec.org/packages/russh.html) and [GitHub](https://github.com/warp-tech/russh/security/advisories). Read the advisories of the `rsa` crate (0.10.0) with them | OK (0.67.1, 2026-12-22, has every published fix); bump at each advisory |
| SSH servers that the tests log in to (OpenSSH, Dropbear) | openssh-server 1:9.6p1-3ubuntu13.20, dropbear-bin 2022.83-4, from the Ubuntu archive as it was at 20261226T000000Z | `OPENSSH_VERSION`, `DROPBEAR_VERSION` in `.github/scripts/ssh-test-servers.sh`, `SNAPSHOT` in `.github/scripts/snapshot-apt.sh` | Ubuntu 24.04, to 2029-04. Only CI runs them, nothing of them ships | OK (the newest of 24.04 on 2026-12-26). The snapshot keeps a version that the live archive drops: bump it together with the versions of this row and the next |
| Avahi daemon that the discovery tests of ore talk to | avahi-daemon 0.8-13ubuntu6.3, from the same archive snapshot | `AVAHI_VERSION` in `.github/scripts/avahi-daemon.sh`, `SNAPSHOT` in `.github/scripts/snapshot-apt.sh` | Ubuntu 24.04, to 2029-04. Only CI runs it, nothing of it ships | OK (the newest of 24.04 on 2026-12-28) |
| JS packages | `bun.lock`, frozen | `bun install --frozen-lockfile` | Maintained upstream | Audit per package |
| Vendored C libraries | submodule commit | `.gitmodules` (libvpx, opus, opusfile, ogg, msdfgen, basis_universal) | Maintained upstream, on a released version | Audit per library |
| Intl locale data (icu4x-datagen) | icu4x-datagen 2.4.0 (ICU4X's version, `cargo install --locked`), CLDR 49.0.0, ICU export release-79.1rc, tzdb 2026e; output checked in at `forge/src/intl/data/` | `DATAGEN_VERSION`, `CLDR_TAG`, `ICUEXPORT_TAG`, `TZDB_TAG` in `scripts/gen-intl-data.ts` | The tags ICU4X 2.4 names as tested; 2.4 is the current ICU4X release (crates.io, 2026-12-22) | OK; regenerate with every ICU4X bump |
| Bundled tz database (every target, used where the system has none: Windows, iOS, a host without tz data) | 2026f, the data of `jiff-tzdb` 1.0.0 | the `jiff-tzdb` pin in `Cargo.lock` (through `jiff`'s `tzdb-bundle-always` in `forge/Cargo.toml`) | IANA supports only the latest release | Check the jiff-tzdb release at each release: a stale bundle has stale zone rules |

SDL comes with the `sdl3` pin in `ore/Cargo.toml` (SDL 3.4.22, `sdl3-src` in
`Cargo.lock`). At every SDL bump, re-read which video drivers set both
`WaitEventTimeout` and `SendWakeupEvent` against `DRIVERS_WITH_WAIT` in
`ore/src/platform.rs`.

## Runner images

A hosted image cannot be pinned to a version; its label is pinned to an
operating system, and what it carries moves weekly. What ends up in the
binaries (the compilers, glibc, the SDKs, cmake, make, nasm, unzip) is
recorded per build in `.github/toolchains/<build>.txt` and checked before
every release build (`.github/scripts/toolchain-check.sh`): a line the record
lacks stops the build until it is committed. On Linux the record holds the
upstream versions (glibc 2.39, gcc 13.3.0); the distro's patch revisions, the
image version and the apt package versions go to the job summary only, for
reference.

GitHub rolls a new image out over several days, and a job gets the old or the
new one. A record may hold two lines for one tool while that lasts; drop the
old line once the rollout is done.

| Label | Used by | Supported while | Status |
|---|---|---|---|
| ubuntu-24.04, ubuntu-24.04-arm | build-linux, build-linux-arm (glibc 2.39 baseline: Ubuntu 24.04+, Debian 13+, Raspberry Pi OS Trixie) | The oldest Ubuntu image GitHub supports that has no retirement announced (CLAUDE.md, the exception for the Linux builds). ubuntu-22.04 was announced in actions/runner-images#14254 (deprecated 2026-09-17, retired 2027-04-17) | OK; move to the next oldest image when GitHub announces this one's retirement (an Announcement issue in actions/runner-images) |
| ubuntu-24.04 | build-android, pack, publish | to 2029-04 | OK |
| macos-15 | build-macos, build-ios | GitHub supports the latest two macOS images | OK |
| windows-2025-vs2026 | build-windows | current | OK |

Image-provided tools (compilers, cmake, glibc, MSVC, the Windows SDK, the apt
packages) follow the image's own support. A manifest change names them.

## Bumping

1. Look up the current supported version at the source (the release feed, not
   memory), and the one after it.
2. Change the pin, and this file, in one commit.
3. CI must pass on it; a change to the Android or Apple toolchain needs a
   device check before the release.
4. A release run whose toolchain check fails names the lines the record
   lacks in its log: add them to `.github/toolchains/<build>.txt` and commit,
   after reading them.

Cargo does not rebuild C code (cmake and cc builds: SDL, libvpx, opus) when
only the compiler under it changed. So a release cache key holds the hash of
the toolchain its check found, and the Android key the NDK version: a toolchain change
starts a fresh cache. Locally, after an NDK or compiler bump, clean the
target first, or the build links the old compiler's objects: the Android
client builds in `runtime/target/go`
(`cargo clean --target-dir runtime/target/go --target aarch64-linux-android`).
