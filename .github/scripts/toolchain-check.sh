#!/usr/bin/env bash
# The toolchain a release build runs on, compared with the one recorded for
# it in .github/toolchains/<name>.txt. What the repository pins (Rust, the
# crates, the actions, Gradle, the NDK, the JDK, Xcode, the MSYS2 packages)
# cannot move on its own; what the runner image brings (the compilers, cmake,
# the apt packages, MSVC, the Windows SDK) moves with every weekly image. A
# difference stops the build before it compiles, with the difference in the
# job summary, so nothing ships on a toolchain nobody looked at. Accepting it
# is a commit of the new manifest:
#   .github/toolchains/<name>.txt, the "Actual" block of the summary.
#
# Usage: toolchain-check.sh <name> [<apt package list>]
# Bash 3 (the macOS image's), no bash 4 features.
set -u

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
# The same for a tool that reports its version on stderr (java).
line_stderr() {
  tool=$1; shift
  out=$("$@" 2>&1 | head -n 1 | tr -d '\r')
  echo "$tool: ${out:-missing}"
}

manifest() {
  line rustc rustc -V
  line cargo cargo -V
  line bun bun --version
  line cmake cmake --version
  line make make --version
  line unzip unzip -v
  case "${RUNNER_OS:-}" in
    Linux)
      line glibc ldd --version
      line gcc gcc --version
      line clang clang --version
      line nasm nasm -v
      line ninja ninja --version
      line pkg-config pkg-config --version
      ;;
    macOS)
      line xcode sh -c 'xcodebuild -version | tr "\n" " "'
      line macos-sdk xcrun --show-sdk-version
      line clang clang --version
      ;;
    Windows)
      line nasm nasm -v
      line diffutils diff --version
      vswhere="/c/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe"
      vs=$("$vswhere" -latest -products '*' -property installationPath 2>/dev/null | tr -d '\r')
      line visual-studio "$vswhere" -latest -products '*' -property catalog_productDisplayVersion
      line msvc cat "$vs/VC/Auxiliary/Build/Microsoft.VCToolsVersion.default.txt"
      line windows-sdk sh -c 'ls "/c/Program Files (x86)/Windows Kits/10/Include" | sort -V | tail -n 1'
      ;;
  esac
  if [ -n "${NDK_HOME:-}" ]; then
    line ndk sed -n 's/^Pkg.Revision *= *//p' "$NDK_HOME/source.properties"
    line cargo-ndk cargo ndk --version
    line_stderr java java -version
  fi
  if [ -n "$apt_list" ]; then
    for pkg in $(cat "$apt_list"); do
      line "apt $pkg" dpkg-query -W -f='${Version}' "$pkg"
    done
  fi
}

actual=$(manifest)
summary=${GITHUB_STEP_SUMMARY:-/dev/stdout}
{
  echo "### Toolchain: $name"
  echo
  echo "Runner image: ${ImageOS:-unknown} ${ImageVersion:-unknown}"
  echo
} >> "$summary"

if [ -f "$expected" ] && [ "$actual" = "$(cat "$expected")" ]; then
  echo "$actual"
  echo "The toolchain matches .github/toolchains/$name.txt." >> "$summary"
  exit 0
fi

if [ -f "$expected" ]; then
  difference=$(diff -u "$expected" <(echo "$actual"))
  message="The toolchain differs from .github/toolchains/$name.txt"
else
  difference="(no recorded toolchain)"
  message="No toolchain is recorded for $name in .github/toolchains/$name.txt"
fi
echo "$difference"
echo "::error::$message: look at the difference in the job summary, then commit the actual toolchain to accept it"
{
  echo "**$message.**"
  echo
  echo "Difference:"
  echo
  echo '```diff'
  echo "$difference"
  echo '```'
  echo
  echo "Actual (commit this as .github/toolchains/$name.txt to accept it):"
  echo
  echo '```'
  echo "$actual"
  echo '```'
} >> "$summary"
exit 1
