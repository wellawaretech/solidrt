# Release toolchain

Everything a release is built with, where it is pinned, who supports it and
until when. The rules are in CLAUDE.md ("Release toolchain"); the audit
check is in AUDIT.md. Update this file in the same commit as any bump.

Status as of 2026-12-15. "Out" is a rule violation to fix before the next
release; "At risk" ends support within three months.

## Pinned in the repository

| What | Version | Pinned in | Supported while | Status |
|---|---|---|---|---|
| Rust | 1.96.0 | `rust-toolchain.toml` | Only the latest stable gets fixes (1.100.1, 2026-11-25) | **Out** |
| Bun | 1.4.5 | `.bun-version` | Only the latest release (1.4.5) | OK |
| Node (pack job) | 26.15.0 | `release.yml` `node-version` | Active LTS until 2027-10-20, end of life 2029-04-30 | OK |
| JDK | Temurin 21.0.13+9 | `release.yml` `setup-java` | LTS, Temurin updates to at least 2029-12 | OK |
| Gradle | 9.9.3 | `lattice/android/gradle/wrapper/gradle-wrapper.properties` (with sha256), jar committed | Latest release of the current major (9.9.4) | **Out** (patch behind) |
| Android Gradle plugin | 9.4.0 | `lattice/android/build.gradle` | Latest stable only (9.5.3) | **Out** |
| Android NDK | 29.0.14206865 (r29) | `lattice/android/app/build.gradle` `ndkVersion`, used by release.yml for the Rust side too | The latest stable (r30) and the current LTS | **Out** |
| cargo-ndk | 4.1.2 | `release.yml` | Latest release (4.1.2) | OK |
| Xcode | 26.3 | `release.yml` and `ci.yml` `DEVELOPER_DIR`, `angle.yml` | Newest Xcode on the macos-15 image; Apple publishes no support window | Check Apple's latest at each release |
| ANGLE (from Electron) | v43.8.0 | `ELECTRON_VERSION` in the lattice Makefiles, `angle.yml` | Electron supports its latest three majors (45, 44, 43) | **At risk**: ends when Electron 46 ships |
| MSYS2 packages (make, diffutils, nasm, zlib, unzip, libbz2) | exact files + sha256 | `.github/actions/windows-msys2-tools/action.yml` | Rolling: only the current package | OK at pin time; bump with the image |
| GitHub actions | commit SHA | every workflow | The latest release of each action | OK (dependabot, weekly) |
| Rust crates | exact `=x.y.z` | `Cargo.toml`, `Cargo.lock` | Maintained upstream (CLAUDE.md "Dependencies") | Audit per crate |
| JS packages | `bun.lock`, frozen | `bun install --frozen-lockfile` | Maintained upstream | Audit per package |
| Vendored C libraries | submodule commit | `.gitmodules` (libvpx, opus, opusfile, ogg, msdfgen, basis_universal) | Maintained upstream, on a released version | Audit per library |

## Runner images

A hosted image cannot be pinned to a version; its label is pinned to an
operating system, and what it carries moves weekly. The tools taken from it
are recorded per build in `.github/toolchains/<build>.txt` and checked
before every release build (`.github/scripts/toolchain-check.sh`): a change
stops the build until the new manifest is committed.

| Label | Used by | Supported while | Status |
|---|---|---|---|
| ubuntu-22.04 | build-linux, build-linux-arm (glibc 2.35 baseline) | Ubuntu standard support to 2027-04; GitHub retires images before that | **At risk**: plan the move of the glibc baseline |
| ubuntu-24.04 | build-android, pack, publish | to 2029-04 | OK |
| macos-15 | build-darwin | GitHub supports the latest two macOS images | OK |
| windows-2025-vs2026 | build-windows | current | OK |

Image-provided tools (compilers, cmake, glibc, MSVC, the Windows SDK, the apt
packages) follow the image's own support. A manifest change names them.

## Bumping

1. Look up the current supported version at the source (the release feed, not
   memory), and the one after it.
2. Change the pin, and this file, in one commit.
3. CI must pass on it; a change to the Android or Apple toolchain needs a
   device check before the release.
4. A release run whose toolchain check fails shows the new manifest in its
   job summary: commit it as `.github/toolchains/<build>.txt` after reading
   the difference.
