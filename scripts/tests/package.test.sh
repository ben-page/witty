#!/usr/bin/env bash
# Packaging checks against disposable repositories, binaries and command stand-ins.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)" || exit 1
trap 'rm -rf "$TMP"' EXIT
source "$HERE/scripts/install.sh"
set +e
source "$HERE/scripts/package.sh"
cd "$TMP" || exit 1

# Distinguish a refused input from a shell error or missing program.
refuses() {
  local rc=0
  "$@" >"$TMP/out" 2>&1 || rc=$?
  [[ $rc == 1 ]]
}

t_version_is_the_workspace_packages() {
  cat >Cargo.toml <<'TOML'
[workspace.dependencies]
x = { version = "9.9.9" }
[workspace.package]
version = "0.1.0-preview.1"
[package]
version = "7.7.7"
TOML
  [[ $(workspace_version Cargo.toml) == 0.1.0-preview.1 ]]
}

t_a_bad_version_is_refused() {
  local value
  for value in '0.1' 'v0.1.0' '0.1.0 beta'; do
    printf '[workspace.package]\nversion = "%s"\n' "$value" >Cargo.toml
    refuses workspace_version Cargo.toml
  done
  printf '[package]\nversion = "7.7.7"\n' >Cargo.toml
  refuses workspace_version Cargo.toml
}

t_label_names_a_preview() {
  [[ $(release_label 0.1.0-preview.1) == 'preview 1' ]]
  [[ $(release_label 0.1.0-preview.12) == 'preview 12' ]]
  [[ $(release_label 1.0.0) == '1.0.0' ]]
  [[ $(release_label 1.0.0-rc.1) == '1.0.0-rc.1' ]]
}

t_bin_of_reads_each_apps_program() {
  local folder pkg names=()
  while read -r folder pkg; do
    names+=("$(bin_of "$HERE/apps/$folder")")
  done < <(apps)
  [[ ${names[*]} == 'witty witty-server witty-tray witty-keeper' ]]
}

t_a_dirty_tree_is_refused() {
  git init -q repo
  cd repo
  echo ignored >.gitignore
  touch tracked ignored
  git add -- tracked .gitignore
  git -c user.name=Tester -c user.email=test@example.org commit -qm fixture
  require_clean .
  echo edit > tracked
  refuses require_clean .
  [[ $(<"$TMP/out") == $'package: the tree has uncommitted changes:\n M tracked'* ]]
  git add -- tracked
  refuses require_clean .
  [[ $(<"$TMP/out") == $'package: the tree has uncommitted changes:\nM  tracked'* ]]
  git restore --source=HEAD --staged --worktree tracked
  touch untracked
  refuses require_clean .
  grep -Fxq '?? untracked' "$TMP/out"
}

t_max_glibc_takes_the_highest() {
  mkdir bin
  cat >bin/readelf <<'STUB'
#!/bin/bash
[[ $1 == -V && $2 == -W ]] || exit 2
shift 2
cat -- "$@"
STUB
  chmod +x bin/readelf
  printf 'File: /tmp/GLIBC_9.9/witty\nName: GLIBC_2.2.5\nName: GLIBC_2.4\n' >first
  printf 'Name: GLIBC_2.34\nName: GLIBC_2.35\nName: GLIBC_PRIVATE\n' >second
  [[ $(PATH="$PWD/bin:$PATH" max_glibc first second) == 2.35 ]]
}

t_version_at_least_compares_numerically() {
  version_at_least 2.35 2.35
  version_at_least 2.100 2.35
  version_at_least 3.0 2.35
  refuses version_at_least 2.4 2.35
}

t_home_leaks_names_each_file() {
  local FAKEHOME="$TMP/fake home"
  printf '\0%s/x' "$FAKEHOME" >'home path'
  printf '\0/root/.cargo' >root
  printf '\0clean' >clean
  refuses home_leaks "$FAKEHOME" 'home path' root clean
  [[ $(<"$TMP/out") == $'home path\nroot' ]]
  home_leaks "$FAKEHOME" clean
}

