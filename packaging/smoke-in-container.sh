#!/usr/bin/env bash
# Invoked by package-smoke.sh in a fresh container. The last step marker names a failure.
set -euo pipefail
[[ -f /.dockerenv || -f /run/.containerenv ]] || { echo 'requires a container' >&2; exit 2; }
archive=$1
name=$2
png="/smoke/$name.png"
step() { echo "smoke: $1"; }

if (( EUID == 0 )); then
  step packages
  source /etc/os-release
  case " $ID ${ID_LIKE:-} " in
    *' debian '*|*' ubuntu '*)
      export DEBIAN_FRONTEND=noninteractive
      apt-get update
      apt-get install -y --no-install-recommends xvfb mesa-vulkan-drivers libvulkan1 \
        libgl1-mesa-dri libegl1 libegl-mesa0 libxkbcommon-x11-0 libx11-xcb1 libxcursor1 \
        libxrandr2 libxi6 fontconfig fonts-dejavu-core xz-utils procps
      ;;
    *' fedora '*)
      dnf install -y --setopt=install_weak_deps=False xorg-x11-server-Xvfb mesa-vulkan-drivers \
        vulkan-loader mesa-dri-drivers mesa-libEGL libxkbcommon-x11 libX11-xcb libXcursor \
        libXrandr libXi fontconfig dejavu-sans-mono-fonts xz procps-ng tar shadow-utils util-linux
      ;;
    *) echo "unsupported system: $ID" >&2; exit 1 ;;
  esac

  step user
  useradd -m -s /bin/bash tester
  # Witty writes beside the PNG then renames it. Keep that directory private to tester
  # and copy out as the host mount's owner, including under rootless Podman.
  install -d -o tester /smoke
  cd /tmp
  runuser -u tester -- bash "$0" "$archive" "$name"
  step copy
  cp "$png" /out/
  chown --reference=/out "/out/$name.png"
  step done
  exit 0
fi

step checksum
cd /dist
sha256sum -c "$archive.sha256"
step unpack
cd /tmp
tar xf "/dist/$archive"
cd "${archive%.tar.xz}"
export XDG_RUNTIME_DIR=/tmp/runtime XDG_CONFIG_HOME=/tmp/config XDG_STATE_HOME=/tmp/state
mkdir -m 700 "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME" "$XDG_STATE_HOME"
step install
./install.sh
step upgrade
./install.sh

step display
export DISPLAY=:99 WITTY_LOG=info
Xvfb :99 -screen 0 1280x800x24 -nolisten tcp -displayfd 3 3>"$XDG_RUNTIME_DIR/display" &
xvfb=$!
for ((i=0; i<100; i++)); do
  [[ -s $XDG_RUNTIME_DIR/display ]] && break
  kill -0 "$xvfb"
  sleep 0.1
done
[[ -s $XDG_RUNTIME_DIR/display ]]

step desktop
desktop="$HOME/.local/share/applications/witty.desktop"
client="$(sed -n 's/^Exec="\(.*\)"$/\1/p' "$desktop")"
[[ $client == "$HOME/.local/bin/witty" ]]
step screenshot
timeout -k 5 60 "$client" --screenshot "$png" 10000
[[ -s $png && -d $XDG_STATE_HOME/witty ]]
step uninstall
./install.sh --uninstall
for file in "$HOME"/.local/bin/{witty,witty-server,witty-tray,witty-keeper} "$desktop"; do
  [[ ! -e $file && ! -L $file ]] || { echo "still installed: $file"; exit 1; }
done
[[ -d $XDG_STATE_HOME/witty ]]
