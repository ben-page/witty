#!/usr/bin/env bash
# Never pull, install or launch anything. The fake engine runs in a disposable checkout.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
tmp="$(mktemp -d)" || exit 1
trap 'rm -rf "$tmp"' EXIT
archive=witty-1.2.3-x86_64-linux.tar.xz
summary=target/dist/smoke/summary.txt

fixture() {
  mkdir -p scripts packaging target/dist tools
  cp "$root"/scripts/package{,-smoke}.sh scripts/
  touch packaging/smoke-in-container.sh
  echo fixture | tee "target/dist/$archive" "target/dist/$archive.sha256" >/dev/null
  printf '{"archive":"%s"}\n' "$archive" >target/dist/release.json
  export PATH="$PWD/tools:$PATH" STUB_FAIL='' STUB_NO_PNG='' STUB_FAIL_STEP=''
  cat >tools/podman <<'STUB'
#!/bin/bash
set -eu
echo "$*" >>calls
case $1 in
  pull)
    [[ $STUB_FAIL_STEP != pull ]] || exit 1
    echo "${2##*/}" >image ;;
  image)
    [[ $2 == inspect ]]
    [[ $STUB_FAIL_STEP != inspect ]] || exit 1
    printf '%s@sha256:%064d\n' "${!#%:*}" 1 ;;
  run)
    image="$(<image)"
    name=${image/:/-}
    echo "smoke: screenshot"
    [[ $image != "$STUB_FAIL" ]] || exit 1
    if [[ $image != "$STUB_NO_PNG" ]]; then
      echo png >"target/dist/smoke/$name.png"
    fi
    echo "smoke: done" ;;
  *) exit 2 ;;
esac
STUB
  chmod +x tools/podman
  ln -s podman tools/docker
}

run_smoke() {
  local want=$1 rc=0
  shift
  scripts/package-smoke.sh "$@" >log 2>&1 || rc=$?
  [[ $rc == "$want" ]] || { cat log; echo "expected $want, got $rc"; return 1; }
}

t_each_image_runs_with_the_archive_read_only() {
  run_smoke 0
  [[ $(grep -c '^run ' calls) == 6 && $(wc -l <"$summary") == 6 ]]
  local image name digest tier
  printf -v digest 'sha256:%064d' 1
  for image in ubuntu:24.04 ubuntu:26.04 debian:13 fedora:45 ubuntu:22.04 debian:12; do
    name=${image/:/-}
    tier=must
    case $image in ubuntu:22.04|debian:12) tier=tried ;; esac
    grep -Fxq "$image@$digest $tier PASS done" "$summary"
    grep -F " $PWD/target/dist:/dist:ro " calls | grep -F " $PWD/target/dist/smoke:/out:rw " |
      grep -F "docker.io/library/${image%:*}@$digest " | grep -Fq " /smoke-in-container.sh $archive $name"
    grep -Fxq 'smoke: done' "target/dist/smoke/$name.log"
    [[ -s target/dist/smoke/$name.png ]]
  done
}

t_a_must_pass_failure_fails_the_run() {
  STUB_FAIL=debian:13 run_smoke 1
  grep -Eq '^debian:13@[^ ]+ must FAIL screenshot$' "$summary"
  [[ $(wc -l <"$summary") == 6 ]]
}

t_a_tried_failure_is_reported_not_fatal() {
  STUB_FAIL=ubuntu:22.04 run_smoke 0
  grep -Eq '^ubuntu:22.04@[^ ]+ tried FAIL screenshot$' "$summary"
}

t_image_failures_name_the_step_and_skip_the_run() {
  local step
  for step in pull inspect; do
    STUB_FAIL_STEP=$step run_smoke 1 --only debian:13
    grep -Fxq "debian:13@unknown must FAIL $step" "$summary"
    if grep -q '^run ' calls; then return 1; fi
  done
}

t_missing_or_invalid_release_json_is_refused() {
  local data
  rm target/dist/release.json
  for data in '' '{' '{}' '{"archive":false}' '{"archive":"bad"}'; do
    if [[ -n $data ]]; then echo "$data" >target/dist/release.json; fi
    run_smoke 2
    [[ $(<log) == 'package-smoke: '*release.json* && $(wc -l <log) == 1 && ! -e calls ]]
  done
}

t_bad_arguments_and_missing_archive_are_refused() {
  run_smoke 2 --only fedora:latest
  run_smoke 2 --only
  run_smoke 2 --all
  rm "target/dist/$archive"
  run_smoke 2
  [[ ! -e calls ]]
}

t_only_runs_one_image() {
  run_smoke 0 --only debian:12
  [[ $(grep -c '^run ' calls) == 1 && $(wc -l <"$summary") == 1 ]]
  grep -Eq '^debian:12@[^ ]+ tried PASS done$' "$summary"
}

t_a_previous_screenshot_cannot_pass_a_new_run() {
  run_smoke 0 --only fedora:45
  STUB_NO_PNG=fedora:45 run_smoke 1 --only fedora:45
  grep -Eq '^fedora:45@[^ ]+ must FAIL screenshot$' "$summary"
  [[ ! -e target/dist/smoke/fedora-45.png ]]
}

pass=0; fail=0
for test in $(compgen -A function t_); do
  mkdir "$tmp/$test"
  (set -e; cd "$tmp/$test"; fixture; "$test")
  if [[ $? == 0 ]]; then
    echo "PASS $test"; ((pass+=1))
  else
    echo "FAIL $test"; ((fail+=1))
  fi
done
echo "Passed: $pass, Failed: $fail"
(( fail == 0 ))