# The linker stores string constants end to end: AT-SPI's root object is followed by whatever constant comes next.
t_home_leaks_ignores_the_accessibility_root() {
  printf '\0/org/a11y/atspi/accessible/root/org/a11y/atspi/cache' >accessible
  home_leaks /home/example accessible
  printf '/root/.cargo' >>accessible
  refuses home_leaks /home/example accessible
}

t_no_engine_is_refused() {
  mkdir engines
  PATH="$PWD/engines" refuses container_engine
  [[ $(<"$TMP/out") == 'package: needs podman or docker' ]]
  touch engines/docker
  chmod +x engines/docker
  [[ $(PATH="$PWD/engines" container_engine) == docker ]]
  cp engines/docker engines/podman
  [[ $(PATH="$PWD/engines" container_engine) == podman ]]
}

fake_engine() {
  export HOME="$PWD/test home" PATH="$PWD/tools:$PATH"
  mkdir "$HOME" tools packaging
  printf '[toolchain]\nchannel = "1.99"\n' >rust-toolchain.toml
  echo 'FROM scratch' >packaging/Containerfile
  cat >tools/podman <<'STUB'
#!/bin/bash
printf '%s\n' "${0##*/}" "$@" >>args
case "$1" in
  image)
    if [[ -f broken ]]; then echo 'storage error' >&2; exit 125; fi
    [[ $2 == exists && -f built && $(<built) == "$3" ]] ;;
  build)
    while [[ $# -gt 0 && $1 != -t ]]; do shift; done
    echo "$2" >built
    echo progress ;;
  run) ;;
  *) exit 2 ;;
esac
STUB
  chmod +x tools/podman
  cp tools/podman tools/docker
}

t_the_image_is_built_once() {
  fake_engine
  local digest tag
  digest="$(sha256sum packaging/Containerfile)"
  tag="witty-package:1.99-${digest:0:12}"
  [[ $(build_image podman) == "$tag" ]]
  [[ $(grep -cx build args) == 1 ]]
  grep -Fxq -- 'RUST_CHANNEL=1.99' args
  [[ $(build_image podman) == "$tag" ]]
  [[ $(grep -cx build args) == 1 ]]
}

t_a_podman_probe_error_stops_the_build() {
  fake_engine
  touch broken
  refuses build_image podman
  grep -Fq 'storage error' "$TMP/out"
  [[ ! -e built ]]
}

t_the_build_mounts_the_repo_read_only() {
  fake_engine
  run_build podman image "$PWD/out dir"
  local arg
  for arg in run --userns=keep-id "$PWD:/src:ro" "$PWD/target/package/cargo:/cargo" \
    "$PWD/target/package/target:/target" "$PWD/out dir:/out" CARGO_HOME=/cargo \
    CARGO_TARGET_DIR=/target RUSTUP_TOOLCHAIN=1.99 HOME=/tmp/build-home; do
    grep -Fxq -- "$arg" args
  done
  [[ $(tail -n 3 args) == $'image\n/src/scripts/package.sh\n--in-container' ]]
  if grep -Fq -- "$HOME" args; then return 1; fi
}

t_docker_runs_as_the_user() {
  fake_engine
  run_build docker image target/package/out
  grep -Fxq docker args
  grep -Fxq -- "$PWD/target/package/out:/out" args
  grep -Fxq -- --user args
  grep -Fxq -- "$(id -u):$(id -g)" args
  if grep -q -- --userns args; then return 1; fi
}

top=witty-0.1.0-preview.1-x86_64-linux
archive=$top.tar.xz
debug=$top-debug.tar.xz

