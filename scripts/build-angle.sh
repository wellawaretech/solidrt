#!/usr/bin/env bash
# Build ANGLE (libEGL and libGLESv2) for one platform from its source and
# pack it into the zip that platform's Makefile fetches. Run by
# .github/workflows/angle.yml, and by hand on a machine of that platform's
# build host.
#
#   scripts/build-angle.sh <platform> <angle revision> <work dir> <out dir>
#
#   <platform>        ios, macos or windows; another platform is another
#                     branch of the case at the end
#   <angle revision>  the full commit of https://chromium.googlesource.com/angle/angle
#                     (ANGLE_REVISION in lattice/Makefile)
#   <work dir>        where depot_tools and the ANGLE checkout go; a checkout
#                     found there is synced again, not fetched anew
#   <out dir>         gets angle-<platform>-<revision, shortened>.zip and its
#                     .sha256
#
# Reads ELECTRON_VERSION and CHROMIUM_VERSION from the environment when
# set: they only go into the zip's BUILD-INFO.txt.
#
# Every platform's zip has, beside its libraries:
#   LICENSE                     ANGLE's
#   licenses/<library>/...      the libraries libGLESv2 links in statically
#   BUILD-INFO.txt              the revision, the toolchain and the gn args
#
# ios (on a Mac with Xcode; okf/backlog/ios-target.md, step 2, has the
# findings behind every choice): the Metal back end only, as frameworks,
# for the simulator and for a device:
#   simulator/libEGL.framework, simulator/libGLESv2.framework
#   device/libEGL.framework,    device/libGLESv2.framework
#
# macos (on a Mac with Xcode): arm64, the Metal back end only, as on iOS,
# and as Chromium lays the libraries out (install name ./<library>, rpath
# @executable_path). Not OpenGL as well, as Electron's ANGLE had: with both,
# ANGLE 71dd013cb359 (Electron 45) gave a headless default display the
# OpenGL back end, which crashed at its first texture (rx::ContextGL::
# createTexture in eglMakeCurrent, on an M1 under macOS 27;
# okf/notes/gpu-driver-faults.md, the entry on OpenGL beside Metal):
#   libEGL.dylib, libGLESv2.dylib
#
# windows (on Windows with Visual Studio and the Windows SDK the checkout's
# Chromium build names, from Git Bash): x64, the Direct3D 11 back end only.
# ANGLE 71dd013cb359 builds no Direct3D 9 back end any more, and the Vulkan
# and SwiftShader ones Electron's ANGLE also had are left out, as nothing
# here selects them:
#   libEGL.dll, libGLESv2.dll
#
# Electron stopped shipping ANGLE's libraries with its version 44 (ANGLE is
# linked into its binary since), so every platform is built here.
set -euo pipefail

if [ "$#" -ne 4 ]; then
  echo "Usage: $0 <platform> <angle revision> <work dir> <out dir>" >&2
  exit 1
fi
PLATFORM="$1"
REVISION="$2"
mkdir -p "$3" "$4"
WORK="$(cd "$3" && pwd)"
OUT="$(cd "$4" && pwd)"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

# depot_tools (gclient, gn, autoninja) at one commit, never self-updating:
# the build tools do not move under a pinned ANGLE.
DEPOT_TOOLS_URL=https://chromium.googlesource.com/chromium/tools/depot_tools.git
DEPOT_TOOLS_REVISION=6b4124cfaa6b07ec7c2669ea7280ff554468aec8
ANGLE_URL=https://chromium.googlesource.com/angle/angle.git

# The release and its assets carry this many characters of the revision;
# the same number is in lattice/Makefile (ANGLE_SHORT_LENGTH) and in the
# workflow.
REVISION_SHORT_LENGTH=12

if [[ ! "$REVISION" =~ ^[0-9a-f]{40}$ ]]; then
  echo "The ANGLE revision must be a full commit id, got: $REVISION" >&2
  exit 1
fi
SHORT="${REVISION:0:$REVISION_SHORT_LENGTH}"

DEPOT_TOOLS="$WORK/depot_tools"
ANGLE="$WORK/angle"
# What goes into the zip, as it is laid out there.
STAGE="$WORK/stage-$PLATFORM"

# --- every platform

# Git Bash on Windows: depot_tools' entry points there are .bat files.
is_windows() { case "$(uname -s)" in MINGW*|MSYS*) return 0 ;; *) return 1 ;; esac; }

