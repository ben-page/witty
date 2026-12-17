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

deploy_waits_for_a_real_release() {
  diff -u - <(grep -E 'publish|exit |GITHUB_REF|release-state|curl |needs:|^  deploy:|environment:|uses: actions/(upload|deploy)' "$workflow" |
    sed 's/@.*//') <<'EXPECTED'
      publish: ${{ steps.release.outputs.publish }}
          state=$(node site/scripts/release-state.mjs)
          if [[ "$state" == placeholder || "$GITHUB_REF" != refs/heads/main ]]; then
            echo "publish=false" >> "$GITHUB_OUTPUT"
            exit 0
          [[ "$state" == "real "* ]] || exit 1
          curl -fsSL --retry 3 -r 0-0 -o /dev/null "$url"
          curl -fsSL --retry 3 -r 0-0 -o /dev/null "$url.sha256"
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

no_pull_request_target() {
  grep -q pull_request_target "$workflow"
  [[ $? == 1 ]]
}

telemetry_is_off() {
  grep -Fxq "  ASTRO_TELEMETRY_DISABLED: '1'" "$workflow"
}

for test in every_action_is_pinned_to_a_sha only_deploy_can_write_pages \
  the_triggers_cover_site_guides_and_icons deploy_waits_for_a_real_release \
  no_pull_request_target telemetry_is_off; do
  if "$test"; then echo "PASS $test"; ((PASS+=1))
  else echo "FAIL $test"; ((FAIL+=1)); fi
done
echo "Passed: $PASS, Failed: $FAIL"
[[ $FAIL == 0 ]]