package_fixture() {
  unset STUB_GLIBC STUB_LEAK
  export HOME="$PWD/home" XDG_DATA_HOME="$PWD/data" PATH="$PWD/tools:/usr/bin:/bin"
  mkdir "$HOME" tools
  cat >tools/podman <<'STUB'
#!/bin/bash
set -eu
echo "$1" >>"$HOME/engine"
case $1 in
  image) [[ $2 == exists ]] ;;
  build) exit 0 ;;
  run)
    for arg in "$@"; do
      if [[ $arg == *:/out ]]; then out=${arg%:/out}; fi
    done
    mkdir "$out"/{bin,debug,about}
    for program in witty witty-server witty-tray witty-keeper; do
      echo "$program" >"$out/bin/$program"
      chmod 0755 "$out/bin/$program"
      echo symbols >"$out/debug/$program.debug"
    done
    for dir in client server tray keeper; do cp client.json "$out/about/$dir.json"; done
    echo "${STUB_GLIBC:-2.35}" >"$out/glibc.txt"
    if [[ ${STUB_LEAK:-0} == 1 ]]; then echo "$HOME/src" >>"$out/bin/witty"; fi ;;
  *) exit 2 ;;
esac
STUB
  chmod +x tools/podman
  git init -q repo
  cd repo
  echo /target/ >.gitignore
  printf '[workspace.package]\nversion = "0.1.0-preview.1"\n' >Cargo.toml
  cp "$HERE"/{rust-toolchain.toml,LICENSE-*,scripts/tests/fixtures/notices/client.json} .
  mkdir -p scripts assets/fonts
  cp "$HERE"/scripts/{package.sh,install.sh,install-desktop.sh,notices.py} scripts/
  cp -r "$HERE/packaging" .
  : >packaging/licenses/crates.txt
  : >packaging/licenses/supplemental.txt
  cp -r "$HERE/assets/icons" assets/
  cp "$HERE/assets/fonts/OFL.txt" assets/fonts/
  cp "$HERE/assets/fonts/Monaspace-LICENSE.txt" assets/fonts/
  touch assets/fonts/Inter-Regular.ttf assets/fonts/MonaspaceNeonNF-Regular.otf
  mkdir -p crates/witty-config/src/schema
  cp -r "$HERE/crates/witty-config/src/schema/schemes" crates/witty-config/src/schema/
  local folder pkg
  while read -r folder pkg; do
    mkdir -p "apps/$folder"
    cp "$HERE/apps/$folder/Cargo.toml" "apps/$folder/"
  done < <(apps)
  git add -- .gitignore Cargo.toml rust-toolchain.toml LICENSE-* client.json apps assets crates scripts packaging
  git -c user.name=Tester -c user.email=test@example.org commit -qm fixture
}

t_outputs_are_named_by_the_version() {
  package_fixture
  scripts/package.sh >"$HOME/log"
  [[ $(tail -1 "$HOME/log") == "package: built $(git rev-parse HEAD) as $archive" ]]
  diff -u <(printf '%s\n' "$archive" "$archive.sha256" "$debug" release.json | sort) \
    <(find target/dist -mindepth 1 -printf '%P\n' | sort)
  [[ -z $(find target/package -name 'run.*') ]]
}

t_the_sum_checks_with_sha256sum() {
  package_fixture
  scripts/package.sh
  cd target/dist
  sha256sum -c "$archive.sha256"
  [[ $(<"$archive.sha256") == "$(sha256sum "$archive")" ]]
}

t_release_json_is_the_contract() {
  package_fixture
  scripts/package.sh
  cd target/dist
  python3 -I - "$archive" "$(stat -c %s "$archive")" "$(sha256sum "$archive")" <<'PY'
import json, sys
with open("release.json") as f:
    release = json.load(f)
assert type(release["size"]) is int
assert release == {
    "version": "0.1.0-preview.1", "label": "preview 1", "tag": "v0.1.0-preview.1",
    "archive": sys.argv[1], "size": int(sys.argv[2]), "sha256": sys.argv[3].split()[0]
}, release
PY
}

