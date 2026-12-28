#!/usr/bin/env bash
# Starts a real Avahi daemon on the system bus, for the tests of
# ore/tests/discovery.rs. For a CI runner or a container with Ubuntu 24.04
# only: it installs packages. Never run it on a machine that someone uses.
#
# The versions are exact, and so is the archive they come from
# (snapshot-apt.sh). .github/TOOLCHAIN.md holds the pins.
set -euo pipefail
export LC_ALL=C

AVAHI_VERSION=0.8-13ubuntu6.3

# How long the daemon may take to be on the bus, in steps of 0.1 s.
START_STEPS=100

. "$(dirname "$0")/snapshot-apt.sh"

# Every Avahi library on the image too (its desktop packages bring some): each
# asks for the others at its own version, so one that stays behind makes the
# installation fail.
packages=(avahi-daemon libavahi-core7 libavahi-common3 libavahi-common-data)
installed=$(dpkg-query -W -f '${db:Status-Abbrev} ${Package}\n' 'libavahi*' 2>/dev/null |
  sed -n 's/^ii *//p' || true)
mapfile -t packages < <(printf '%s\n' "${packages[@]}" $installed | sort -u)
snapshot_install "${packages[@]/%/=$AVAHI_VERSION}"

if [ -d /run/systemd/system ]; then
  sudo systemctl restart avahi-daemon
else
  # A container, without systemd: the bus and the daemon by hand.
  sudo mkdir -p /run/dbus
  [ -S /run/dbus/system_bus_socket ] || sudo dbus-daemon --system --fork
  sudo avahi-daemon --daemonize
fi

for _ in $(seq "$START_STEPS"); do
  if state=$(dbus-send --system --print-reply --dest=org.freedesktop.Avahi / \
    org.freedesktop.Avahi.Server.GetVersionString 2>/dev/null); then
    echo "On the system bus: ${state##*string }"
    exit 0
  fi
  sleep 0.1
done
echo "Avahi does not answer on the system bus"
exit 1
