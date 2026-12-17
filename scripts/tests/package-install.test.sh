#!/usr/bin/env bash
# Archive installer tests. Each case gets its own archive, HOME, data directory and command stand-ins.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)" || exit 1
trap 'rm -rf "$TMP"' EXIT
programs=(witty witty-server witty-tray witty-keeper)

build() {
  local program
  for program in "${programs[@]}"; do
    printf '#!/bin/sh\necho "%s %s"\n' "$program" "$1" >"$archive/bin/$program"
    chmod +x "$archive/bin/$program"
  done
}

setup() {
  unset SYSTEM ARCH LIBC GETCONF_STATUS PIDS
  export HOME="$PWD/home" XDG_DATA_HOME="$PWD/data"
  bin="$HOME/.local/bin"
  entry="$XDG_DATA_HOME/applications/witty.desktop"
  archive="$PWD/archive"
  tools="$PWD/tools"
  mkdir -p "$HOME" "$tools" "$archive"/{bin,scripts,assets}
  cp "$HERE/packaging/install.sh" "$archive/"
  cp "$HERE/scripts/install-desktop.sh" "$archive/scripts/"
  cp -r "$HERE/assets/icons" "$archive/assets/"
  build first
  cat >"$tools/uname" <<'STUB'
#!/bin/sh
case "$1" in
  -s) echo "${SYSTEM:-Linux}" ;;
  -m) echo "${ARCH:-x86_64}" ;;
  *) exit 1 ;;
esac
STUB
  cat >"$tools/getconf" <<'STUB'
#!/bin/sh
[ "$1" = GNU_LIBC_VERSION ] || exit 1
[ -z "${LIBC-glibc 2.39}" ] || echo "${LIBC-glibc 2.39}"
exit "${GETCONF_STATUS:-0}"
STUB
  cat >"$tools/pgrep" <<'STUB'
#!/bin/sh
[ "$*" = "-u $(id -u) -x witty-server" ] && [ -n "$PIDS" ] || exit 1
echo "$PIDS"
STUB
  chmod +x "$tools"/*
  export PATH="$tools:$bin:/usr/bin:/bin"
}

run_installer() {
  local want=$1 rc=0
  shift
  out="$("$archive/install.sh" "$@" 2>&1)" || rc=$?
  if [[ $rc != "$want" ]]; then
    echo "expected $want, got $rc: $out" >&2
    return 1
  fi
}

refused() {
  run_installer 1
  [[ $out == "install: $1 Nothing was installed." ]]
  [[ ! -e $bin && ! -e $entry ]]
}

t_installs_the_four_programs_and_the_desktop_files() {
  run_installer 0
  [[ $out == *'installed Witty in ~/.local/bin; start it from your app menu' ]]
  for program in "${programs[@]}"; do
    [[ $("$bin/$program") == "$program first" ]]
  done
  [[ -s $entry ]]
  [[ $(find "$XDG_DATA_HOME/icons" -type f -name 'witty*' -size +0c | wc -l) == 11 ]]
}

t_the_menu_entry_runs_the_installed_witty() {
  cp "$archive/bin/witty" "$tools/witty"
  run_installer 0
  grep -Fxq "Exec=\"$bin/witty\"" "$entry"
}

no_staged_files() {
  [[ -z $(find "$bin" -name '.witty-new-*') ]]
}

t_a_second_run_replaces_each_program_by_rename() {
  run_installer 0
  declare -A inode
  for program in "${programs[@]}"; do inode[$program]=$(stat -c %i "$bin/$program"); done
  build second
  run_installer 0
  for program in "${programs[@]}"; do
    [[ $("$bin/$program") == "$program second" ]]
    [[ $(stat -c %i "$bin/$program") != "${inode[$program]}" ]]
  done
  no_staged_files
}

failed_upgrade() {
  run_installer 1
  for program in "${programs[@]}"; do cmp "original/$program" "$bin/$program"; done
  no_staged_files
}

t_a_failed_copy_changes_nothing() {
  run_installer 0
  cp -r "$bin" original
  build second
  chmod 000 "$archive/bin/witty-keeper"
  failed_upgrade
  [[ $out == "install: $archive/bin/witty-keeper is missing; unpack the archive again. Nothing was installed." ]]
}

t_a_partial_copy_is_cleaned_up() {
  run_installer 0
  cp -r "$bin" original
  build second
  cat >"$tools/cp" <<'STUB'
#!/bin/bash
dest=${!#}
if [[ $dest == */.witty-new-witty-keeper.* ]]; then
  echo partial >"$dest"
  echo "failed after $(find "$HOME/.local/bin" -name '.witty-new-*' | wc -l) staged files" >&2
  exit 9
fi
exec /bin/cp "$@"
STUB
  chmod +x "$tools/cp"
  failed_upgrade
  [[ $out == *'failed after 4 staged files'* ]]
}

t_a_running_server_gets_the_upgrade_advice() {
  PIDS=$'72\n91' run_installer 0
  advice="install: Witty's server is running (pid 72 91) on the build it started with.
  Open a new Witty window. If it offers Upgrade…, choose it: your terminals move to this build and keep running.
  If it does not, the old server keeps running until File › Quit and End Everything, which ends every terminal."
  [[ $out == *"$advice"$'\ninstalled Witty '* ]]
}

