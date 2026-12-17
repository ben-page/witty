#!/usr/bin/env bash
# Installs Witty for the current user (no root): every binary with `cargo install --locked` from this checkout
# (`witty`, `witty-server`, `witty-tray`, `witty-keeper`; the server starts `witty-tray` from its own directory),
# then the desktop entry and icons (scripts/install-desktop.sh). Run it again after pulling to upgrade.
# `--uninstall` removes the binaries and the desktop files. A running server keeps its old build until restarted.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# "<path under apps/> <package>" for every binary Witty ships.
apps() {
  echo "client witty-client-app"
  echo "server witty-server-app"
  echo "tray witty-tray-app"
  echo "keeper witty-keeper-app"
}
# Sourced (by scripts/check.sh and scripts/bench-common.sh), this file only defines `apps`.
[[ "${BASH_SOURCE[0]}" != "$0" ]] && return 0
usage() { echo "usage: $0 [--uninstall]" >&2; exit 2; }
[ $# -le 1 ] || usage
mode=install
case "${1:-}" in
  "") ;;
  --uninstall) mode=uninstall ;;
  *) usage ;;
esac

if [ "$mode" = uninstall ]; then
  while read -r _ pkg; do
    cargo uninstall "$pkg" || echo "install: $pkg was not installed" >&2
  done < <(apps)
  bash "$root/scripts/install-desktop.sh" --uninstall
  exit 0
fi

while read -r dir _; do
  cargo install --locked --path "$root/apps/$dir"
done < <(apps)
# Where `cargo install` puts `witty`: cargo's root is CARGO_INSTALL_ROOT, else CARGO_HOME, else ~/.cargo. (A cargo
# config `install.root` is not read.) The desktop entry names exactly this file, whatever else on PATH is `witty`.
witty="${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}/bin/witty"
if [ ! -f "$witty" ] || [ ! -x "$witty" ]; then
  echo "install: cargo did not leave an executable at $witty" >&2
  exit 1
fi
bash "$root/scripts/install-desktop.sh" --bin "$witty"

if pids="$(pgrep -x witty-server)"; then
  echo "install: witty-server is running (pid ${pids//$'\n'/ }) on its old build; restart it to use the new one"
  echo "  (restarting ends its terminals)."
fi
echo "installed Witty"
