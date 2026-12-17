#!/usr/bin/env bash
# Check the fixed layout without adding YAML or Node dependencies to the Rust gate.
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.." || exit 1
workflow=.github/workflows/site.yml
PASS=0; FAIL=0

every_action_is_pinned_to_a_sha() {
  local line count=0
  while IFS= read -r line; do
    [[ $line == *uses:* ]] || continue
    [[ $line =~ @[0-9a-f]{40}[[:space:]]+#\ v[0-9.]+$ ]] || return 1
    ((count+=1))
  done < "$workflow"
  [[ $count == 4 ]]
}

only_deploy_can_write_pages() {
  diff -u - <(grep -E 'permissions:|write|^  (build|deploy):' "$workflow") <<'EXPECTED'
permissions: { contents: read }
  build:
  deploy:
    permissions: { pages: write, id-token: write }
EXPECTED
}

the_triggers_cover_site_guides_and_icons() {
  diff -u - <(sed -n '/^on:/,/^  workflow_dispatch:/p' "$workflow") <<'EXPECTED'
on:
  push:
    branches: [main]
    paths:
      - 'site/**'
      - 'docs/user/**'
      - 'assets/icons/**'
      - '.github/workflows/site.yml'
  workflow_dispatch:
EXPECTED
}

upload_and_deploy_require_publish() {
  diff -u - <(grep -E 'publish|needs:|^  deploy:|environment:|uses: actions/(upload|deploy)' "$workflow" |
    sed 's/@.*//') <<'EXPECTED'
      publish: ${{ steps.release.outputs.publish }}
            echo "publish=false" >> "$GITHUB_OUTPUT"
          echo "publish=true" >> "$GITHUB_OUTPUT"
      - uses: actions/upload-pages-artifact
        if: steps.release.outputs.publish == 'true'
  deploy:
    needs: build
    if: needs.build.outputs.publish == 'true'
    environment: github-pages
      - uses: actions/deploy-pages
EXPECTED
}

check_release_step() (
  local state=$1 ref=$2 failure=$3 expected_status=$4 output=$5 downloads=$6
  local dir status=0
  dir=$(mktemp -d) || return 1
  trap 'rm -rf -- "$dir"' EXIT
  export GITHUB_OUTPUT="$dir/output" GITHUB_REF="$ref" calls="$dir/calls"
  touch "$GITHUB_OUTPUT" "$calls" || return 1
  sed -n '/^        id: release$/,/^      - uses:/s/^          //p' "$workflow" >"$dir/step" || return 1
  bash -eo pipefail -s "$state" "$failure" "$dir/step" <<'SCRIPT' || status=$?
state=$1
failure=$2
node() {
  [[ $1 == site/scripts/release-state.mjs ]] || return 2
  [[ $failure != node ]] || return 1
  echo "$state"
}
curl() {
  [[ $* == "-fsSL --retry 3 -r 0-0 -o /dev/null "* ]] || return 2
  echo "${!#}" >> "$calls"
  [[ ${!#} != "$failure" ]] || return 22
}
source "$3"
SCRIPT
  [[ $status == "$expected_status" && $(<"$GITHUB_OUTPUT") == "$output" && $(<"$calls") == "$downloads" ]]
)

only_main_publishes_and_only_real_releases_check_downloads() {
  check_release_step placeholder refs/heads/main '' 0 publish=true '' &&
  check_release_step placeholder refs/heads/topic '' 0 publish=false '' &&
  check_release_step 'real archive' refs/heads/topic '' 0 publish=false '' &&
  check_release_step 'real archive' refs/heads/main '' 0 publish=true $'archive\narchive.sha256'
}

invalid_release_or_failed_download_blocks_publication() {
  check_release_step placeholder refs/heads/main node 1 '' '' &&
  check_release_step unknown refs/heads/main '' 1 '' '' &&
  check_release_step 'real archive' refs/heads/main archive 22 '' archive &&
  check_release_step 'real archive' refs/heads/main archive.sha256 22 '' $'archive\narchive.sha256'
}

no_pull_request_target() {
  grep -q pull_request_target "$workflow"
  [[ $? == 1 ]]
}

telemetry_is_off() {
  grep -Fxq "  ASTRO_TELEMETRY_DISABLED: '1'" "$workflow"
}

for test in every_action_is_pinned_to_a_sha only_deploy_can_write_pages \
  the_triggers_cover_site_guides_and_icons upload_and_deploy_require_publish \
  only_main_publishes_and_only_real_releases_check_downloads \
  invalid_release_or_failed_download_blocks_publication no_pull_request_target telemetry_is_off; do
  if "$test"; then echo "PASS $test"; ((PASS+=1))
  else echo "FAIL $test"; ((FAIL+=1)); fi
done
echo "Passed: $PASS, Failed: $FAIL"
[[ $FAIL == 0 ]]
