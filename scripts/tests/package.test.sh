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
  printf 'Name: GLIBC_2.2.5\nName: GLIBC_2.4\n' >first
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
  image) [[ $2 == exists && -f built && $(<built) == "$3" ]] ;;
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

pass=0; fail=0
for test in $(compgen -A function t_); do
  mkdir "$TMP/$test"
  (set -e; cd "$TMP/$test"; "$test")
  if [[ $? == 0 ]]; then
    echo "PASS $test"; ((pass+=1))
  else
    echo "FAIL $test"; ((fail+=1))
  fi
done
echo "Passed: $pass, Failed: $fail"
(( fail == 0 ))
