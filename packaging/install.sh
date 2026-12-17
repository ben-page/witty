#!/usr/bin/env bash
# Run ./install.sh from an unpacked download to install or upgrade for the current user, without root.
# Check x86-64 Linux, glibc and the four programs before writing. Stage every copy in ~/.local/bin before
# renaming each into place so running programs keep their old files. The renames are atomic per file.
# Install the desktop entry and icons via install-desktop.sh under XDG_DATA_HOME (default ~/.local/share).
# Warn about PATH and report a running server when pgrep is available. Never stop it or end a terminal.
# ./install.sh --uninstall removes the four programs and desktop files, keeping settings and sessions.
# Exit 0 on success, 1 on refusal or failure, 2 for bad arguments. package.sh reads MIN_GLIBC below.
set -euo pipefail
MIN_GLIBC=2.35
programs=(witty witty-server witty-tray witty-keeper)

if (( $# > 1 )) || [[ $# == 1 && $1 != --uninstall ]]; then
  echo "usage: $0 [--uninstall]" >&2
  exit 2
fi
trap 'exit 1' ERR
unset CDPATH
root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
bin="$HOME/.local/bin"

server_pids() {
  command -v pgrep >/dev/null && pgrep -x witty-server
}

if [[ ${1:-} == --uninstall ]]; then
  for program in "${programs[@]}"; do rm -f "$bin/$program"; done
  bash "$root/scripts/install-desktop.sh" --uninstall
  echo 'removed Witty; your settings and sessions are kept'
  if pids="$(server_pids)"; then
    echo "uninstall: Witty's server is still running (pid ${pids//$'\n'/ }). Quit it with File › Quit and End Everything, which ends every terminal."
  fi
  exit 0
fi

refuse() {
  echo "install: $1 Nothing was installed." >&2
  exit 1
}

system="$(uname -s)"
arch="$(uname -m)"
[[ $system == Linux && $arch == x86_64 ]] || refuse "Witty runs on x86-64 Linux; this system is $system $arch."

need="Witty needs glibc $MIN_GLIBC or newer"
if ! libc="$(getconf GNU_LIBC_VERSION 2>/dev/null)" || [[ ! $libc =~ ^glibc\ ([0-9]+)\.([0-9]+)$ ]]; then
  refuse "$need; this system's C library is not glibc, or its version could not be read."
fi
major=$((10#${BASH_REMATCH[1]}))
minor=$((10#${BASH_REMATCH[2]}))
if (( major < ${MIN_GLIBC%.*} || (major == ${MIN_GLIBC%.*} && minor < ${MIN_GLIBC#*.}) )); then
  refuse "$need; this system has $libc."
fi
for program in "${programs[@]}"; do
  src="$root/bin/$program"
  [[ -f $src && -x $src ]] || refuse "$src is missing; unpack the archive again."
done

mkdir -p "$bin"
cleanup() {
  for program in "${programs[@]}"; do rm -f "$bin/.witty-new-$program.$$"; done
}
trap cleanup EXIT
for program in "${programs[@]}"; do
  cp -T --remove-destination --preserve=mode "$root/bin/$program" "$bin/.witty-new-$program.$$"
done
for program in "${programs[@]}"; do
  mv -fT "$bin/.witty-new-$program.$$" "$bin/$program"
done
trap - EXIT
bash "$root/scripts/install-desktop.sh" --bin "$bin/witty"

if other="$(command -v witty)" && [[ $other != "$bin/witty" && $other != "$bin//witty" ]]; then
  echo "install: the witty a shell runs is $other, not ~/.local/bin/witty. Remove the other copy (from a checkout: scripts/install.sh --uninstall there), or put ~/.local/bin first on PATH." >&2
elif [[ :$PATH: != *":$bin:"* && :$PATH: != *":$bin/:"* ]]; then
  echo "install: ~/.local/bin is not on your PATH, so a shell will not find witty (the app menu entry works without it). Add it to PATH in your shell's startup file." >&2
fi
if pids="$(server_pids)"; then
  echo "install: Witty's server is running (pid ${pids//$'\n'/ }) on the build it started with.
  Open a new Witty window. If it offers Upgrade…, choose it: your terminals move to this build and keep running.
  If it does not, the old server keeps running until File › Quit and End Everything, which ends every terminal."
fi
echo 'installed Witty in ~/.local/bin; start it from your app menu'