t_skips_the_server_check_without_pgrep() {
  rm "$tools/pgrep"
  for tool in bash dirname mkdir cp mv install cat rm; do
    ln -s "$(command -v "$tool")" "$tools/$tool"
  done
  PATH="$tools:$bin" run_installer 0
  [[ $out != *'pgrep:'* && $out != *'server is'* ]]
  PATH="$tools:$bin" run_installer 0 --uninstall
  [[ $out != *'pgrep:'* && $out != *'server is'* ]]
}

t_warns_when_local_bin_is_not_on_path() {
  PATH="$tools:/usr/bin:/bin" run_installer 0
  grep -Fxq "install: ~/.local/bin is not on your PATH, so a shell will not find witty (the app menu entry works without it). Add it to PATH in your shell's startup file." <<<"$out"
}

t_warns_when_another_witty_comes_first() {
  cp "$archive/bin/witty" "$tools/witty"
  run_installer 0
  grep -Fxq "install: the witty a shell runs is $tools/witty, not ~/.local/bin/witty. Put ~/.local/bin first on PATH. If you uninstall a checkout build, rerun ./install.sh from this download to restore the menu entry and icons." <<<"$out"
}

t_names_the_other_witty_when_local_bin_is_not_on_path() {
  cp "$archive/bin/witty" "$tools/witty"
  PATH="$tools:/usr/bin:/bin" run_installer 0
  [[ $out == *"install: the witty a shell runs is $tools/witty, not ~/.local/bin/witty."* ]]
  [[ $out != *'a shell will not find witty'* ]]
}

t_no_warning_when_local_bin_comes_first() {
  cp "$archive/bin/witty" "$tools/witty"
  ln -s "$bin" "$HOME/linked"
  for dir in "$bin" "$bin/" "$HOME/linked"; do
    PATH="$dir:$tools:/usr/bin:/bin" run_installer 0
    [[ $out != *'install: '* ]]
  done
}

t_refuses_another_system_before_copying() {
  ARCH=aarch64 refused 'Witty runs on x86-64 Linux; this system is Linux aarch64.'
  SYSTEM=Darwin refused 'Witty runs on x86-64 Linux; this system is Darwin x86_64.'
}

t_refuses_an_old_or_unknown_c_library() {
  LIBC='glibc 2.31' refused 'Witty needs glibc 2.35 or newer; this system has glibc 2.31.'
  unknown="Witty needs glibc 2.35 or newer; this system's C library is not glibc, or its version could not be read."
  LIBC='' GETCONF_STATUS=1 refused "$unknown"
  LIBC='glibc 2.39' GETCONF_STATUS=1 refused "$unknown"
  LIBC='glibc 2.39junk' refused "$unknown"
  LIBC='musl 2.39' refused "$unknown"
}

t_accepts_glibc_from_the_minimum_up() {
  for version in 2.35 2.100 3.0; do
    build "$version"
    LIBC="glibc $version" run_installer 0
    [[ $("$bin/witty") == "witty $version" ]]
  done
}

t_refuses_a_missing_program() {
  rm "$archive/bin/witty-tray"
  refused "$archive/bin/witty-tray is missing; unpack the archive again."
}

t_runs_from_another_folder_and_a_path_with_spaces() {
  mkdir 'my downloads'
  mv "$archive" 'my downloads/'
  archive="${PWD#/}/my downloads/archive"
  cd /
  CDPATH=. run_installer 0
  [[ $("$bin/witty") == 'witty first' && -s $entry ]]
}

t_uninstall_removes_exactly_what_it_installed() {
  run_installer 0
  cp "$bin/witty" "$bin/other"
  mkdir -p "$HOME/.config/witty" "$HOME/.local/state/witty"
  echo settings >"$HOME/.config/witty/config.toml"
  echo sessions >"$HOME/.local/state/witty/sessions.json"
  SYSTEM=Darwin run_installer 0 --uninstall
  [[ $out == *'removed Witty; your settings and sessions are kept'* ]]
  [[ $("$bin/other") == 'witty first' ]]
  [[ $(<"$HOME/.config/witty/config.toml") == settings ]]
  [[ $(<"$HOME/.local/state/witty/sessions.json") == sessions ]]
  [[ -z $(find "$bin" "$XDG_DATA_HOME" -name 'witty*') ]]
}

t_uninstall_names_a_running_server() {
  run_installer 0
  PIDS=91 run_installer 0 --uninstall
  grep -Fxq "uninstall: Witty's server is still running (pid 91). Quit it with File › Quit and End Everything, which ends every terminal." <<<"$out"
}

t_rejects_unknown_arguments() {
  run_installer 2 --bogus
  run_installer 2 --uninstall --uninstall
  run_installer 2 ''
  [[ ! -e $bin && ! -e $entry ]]
}

pass=0; fail=0
for test in $(compgen -A function t_); do
  (set -e; mkdir "$TMP/$test"; cd "$TMP/$test"; setup; "$test")
  if [[ $? == 0 ]]; then
    echo "PASS $test"; ((pass+=1))
  else
    echo "FAIL $test"; ((fail+=1))
  fi
done
echo "Passed: $pass, Failed: $fail"
(( fail == 0 ))