t_the_archive_has_one_top_folder_and_the_layout() {
  package_fixture
  scripts/package.sh
  local program
  tar tf "target/dist/$archive" >"$HOME/list"
  while IFS= read -r path; do
    [[ $path == "$top/"* && $path != *.debug ]]
  done <"$HOME/list"
  tar xf "target/dist/$archive" -C "$HOME"
  local root="$HOME/$top"
  cmp packaging/install.sh "$root/install.sh"
  cmp packaging/README "$root/README"
  cmp LICENSE-MIT "$root/LICENSE-MIT"
  cmp LICENSE-APACHE "$root/LICENSE-APACHE"
  cmp scripts/install-desktop.sh "$root/scripts/install-desktop.sh"
  diff -r assets/icons "$root/assets/icons"
  grep -Fxq 'paint 1.2.3' "$root/THIRD-PARTY-NOTICES.txt"
  for program in witty witty-server witty-tray witty-keeper; do
    [[ $(stat -c %a "$root/bin/$program") == 755 ]]
  done
  diff -u <(printf '%s\n' "$top-debug/" "$top-debug/"witty{,-server,-tray,-keeper}.debug | sort) \
    <(tar tf "target/dist/$debug" | sort)
}

t_the_staged_archive_installs() {
  package_fixture
  scripts/package.sh
  tar xf "target/dist/$archive" -C "$HOME"
  printf '#!/bin/sh\ncase $1 in -s) echo Linux ;; -m) echo x86_64 ;; esac\n' >../tools/uname
  printf '#!/bin/sh\necho glibc 2.39\n' >../tools/getconf
  printf '#!/bin/sh\nexit 1\n' >../tools/pgrep
  chmod +x ../tools/*
  cd "$HOME/$top"
  ./install.sh
  [[ -s $XDG_DATA_HOME/applications/witty.desktop ]]
}

unchanged_dist() {
  diff -r "$HOME/before" target/dist
  [[ -z $(find target/package -name 'run.*') ]]
}

t_a_failed_run_writes_nothing() {
  package_fixture
  scripts/package.sh
  cp -r target/dist "$HOME/before"
  STUB_GLIBC=2.39 refuses scripts/package.sh
  grep -Fq 2.39 "$TMP/out"
  grep -Fq 2.35 "$TMP/out"
  unchanged_dist
  STUB_LEAK=1 refuses scripts/package.sh
  grep -Fq bin/witty "$TMP/out"
  unchanged_dist
  printf '#!/bin/sh\necho partial\nexit 1\n' >../tools/xz
  chmod +x ../tools/xz
  refuses scripts/package.sh
  unchanged_dist
}

t_a_failed_publish_restores_earlier_files() {
  package_fixture
  mkdir -p target/dist/smoke
  echo previous >"target/dist/$archive"
  echo earlier >target/dist/release.json
  cp -r target/dist "$HOME/before"
  cat >../tools/mv <<'STUB'
#!/bin/bash
if [[ ${!#} == target/dist/*-debug.tar.xz ]]; then
  touch "$HOME/failed-move"
  exit 1
fi
exec /usr/bin/mv "$@"
STUB
  chmod +x ../tools/mv
  refuses scripts/package.sh
  [[ -e $HOME/failed-move ]]
  unchanged_dist
}

t_other_versions_files_stay() {
  package_fixture
  mkdir -p target/dist
  local old=target/dist/witty-0.0.9-x86_64-linux-debug.tar.xz
  echo old >"$old"
  scripts/package.sh
  [[ $(<"$old") == old ]]
}

t_a_dirty_tree_writes_nothing() {
  package_fixture
  local rc=0
  scripts/package.sh --unknown >"$HOME/log" 2>&1 || rc=$?
  [[ $rc == 2 && ! -e target && ! -e $HOME/engine ]]
  touch untracked
  rc=0
  scripts/package.sh >"$HOME/log" 2>&1 || rc=$?
  [[ $rc == 2 && ! -e target && ! -e $HOME/engine ]]
  grep -Fq '?? untracked' "$HOME/log"
}

pass=0; fail=0
for test in $(compgen -A function t_); do
  mkdir "$TMP/$test"
  (set -e; cd "$TMP/$test"; "$test") >"$TMP/log" 2>&1
  if [[ $? == 0 ]]; then
    echo "PASS $test"; ((pass+=1))
  else
    cat "$TMP/log"
    echo "FAIL $test"; ((fail+=1))
  fi
done
echo "Passed: $pass, Failed: $fail"
(( fail == 0 ))
