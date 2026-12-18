#!/usr/bin/env bash
# The toolchain a release build runs on, checked against the one recorded for
# it in .github/toolchains/<name>.txt. What the repository pins (Rust, bun,
# the crates, the actions, Gradle, the NDK, the JDK, Xcode, the MSYS2
# packages) cannot move on its own; what the runner image brings moves with
# every weekly image. The manifest holds what ends up in the binaries: the
# compilers, glibc, the SDKs, and the build tools cmake, make, nasm and unzip.
#
# Every line of the actual manifest must be a line of the record. A line the
# record lacks stops the build before it compiles, with that line in the log
# and the job summary; accepting it is a commit that adds it to the record.
# A record may hold two lines for one tool: GitHub rolls a new image out over
# days, and a job gets the old or the new one. Drop the old line once the
# rollout is done.
#
# The runner image version, the distro revisions of the Linux compilers and
# glibc, and the apt package versions go to the job summary only, to look up
# later; they do not stop the build.
#
# Writes hash=<hash of the actual manifest> to $GITHUB_OUTPUT, for the cache
# key: cargo does not rebuild C code (cmake and cc builds) for a new compiler.
#
# Usage: toolchain-check.sh <name> [<apt package list>]
# Bash 3 (the macOS image's), no bash 4 features.
set -u
export LC_ALL=C

name=$1
apt_list=${2:-}
root=$(cd "$(dirname "$0")/../.." && pwd)
expected="$root/.github/toolchains/$name.txt"

# One line per tool: "<tool>: <first line of its version output>", or
# "<tool>: missing". stdout only, so rustup's install notes on stderr stay out.
line() {
  tool=$1; shift
  out=$("$@" 2>/dev/null | head -n 1 | tr -d '\r')
  echo "$tool: ${out:-missing}"
}

manifest() {
  line rustc rustc -V
  line cmake cmake --version
  line make make --version
  line nasm nasm -v
  line unzip unzip -v
  case "${RUNNER_OS:-}" in
    Linux)
      # The host compilers and glibc build the Linux binaries; the Android
      # build compiles with the NDK's clang, so they end up in no APK there.
      # Upstream versions only: the distro's patch revisions change with
      # every image and go to the summary.
      if [ -z "${NDK_HOME:-}" ]; then
        line glibc getconf GNU_LIBC_VERSION
        line gcc gcc -dumpfullversion
        line clang clang -dumpversion
      fi
      ;;
    macOS)
      line xcode sh -c 'xcodebuild -version | paste -sd " " -'
      line macos-sdk xcrun --show-sdk-version
      # The same job builds the iOS packages against the iOS SDKs.
      line ios-sdk xcrun --sdk iphoneos --show-sdk-version
      line ios-simulator-sdk xcrun --sdk iphonesimulator --show-sdk-version
      line clang clang --version
      ;;
    Windows)
      vswhere="/c/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe"
      vs=$("$vswhere" -latest -products '*' -property installationPath 2>/dev/null | tr -d '\r')
      line msvc cat "$vs/VC/Auxiliary/Build/Microsoft.VCToolsVersion.default.txt"
      line windows-sdk sh -c 'ls "/c/Program Files (x86)/Windows Kits/10/Include" | sort -V | tail -n 1'
      ;;
  esac
  if [ -n "${NDK_HOME:-}" ]; then
    line ndk sed -n 's/^Pkg.Revision *= *//p' "$NDK_HOME/source.properties"
  fi
}

# For reference only: the distro builds of the Linux compilers and glibc,
# and the apt package versions.
reference() {
  if [ "${RUNNER_OS:-}" = Linux ]; then
    line glibc ldd --version
    line gcc gcc --version
    line clang clang --version
  fi
  if [ -n "$apt_list" ]; then
    for pkg in $(cat "$apt_list"); do
      line "$pkg" dpkg-query -W -f='${Version}' "$pkg"
    done
  fi
}

actual=$(manifest)
if [ -n "${GITHUB_OUTPUT:-}" ]; then
  echo "hash=$(echo "$actual" | git hash-object --stdin)" >> "$GITHUB_OUTPUT"
fi

summary=${GITHUB_STEP_SUMMARY:-/dev/stdout}
{
  echo "### Toolchain: $name"
  echo
  echo "Runner image: ${ImageOS:-unknown} ${ImageVersion:-unknown}"
  echo
  echo "<details><summary>For reference, not checked</summary>"
  echo
  echo '```'
  reference
  echo '```'
  echo "</details>"
  echo
} >> "$summary"

# The record as committed. The Windows image's git checks it out with CRLF.
recorded=
if [ -f "$expected" ]; then
  recorded=$(tr -d '\r' < "$expected")
fi
unrecorded=$(echo "$actual" | grep -Fxv -f <(echo "$recorded"))

if [ -f "$expected" ] && [ -z "$unrecorded" ]; then
  echo "$actual"
  echo "The toolchain matches .github/toolchains/$name.txt." >> "$summary"
  exit 0
fi

if [ -f "$expected" ]; then
  message="The toolchain has lines .github/toolchains/$name.txt does not record"
else
  message="No toolchain is recorded for $name in .github/toolchains/$name.txt"
fi
echo "Not recorded:"
echo "$unrecorded"
echo "Actual:"
echo "$actual"
echo "::error::$message: look at the lines in the log, then add them to the record to accept them"
{
  echo "**$message.**"
  echo
  echo "Not recorded (add these to .github/toolchains/$name.txt to accept them):"
  echo
  echo '```'
  echo "$unrecorded"
  echo '```'
  echo
  echo "Actual:"
  echo
  echo '```'
  echo "$actual"
  echo '```'
} >> "$summary"
exit 1