# A depot_tools tool (gclient, gn, autoninja, python3), through its .bat
# entry point on Windows.
dt() { # tool, arguments...
  if is_windows; then
    local tool="$1"
    shift
    cmd //c "$tool.bat" "$@"
  else
    "$@"
  fi
}

# Fetch one commit of a repository into a folder, without its history.
fetch_commit() { # url, commit, folder
  mkdir -p "$3"
  git -C "$3" init -q
  git -C "$3" fetch -q --depth 1 "$1" "$2"
  git -C "$3" checkout -q --detach FETCH_HEAD
}

# depot_tools on the PATH, and ANGLE's own sources at the revision. The
# dependencies are the platform's to choose (sync).
checkout() {
  echo "== depot_tools $DEPOT_TOOLS_REVISION"
  if [ "$(git -C "$DEPOT_TOOLS" rev-parse HEAD 2>/dev/null)" != "$DEPOT_TOOLS_REVISION" ]; then
    fetch_commit "$DEPOT_TOOLS_URL" "$DEPOT_TOOLS_REVISION" "$DEPOT_TOOLS"
  fi
  export PATH="$DEPOT_TOOLS:$PATH"
  export DEPOT_TOOLS_UPDATE=0
  # With the self-update off, nothing else fetches depot_tools' own python
  # and tools. On Windows the bootstrap is two .bat files (what
  # update_depot_tools.bat runs after its update), and the build uses the
  # Visual Studio installed on the machine, not Google's packaged one.
  if is_windows; then
    export DEPOT_TOOLS_WIN_TOOLCHAIN=0
    local win_dir
    win_dir="$(cygpath -w "$DEPOT_TOOLS")"
    cmd //c "$win_dir\\cipd_bin_setup.bat"
    cmd //c "$win_dir\\bootstrap\\win_tools.bat"
  else
    "$DEPOT_TOOLS/ensure_bootstrap"
  fi

  echo "== ANGLE $REVISION"
  if [ "$(git -C "$ANGLE" rev-parse HEAD 2>/dev/null)" != "$REVISION" ]; then
    fetch_commit "$ANGLE_URL" "$REVISION" "$ANGLE"
  fi
}

# Fetch ANGLE's dependencies. What scripts/bootstrap.py writes as .gclient,
# with the platform's own entries: the dependencies it leaves out, the
# variables it sets, and its target_os line.
sync() { # custom_deps entries, custom_vars entries, target_os line
  cat > "$ANGLE/.gclient" <<EOF
solutions = [
  { "name"        : '.',
    "url"         : '$ANGLE_URL',
    "deps_file"   : 'DEPS',
    "managed"     : False,
    "custom_deps" : {
$1
    },
    "custom_vars": {
$2
    },
  },
]
$3
EOF
  (cd "$ANGLE" && dt gclient sync --no-history --shallow)
}

# Generate and build ANGLE's targets in a build folder of the checkout.
build() { # build folder, gn args, targets...
  local folder="$1" args="$2"
  shift 2
  mkdir -p "$ANGLE/$folder"
  echo "$args" > "$ANGLE/$folder/args.gn"
  (cd "$ANGLE" && dt gn gen "$folder" && dt autoninja -C "$folder" "$@")
}

# A license text of a library the platform's libGLESv2 links in statically
# (the row of the same name in scripts/build-third-party-notices.ts;
# third-party-licenses/ keeps a copy).
license() { # library, file in the checkout
  mkdir -p "$STAGE/licenses/$1"
  cp "$ANGLE/$2" "$STAGE/licenses/$1/"
}

