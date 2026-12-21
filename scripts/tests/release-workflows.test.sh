#!/usr/bin/env bash
# Checks on .github/workflows/build.yml and .github/workflows/release.yml without adding YAML deps to the Rust gate.
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.." || exit 1
build_wf=.github/workflows/build.yml
release_wf=.github/workflows/release.yml
PASS=0; FAIL=0

workflows_exist() {
  [[ -f $build_wf && -f $release_wf ]]
}

every_action_is_pinned_to_a_sha() {
  local wf line count=0
  for wf in "$build_wf" "$release_wf"; do
    [[ -f $wf ]] || return 1
    while IFS= read -r line; do
      [[ $line == *uses:* ]] || continue
      [[ $line =~ @[0-9a-f]{40}[[:space:]]+#\ v[0-9.]+$ ]] || return 1
      ((count+=1))
    done < "$wf"
  done
  [[ $count -ge 6 ]]
}

every_checkout_disables_persisted_credentials() {
  local wf
  for wf in "$build_wf" "$release_wf"; do
    [[ -f $wf ]] || return 1
    python3 -I - "$wf" <<'PY' || return 1
import sys

lines = open(sys.argv[1], encoding="utf-8").read().splitlines()
found = 0
for i, line in enumerate(lines):
    if "uses: actions/checkout@" not in line:
        continue
    found += 1
    window = "\n".join(lines[i + 1 : i + 6])
    if "persist-credentials: false" not in window:
        sys.exit(1)
if found == 0:
    sys.exit(1)
PY
  done
}

build_workflow_has_no_write_permissions() {
  [[ -f $build_wf ]] || return 1
  diff -u - <(grep -E 'permissions:|write|^  [a-z-]+:' "$build_wf" | grep -vE '^  (push|workflow_dispatch|group|cancel-in-progress):') <<'EXPECTED'
permissions: { contents: read }
  package:
EXPECTED
}

release_workflow_grants_write_only_to_release_job() {
  [[ -f $release_wf ]] || return 1
  diff -u - <(grep -E 'permissions:|write|^  [a-z-]+:' "$release_wf" | grep -vE '^  (workflow_dispatch):') <<'EXPECTED'
permissions: { contents: read }
  github-release:
    permissions: { actions: read, contents: write }
EXPECTED
}

build_triggers_on_main_code_push_and_dispatch() {
  [[ -f $build_wf ]] || return 1
  diff -u - <(sed -n '/^on:/,/^  workflow_dispatch:/p' "$build_wf") <<'EXPECTED'
on:
  push:
    branches: [main]
    paths:
      - 'apps/**'
      - 'assets/**'
      - 'crates/**'
      - 'packaging/**'
      - 'scripts/ci-release.sh'
      - 'scripts/install.sh'
      - 'scripts/install-desktop.sh'
      - 'scripts/notices.py'
      - 'scripts/package.sh'
      - 'scripts/package-smoke.sh'
      - 'Cargo.toml'
      - 'Cargo.lock'
      - 'rust-toolchain.toml'
      - 'LICENSE-APACHE'
      - 'LICENSE-MIT'
      - '.github/workflows/build.yml'
  workflow_dispatch:
EXPECTED
}

build_caches_with_the_packaging_engine() {
  # Hosted runners can have both engines, each with a separate image store.
  grep -Fq 'source scripts/package.sh' "$build_wf" &&
  grep -Fq 'engine="$(container_engine)"' "$build_wf" &&
  grep -Fq 'echo "PACKAGE_ENGINE=$engine" >> "$GITHUB_ENV"' "$build_wf" &&
  grep -Fq '"$PACKAGE_ENGINE" load --input target/package/image.tar.gz' "$build_wf" &&
  grep -Fq '"$PACKAGE_ENGINE" save "$IMAGE_TAG"' "$build_wf"
}

release_triggers_only_on_workflow_dispatch() {
  [[ -f $release_wf ]] || return 1
  python3 -I - "$release_wf" <<'PY'
import sys

lines = open(sys.argv[1], encoding="utf-8").read().splitlines()
in_on = False
events = []
for line in lines:
    if line == "on:":
        in_on = True
        continue
    if in_on:
        if line and not line.startswith(" "):
            break
        if line.startswith("  ") and not line.startswith("    ") and line.rstrip().endswith(":"):
            events.append(line.strip()[:-1])
sys.exit(0 if events == ["workflow_dispatch"] else 1)
PY
}

no_pull_request_target() {
  local wf
  for wf in "$build_wf" "$release_wf"; do
    [[ -f $wf ]] || return 1
    if grep -q pull_request_target "$wf"; then return 1; fi
  done
}

no_debug_archive_uploaded() {
  local wf
  for wf in "$build_wf" "$release_wf"; do
    [[ -f $wf ]] || return 1
    if grep -q -- '-debug\.tar\.xz' "$wf"; then return 1; fi
  done
  grep -Fq 'path: target/dist/release-package' "$build_wf"
}

no_untrusted_expression_interpolation_in_run_blocks() {
  local wf
  for wf in "$build_wf" "$release_wf"; do
    [[ -f $wf ]] || return 1
    python3 -I - "$wf" <<'PY' || return 1
import re, sys

lines = open(sys.argv[1], encoding="utf-8").read().splitlines()
in_run = False
run_indent = 0
expr = re.compile(r'\$\{\{[^}]*\b(?:inputs|github\.event)\.')
for line in lines:
    stripped = line.lstrip(" ")
    indent = len(line) - len(stripped)
    if re.match(r'^(?:-\s+)?run:\s*', stripped):
        if expr.search(stripped):
            sys.exit(1)
        if stripped.rstrip().endswith("|") or stripped.rstrip().endswith(">"):
            in_run = True
            run_indent = indent
        else:
            in_run = False
        continue
    if in_run:
        if stripped == "":
            continue
        if indent <= run_indent:
            in_run = False
        elif expr.search(line):
            sys.exit(1)
PY
  done
}

release_workflow_uses_draft_creator_and_serialized_concurrency() {
  [[ -f $release_wf ]] || return 1
  grep -Fxq 'concurrency: { group: release, cancel-in-progress: false }' "$release_wf" &&
  grep -Fq 'bash scripts/ci-release.sh resolve-build' "$release_wf" &&
  grep -Fq 'bash scripts/ci-release.sh create-draft' "$release_wf"
}

workflows_are_valid_yaml() {
  local wf
  for wf in "$build_wf" "$release_wf"; do
    [[ -f $wf ]] || return 1
    # Guard against unquoted ${{ ... }} inside YAML flow mappings even when PyYAML is absent.
    if grep -qE '\{[^}]*\$\{\{[^'\''"]*\}\}' "$wf"; then return 1; fi
  done
  if python3 -c 'import yaml' 2>/dev/null; then
    python3 - "$build_wf" "$release_wf" <<'PY' || return 1
import sys, yaml
for path in sys.argv[1:]:
    with open(path, encoding="utf-8") as f:
        data = yaml.safe_load(f)
    if not isinstance(data, dict) or "jobs" not in data:
        sys.exit(1)
PY
  fi
}

for test in workflows_exist every_action_is_pinned_to_a_sha \
  every_checkout_disables_persisted_credentials build_workflow_has_no_write_permissions \
  release_workflow_grants_write_only_to_release_job build_triggers_on_main_code_push_and_dispatch \
  build_caches_with_the_packaging_engine release_triggers_only_on_workflow_dispatch \
  no_pull_request_target no_debug_archive_uploaded \
  no_untrusted_expression_interpolation_in_run_blocks \
  release_workflow_uses_draft_creator_and_serialized_concurrency workflows_are_valid_yaml; do
  if "$test"; then echo "PASS $test"; ((PASS+=1))
  else echo "FAIL $test"; ((FAIL+=1)); fi
done
echo "Passed: $PASS, Failed: $FAIL"
[[ $FAIL == 0 ]]
