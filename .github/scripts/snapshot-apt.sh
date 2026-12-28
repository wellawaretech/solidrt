# Sourced by the scripts that install a pinned Ubuntu package on a CI runner
# or in a container with Ubuntu 24.04. Gives `snapshot_install`, which takes
# `<package>=<version>` arguments.
#
# The archive is a dated snapshot: it keeps a version that the live archive
# drops with its next update. .github/TOOLCHAIN.md holds the pins.

SNAPSHOT=20261226T000000Z

# How often the download is tried, and the pause between two tries.
DOWNLOAD_TRIES=3
DOWNLOAD_PAUSE_S=15

. /etc/os-release
if [ "$ID-$VERSION_ID" != ubuntu-24.04 ]; then
  echo "The packages are those of Ubuntu 24.04, and this is $PRETTY_NAME"
  exit 1
fi

# A source and lists of its own: the machine's sources stay as they are, and
# the installed versions come from the snapshot alone.
snapshot_install() {
  local arch apt_dir suite try
  arch=$(dpkg --print-architecture)
  apt_dir=$(mktemp -d /tmp/snapshot-apt.XXXXXX)
  chmod 755 "$apt_dir"
  mkdir -p "$apt_dir/lists/partial"
  for suite in noble noble-updates; do
    echo "deb [arch=$arch signed-by=/usr/share/keyrings/ubuntu-archive-keyring.gpg]" \
      "https://snapshot.ubuntu.com/ubuntu/$SNAPSHOT $suite main universe" >> "$apt_dir/snapshot.list"
  done
  local apt=(sudo env DEBIAN_FRONTEND=noninteractive apt-get
    -o "Dir::Etc::sourcelist=$apt_dir/snapshot.list" -o Dir::Etc::sourceparts=/dev/null
    -o "Dir::State::Lists=$apt_dir/lists" -o APT::Sandbox::User=root)
  for try in $(seq "$DOWNLOAD_TRIES"); do
    if "${apt[@]}" update && "${apt[@]}" install -y --no-install-recommends --allow-downgrades "$@"; then
      return
    fi
    if [ "$try" = "$DOWNLOAD_TRIES" ]; then echo "The packages could not be installed: $*"; exit 1; fi
    echo "apt-get failed (try $try), again in $DOWNLOAD_PAUSE_S s"
    sleep "$DOWNLOAD_PAUSE_S"
  done
}