# Zip the stage, with ANGLE's license and the build's record in it.
pack() { # toolchain, gn args as recorded
  cp "$ANGLE/LICENSE" "$STAGE/LICENSE"
  {
    echo "ANGLE for $PLATFORM, built by scripts/build-angle.sh"
    echo "ANGLE revision: $REVISION"
    echo "Electron version followed: ${ELECTRON_VERSION:-not given}"
    echo "Chromium version: ${CHROMIUM_VERSION:-not given}"
    echo "depot_tools revision: $DEPOT_TOOLS_REVISION"
    echo "Toolchain: $1"
    echo
    echo "$2"
  } > "$STAGE/BUILD-INFO.txt"
  local zip="$OUT/angle-$PLATFORM-$SHORT.zip"
  rm -f "$zip" "$zip.sha256"
  # Git Bash has no zip: there, depot_tools' own python packs it.
  if command -v zip > /dev/null; then
    (cd "$STAGE" && zip -q -r -X "$zip" .)
  else
    (cd "$STAGE" && dt python3 -m zipfile -c "$(cygpath -w "$zip")" ./*)
  fi
  if command -v shasum > /dev/null; then
    (cd "$OUT" && shasum -a 256 "$(basename "$zip")" > "$zip.sha256")
  else
    (cd "$OUT" && sha256sum "$(basename "$zip")" > "$zip.sha256")
  fi
  echo "Made $zip"
  cat "$zip.sha256"
}

# --- ios

IOS_SDKS="simulator device"
IOS_FRAMEWORKS="libEGL libGLESv2"

# The gn arguments of one SDK. Metal is the one back end; the WebGPU one is
# on by default and pulls dawn in. No tests, no debug symbols, and the
# frameworks are signed where the app bundle is made, not here.
ios_gn_args() { # sdk, the oldest iOS the frameworks run on
  cat <<EOF
target_os = "ios"
target_cpu = "arm64"
target_environment = "$1"
ios_deployment_target = "$2"
ios_enable_code_signing = false
is_debug = false
is_component_build = false
symbol_level = 0
angle_enable_metal = true
angle_enable_gl = false
angle_enable_vulkan = false
angle_enable_swiftshader = false
angle_enable_null = false
angle_enable_wgpu = false
angle_build_tests = false
angle_has_rapidjson = false
treat_warnings_as_errors = false
use_remoteexec = false
EOF
  # Chromium's lld refuses the device SDK's .tbd stubs once they list the
  # arm64e.x1 architecture (the iOS 27 SDK); Apple's linker reads them.
  if [ "$1" = "device" ]; then echo "use_lld = false"; fi
}

build_ios() {
  # The oldest iOS: the one every iOS build here has.
  local min_version
  min_version="$(sed -n 's/^IOS_MIN_VERSION *= *//p' "$ROOT/packages/cli/runtime/platform.mk")"
  if [ -z "$min_version" ]; then
    echo "IOS_MIN_VERSION not found in packages/cli/runtime/platform.mk" >&2
    exit 1
  fi

  checkout
  # Left out, because this build never reads them (SKIPPED_DEPS): most of
  # the checkout's size.
  sync "$SKIPPED_DEPS" "$SKIPPED_VARS" "target_os = ['ios']"

  rm -rf "$STAGE"
  mkdir -p "$STAGE"
  local sdk framework targets=() recorded=""
  for framework in $IOS_FRAMEWORKS; do targets+=("${framework}_framework"); done
  for sdk in $IOS_SDKS; do
    echo "== Building for the $sdk"
    build "out/angle-ios-$sdk" "$(ios_gn_args "$sdk" "$min_version")" "${targets[@]}"
    mkdir -p "$STAGE/$sdk"
    for framework in $IOS_FRAMEWORKS; do
      cp -R "$ANGLE/out/angle-ios-$sdk/$framework.framework" "$STAGE/$sdk/"
    done
    recorded="$recorded
gn args, $sdk:
$(ios_gn_args "$sdk" "$min_version")
"
  done

  standalone_licenses
  pack "$(xcodebuild -version | tr '\n' ' ')" "$recorded"
}

# What a standalone libGLESv2 links in statically, on every platform: the
# Chromium build of ANGLE (Electron's) leaves volk out, this one does not.
standalone_licenses() {
  license abseil-cpp third_party/abseil-cpp/LICENSE
  license zlib third_party/zlib/LICENSE
  license astc-encoder third_party/astc-encoder/src/LICENSE.txt
  license xxhash src/common/third_party/xxhash/LICENSE
  license libcxx third_party/libc++/src/LICENSE.TXT
  license libcxxabi third_party/libc++abi/src/LICENSE.TXT
  license volk src/third_party/volk/LICENSE.md
}

# The dependencies no desktop or iOS build reads: the conformance tests,
# dawn (the WebGPU back end, off in the gn args), SwiftShader, and the
# OpenCL dependencies (llvm's sources among them).
SKIPPED_DEPS="      'third_party/VK-GL-CTS/src': None,
      'third_party/dawn': None,
      'third_party/SwiftShader': None,"
SKIPPED_VARS="      'checkout_angle_dawn_deps': False,
      'checkout_angle_cl_deps': False,"

# The gn arguments every desktop build shares: a release build of the two
# libraries, no tests, no debug symbols, and none of the back ends nothing
# here selects.
desktop_gn_args() {
  cat <<EOF
is_debug = false
is_component_build = false
symbol_level = 0
angle_enable_vulkan = false
angle_enable_swiftshader = false
angle_enable_null = false
angle_enable_wgpu = false
angle_build_tests = false
angle_has_rapidjson = false
treat_warnings_as_errors = false
use_remoteexec = false
EOF
}

# One desktop build: sync, build libEGL and libGLESv2, stage, pack.
build_desktop() { # target_os line, gn args, library suffix, toolchain, [check after the sync]
  checkout
  sync "$SKIPPED_DEPS" "$SKIPPED_VARS" "$1"
  # The check may add to the toolchain recorded in BUILD-INFO.
  TOOLCHAIN_EXTRA=""
  if [ -n "${5:-}" ]; then "$5"; fi
  rm -rf "$STAGE"
  mkdir -p "$STAGE"
  local folder="out/angle-$PLATFORM"
  build "$folder" "$2" libEGL libGLESv2
  cp "$ANGLE/$folder/libEGL.$3" "$ANGLE/$folder/libGLESv2.$3" "$STAGE/"
  standalone_licenses
  pack "$4$TOOLCHAIN_EXTRA" "gn args:
$2"
}

# --- macos

build_macos() {
  # The oldest macOS: the one the binaries beside these libraries have.
  local min_version
  min_version="$(sed -n 's/^MACOSX_DEPLOYMENT_TARGET *= *"\(.*\)"/\1/p' "$ROOT/.cargo/config.toml")"
  if [ -z "$min_version" ]; then
    echo "MACOSX_DEPLOYMENT_TARGET not found in .cargo/config.toml" >&2
    exit 1
  fi
  build_desktop "target_os = ['mac']" "target_os = \"mac\"
target_cpu = \"arm64\"
mac_deployment_target = \"$min_version\"
angle_enable_metal = true
angle_enable_gl = false
$(desktop_gn_args)" dylib "$(xcodebuild -version | tr '\n' ' ')"
}

# --- windows

# The Windows SDK the checkout's Chromium build asks for (SDK_VERSION in
# build/vs_toolchain.py), and whether the machine has it: Chromium's
# automatic toolchain mode builds against that one version and no other.
# The ANGLE workflow installs it (angle.yml, WINDOWS_SDK_ISO); by hand,
# install that SDK version first.
check_windows_sdk() {
  WINDOWS_SDK="$(sed -n "s/^SDK_VERSION *= *'\(.*\)'.*/\1/p" "$ANGLE/build/vs_toolchain.py")"
  if [ -z "$WINDOWS_SDK" ]; then
    echo "No SDK_VERSION in build/vs_toolchain.py" >&2
    exit 1
  fi
  if [ ! -d "/c/Program Files (x86)/Windows Kits/10/Include/$WINDOWS_SDK/um" ]; then
    echo "Chromium's build here needs Windows SDK $WINDOWS_SDK, which is not installed" >&2
    exit 1
  fi
  echo "== Windows SDK $WINDOWS_SDK"
  TOOLCHAIN_EXTRA=", Windows SDK $WINDOWS_SDK"
}

build_windows() {
  # Chromium's automatic toolchain mode, with the machine's own Visual
  # Studio (DEPOT_TOOLS_WIN_TOOLCHAIN=0, set by checkout) and the SDK
  # check_windows_sdk asks for: the combination Chromium builds with.
  local vswhere="/c/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe"
  local vs_display
  vs_display="$("$vswhere" -latest -products '*' -property catalog_productDisplayVersion | tr -d '\r')"
  build_desktop "target_os = ['win']" "target_os = \"win\"
target_cpu = \"x64\"
angle_enable_d3d11 = true
angle_enable_gl = false
$(desktop_gn_args)" dll "Visual Studio $vs_display" check_windows_sdk
}

# --- the platform

case "$PLATFORM" in
  ios) build_ios ;;
  macos) build_macos ;;
  windows) build_windows ;;
  *)
    echo "No ANGLE build for the platform \"$PLATFORM\": ios, macos or windows" >&2
    exit 1
    ;;
esac
