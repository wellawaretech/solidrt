#!/usr/bin/env bash
# Build ANGLE (libEGL and libGLESv2) for one platform from its source and
# pack it into the zip that platform's Makefile fetches. Run by
# .github/workflows/angle.yml, and by hand on a machine of that platform's
# build host.
#
#   scripts/build-angle.sh <platform> <angle revision> <work dir> <out dir>
#
#   <platform>        ios, the one platform built from source today (Windows
#                     and macOS take ANGLE from an Electron release); another
#                     platform is another branch of the case at the end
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
  # With the self-update off, nothing else fetches depot_tools' own python.
  "$DEPOT_TOOLS/ensure_bootstrap"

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
  (cd "$ANGLE" && gclient sync --no-history --shallow)
}

# Generate and build ANGLE's targets in a build folder of the checkout.
build() { # build folder, gn args, targets...
  local folder="$1" args="$2"
  shift 2
  mkdir -p "$ANGLE/$folder"
  echo "$args" > "$ANGLE/$folder/args.gn"
  (cd "$ANGLE" && gn gen "$folder" && autoninja -C "$folder" "$@")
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
  (cd "$STAGE" && zip -q -r -X "$zip" .)
  (cd "$OUT" && shasum -a 256 "$(basename "$zip")" > "$zip.sha256")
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
  # Left out, because this build never reads them: the conformance tests,
  # dawn (the WebGPU back end, off in the gn args), SwiftShader, and the
  # OpenCL dependencies (llvm's sources among them). They are most of the
  # checkout's size.
  sync "      'third_party/VK-GL-CTS/src': None,
      'third_party/dawn': None,
      'third_party/SwiftShader': None," \
    "      'checkout_angle_dawn_deps': False,
      'checkout_angle_cl_deps': False," \
    "target_os = ['ios']"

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

  license abseil-cpp third_party/abseil-cpp/LICENSE
  license zlib third_party/zlib/LICENSE
  license astc-encoder third_party/astc-encoder/src/LICENSE.txt
  license xxhash src/common/third_party/xxhash/LICENSE
  license libcxx third_party/libc++/src/LICENSE.TXT
  license libcxxabi third_party/libc++abi/src/LICENSE.TXT
  license volk src/third_party/volk/LICENSE.md

  pack "$(xcodebuild -version | tr '\n' ' ')" "$recorded"
}

# --- the platform

case "$PLATFORM" in
  ios) build_ios ;;
  *)
    echo "No ANGLE build for the platform \"$PLATFORM\": ios is the one built from source" >&2
    exit 1
    ;;
esac
