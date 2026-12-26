#!/usr/bin/env bash
# Starts a real OpenSSH and a real Dropbear server on free loopback ports, for
# the tests of forge/src/tests/ssh/real.rs. For a CI runner or a container with
# Ubuntu 24.04 only: it installs packages and adds a user. Never run it on a
# machine that someone uses.
#
# Both servers know one user, who has a password and a key. Every secret is
# made here and lives as long as the machine.
#
# Writes to $GITHUB_ENV:
#   SSH_TEST_USER, SSH_TEST_PASSWORD   the user
#   SSH_TEST_KEY                       the file of the user's private key
#   SSH_TEST_OPENSSH, SSH_TEST_DROPBEAR                    <address>:<port>
#   SSH_TEST_OPENSSH_HOST_KEY, SSH_TEST_DROPBEAR_HOST_KEY  the fingerprints
#
# The versions are exact, and so is the archive they come from: a dated
# snapshot keeps a version that the live archive drops with its next update.
# .github/TOOLCHAIN.md holds the pins.
set -euo pipefail
export LC_ALL=C

SNAPSHOT=20261226T000000Z
OPENSSH_VERSION=1:9.6p1-3ubuntu13.20
DROPBEAR_VERSION=2022.83-4

# How often the download is tried, and the pause between two tries.
DOWNLOAD_TRIES=3
DOWNLOAD_PAUSE_S=15
# How long a server may take to answer, in steps of 0.1 s.
START_STEPS=100

: "${GITHUB_ENV:?the file that the settings go to}"
. /etc/os-release
if [ "$ID-$VERSION_ID" != ubuntu-24.04 ]; then
  echo "The packages are those of Ubuntu 24.04, and this is $PRETTY_NAME"
  exit 1
fi

arch=$(dpkg --print-architecture)
dir=$(mktemp -d /tmp/ssh-test-servers.XXXXXX)
chmod 755 "$dir"

# ---- The packages ----

# A source and lists of its own: the machine's sources stay as they are, and
# the installed versions come from the snapshot alone.
mkdir -p "$dir/lists/partial"
echo "deb [arch=$arch signed-by=/usr/share/keyrings/ubuntu-archive-keyring.gpg]" \
  "https://snapshot.ubuntu.com/ubuntu/$SNAPSHOT noble main universe" > "$dir/snapshot.list"
echo "deb [arch=$arch signed-by=/usr/share/keyrings/ubuntu-archive-keyring.gpg]" \
  "https://snapshot.ubuntu.com/ubuntu/$SNAPSHOT noble-updates main universe" >> "$dir/snapshot.list"
apt=(sudo env DEBIAN_FRONTEND=noninteractive apt-get
  -o "Dir::Etc::sourcelist=$dir/snapshot.list" -o Dir::Etc::sourceparts=/dev/null
  -o "Dir::State::Lists=$dir/lists" -o APT::Sandbox::User=root)

# The package of OpenSSH starts a server of its own on port 22. The tests need
# none, so services stay down while it installs. A container has a file like
# this one already.
policy=/usr/sbin/policy-rc.d
if [ ! -e "$policy" ]; then
  printf '#!/bin/sh\n# No service starts (ssh-test-servers.sh).\nexit 101\n' | sudo install -m 755 /dev/stdin "$policy"
  trap 'sudo rm -f "$policy"' EXIT
fi

install_servers() {
  "${apt[@]}" update && "${apt[@]}" install -y --no-install-recommends --allow-downgrades \
    "openssh-server=$OPENSSH_VERSION" "openssh-client=$OPENSSH_VERSION" \
    "openssh-sftp-server=$OPENSSH_VERSION" "dropbear-bin=$DROPBEAR_VERSION"
}
for try in $(seq "$DOWNLOAD_TRIES"); do
  if install_servers; then break; fi
  if [ "$try" = "$DOWNLOAD_TRIES" ]; then echo "The servers could not be installed"; exit 1; fi
  echo "apt-get failed (try $try), again in $DOWNLOAD_PAUSE_S s"
  sleep "$DOWNLOAD_PAUSE_S"
done

# ---- The user ----

user=ssh-test
password=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
# Not in the log of the job, whatever prints it.
echo "::add-mask::$password"
sudo useradd --create-home --shell /bin/bash "$user"
echo "$user:$password" | sudo chpasswd
ssh-keygen -q -t ed25519 -N "" -C "" -f "$dir/user"
sudo install -d -m 700 -o "$user" -g "$user" "/home/$user/.ssh"
sudo install -m 600 -o "$user" -g "$user" "$dir/user.pub" "/home/$user/.ssh/authorized_keys"

# ---- The servers ----

free_port() {
  python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'
}

# Waits until the server on port $2 says its version, and logs it.
await_server() {
  for _ in $(seq "$START_STEPS"); do
    if hello=$( (exec 3<> "/dev/tcp/127.0.0.1/$2" && IFS= read -r -t 5 line <&3 && echo "$line") 2>/dev/null); then
      echo "$1 on port $2: ${hello%$'\r'}"
      return
    fi
    sleep 0.1
  done
  echo "$1 does not answer on port $2"
  exit 1
}

# With PAM, as the distributions ship it: that is what sends a last question
# without prompts after a keyboard-interactive login.
openssh_port=$(free_port)
ssh-keygen -q -t ed25519 -N "" -C "" -f "$dir/openssh-host"
cat > "$dir/sshd_config" <<CONFIG
ListenAddress 127.0.0.1:$openssh_port
HostKey $dir/openssh-host
PidFile $dir/sshd.pid
AllowUsers $user
UsePAM yes
PasswordAuthentication yes
KbdInteractiveAuthentication yes
AcceptEnv SSH_TEST_VARIABLE
Subsystem sftp internal-sftp
CONFIG
sudo chown root:root "$dir/openssh-host"
sudo mkdir -p /run/sshd
sudo /usr/sbin/sshd -f "$dir/sshd_config" -E "$dir/sshd.log"
await_server OpenSSH "$openssh_port"

dropbear_port=$(free_port)
dropbearkey -t ed25519 -f "$dir/dropbear-host" > "$dir/dropbear-host.txt"
grep '^ssh-ed25519 ' "$dir/dropbear-host.txt" > "$dir/dropbear-host.pub"
sudo chown root:root "$dir/dropbear-host"
sudo dropbear -E -r "$dir/dropbear-host" -P "$dir/dropbear.pid" -p "127.0.0.1:$dropbear_port" 2> "$dir/dropbear.log"
await_server Dropbear "$dropbear_port"

fingerprint() {
  ssh-keygen -l -E sha256 -f "$1" | cut -d ' ' -f 2
}
{
  echo "SSH_TEST_USER=$user"
  echo "SSH_TEST_PASSWORD=$password"
  echo "SSH_TEST_KEY=$dir/user"
  echo "SSH_TEST_OPENSSH=127.0.0.1:$openssh_port"
  echo "SSH_TEST_OPENSSH_HOST_KEY=$(fingerprint "$dir/openssh-host.pub")"
  echo "SSH_TEST_DROPBEAR=127.0.0.1:$dropbear_port"
  echo "SSH_TEST_DROPBEAR_HOST_KEY=$(fingerprint "$dir/dropbear-host.pub")"
} >> "$GITHUB_ENV"
