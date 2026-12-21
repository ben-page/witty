#!/usr/bin/env bash
# Helper commands for GitHub Actions build staging and manual Draft GitHub Release promotion.
# Usage:
#   scripts/ci-release.sh image-tag
#   scripts/ci-release.sh stage-build <dist-dir> <out-dir>
#   scripts/ci-release.sh resolve-build
#   scripts/ci-release.sh create-draft <staged-dir>
# Never uploads *-debug.tar.xz. Never publishes a release directly (always creates a draft).
set -euo pipefail
unset CDPATH

die() {
  echo "ci-release: $*" >&2
  exit 1
}

read_release_json() {
  python3 -I - "$1" <<'PY'
import json
import re
import sys

path = sys.argv[1]
try:
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
except (OSError, ValueError) as exc:
    sys.exit(f"ci-release: cannot read {path}: {exc}")

if not isinstance(data, dict):
    sys.exit("ci-release: release.json must be an object")

required = ("version", "label", "tag", "archive", "size", "sha256")
if set(data.keys()) != set(required):
    sys.exit(f"ci-release: unexpected release.json keys: {sorted(data.keys())}")

version = data["version"]
label = data["label"]
tag = data["tag"]
archive = data["archive"]
size = data["size"]
sha256 = data["sha256"]

if not isinstance(version, str) or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?", version):
    sys.exit("ci-release: invalid version in release.json")
if not isinstance(label, str) or not label.strip() or "\n" in label or "\r" in label:
    sys.exit("ci-release: invalid label in release.json")
if tag != f"v{version}":
    sys.exit("ci-release: tag does not match version in release.json")
if archive != f"witty-{version}-x86_64-linux.tar.xz":
    sys.exit("ci-release: archive name does not match version in release.json")
if type(size) is not int or size <= 0:
    sys.exit("ci-release: invalid size in release.json")
if not isinstance(sha256, str) or not re.fullmatch(r"[0-9a-f]{64}", sha256):
    sys.exit("ci-release: invalid sha256 in release.json")

for value in (version, label, tag, archive, str(size), sha256):
    print(value)
PY
}

verify_archive_integrity() {
  local dir=$1 archive=$2 expected_size=$3 expected_sha=$4
  [[ -s "$dir/$archive" ]] || die "missing release archive: $dir/$archive"
  [[ -s "$dir/$archive.sha256" ]] || die "missing checksum file: $dir/$archive.sha256"
  (cd "$dir" && sha256sum -c "$archive.sha256" >/dev/null) || die "sha256sum verification failed for $archive"
  local actual_size actual_sha
  actual_size="$(wc -c <"$dir/$archive" | tr -d ' ')"
  actual_sha="$(sha256sum "$dir/$archive" | awk '{print $1}')"
  [[ $actual_size == "$expected_size" ]] || die "archive size $actual_size != release.json size $expected_size"
  [[ $actual_sha == "$expected_sha" ]] || die "archive sha256 $actual_sha != release.json sha256 $expected_sha"
}

cmd_image_tag() {
  local channel digest
  channel="$(python3 -I -c 'import tomllib
with open("rust-toolchain.toml", "rb") as f:
    print(tomllib.load(f)["toolchain"]["channel"])')"
  digest="$(sha256sum packaging/Containerfile | awk '{print $1}')"
  printf 'witty-package:%s-%s\n' "$channel" "${digest:0:12}"
}

cmd_stage_build() {
  [[ $# == 2 ]] || die "usage: ci-release.sh stage-build <dist-dir> <out-dir>"
  local dist=$1 out=$2
  local smoke="$dist/smoke/summary.txt"
  [[ -s "$dist/release.json" ]] || die "missing $dist/release.json"
  [[ -s "$smoke" ]] || die "missing smoke summary: $smoke"

  local raw_fields
  raw_fields="$(read_release_json "$dist/release.json")"
  local fields=()
  mapfile -t fields <<<"$raw_fields"
  local version=${fields[0]} label=${fields[1]} tag=${fields[2]} archive=${fields[3]}
  local size=${fields[4]} sha256=${fields[5]}

  verify_archive_integrity "$dist" "$archive" "$size" "$sha256"

  local commit=${GITHUB_SHA:-} ref=${GITHUB_REF:-} ref_name=${GITHUB_REF_NAME:-}
  local run_id=${GITHUB_RUN_ID:-} run_number=${GITHUB_RUN_NUMBER:-}
  local server_url=${GITHUB_SERVER_URL:-https://github.com} repo=${GITHUB_REPOSITORY:-}
  [[ $commit =~ ^[0-9a-f]{40}$ ]] || die "invalid GITHUB_SHA: '$commit'"
  [[ $run_id =~ ^[0-9]+$ ]] || die "invalid GITHUB_RUN_ID: '$run_id'"
  [[ -n $repo ]] || die "GITHUB_REPOSITORY is required"
  local run_url="${server_url%/}/${repo}/actions/runs/${run_id}"

  rm -rf -- "$out"
  mkdir -p "$out"
  install -m 0644 "$dist/$archive" "$out/$archive"
  install -m 0644 "$dist/$archive.sha256" "$out/$archive.sha256"
  install -m 0644 "$dist/release.json" "$out/release.json"
  install -m 0644 "$smoke" "$out/smoke-summary.txt"

  python3 -I - "$out/build.json" "$commit" "$ref" "$ref_name" "$run_id" "$run_number" "$run_url" <<'PY'
import json
import sys

_, output, commit, ref, ref_name, run_id, run_number, run_url = sys.argv
with open(output, "w", encoding="utf-8") as f:
    json.dump({
        "commit": commit,
        "ref": ref,
        "ref_name": ref_name,
        "run_id": run_id,
        "run_number": run_number,
        "run_url": run_url,
        "workflow": "Build",
    }, f, indent=2)
    f.write("\n")
PY

  if [[ -n ${GITHUB_STEP_SUMMARY:-} ]]; then
    {
      echo "## Release-candidate build"
      echo
      echo "| Field | Value |"
      echo "| --- | --- |"
      echo "| Version | \`$version\` (\`$label\`) |"
      echo "| Tag | \`$tag\` |"
      echo "| Commit | \`$commit\` |"
      echo "| Archive | \`$archive\` ($size bytes) |"
      echo "| SHA-256 | \`$sha256\` |"
      echo "| Build run ID | \`$run_id\` |"
      echo
      echo "### Smoke summary"
      echo
      echo '```text'
      cat "$smoke"
      echo '```'
      echo
      echo "To create a Draft GitHub Release from this build, run the **Release** workflow with \`build_run_id: $run_id\` (or leave it blank if this is the latest passing build on \`main\`)."
    } >>"$GITHUB_STEP_SUMMARY"
  fi
}

cmd_resolve_build() {
  [[ $# == 0 ]] || die "usage: ci-release.sh resolve-build"
  local repo=${GITHUB_REPOSITORY:-}
  [[ -n $repo ]] || die "GITHUB_REPOSITORY is required"

  local requested=${BUILD_RUN_ID:-}
  requested="${requested#"${requested%%[![:space:]]*}"}"
  requested="${requested%"${requested##*[![:space:]]}"}"

  local payload
  if [[ -n $requested ]]; then
    [[ $requested =~ ^[0-9]+$ ]] || die "build_run_id must be a numeric GitHub Actions run ID, got '$requested'"
    payload="$(gh api "repos/${repo}/actions/runs/${requested}")"
  else
    payload="$(gh api "repos/${repo}/actions/workflows/build.yml/runs?branch=main&status=success&per_page=1")"
  fi

  local raw_resolved
  raw_resolved="$(PAYLOAD="$payload" python3 -I - "$requested" <<'PY'
import json
import os
import re
import sys

requested = sys.argv[1]
try:
    data = json.loads(os.environ["PAYLOAD"])
except ValueError as exc:
    sys.exit(f"ci-release: invalid JSON from GitHub API: {exc}")

if requested:
    run = data
else:
    runs = data.get("workflow_runs") or []
    if not runs:
        sys.exit("ci-release: no passing Build workflow run found on main")
    run = runs[0]

path = run.get("path")
branch = run.get("head_branch")
status = run.get("status")
conclusion = run.get("conclusion")
head_sha = run.get("head_sha")
run_id = run.get("id")
run_url = run.get("html_url")

if path != ".github/workflows/build.yml":
    sys.exit(f"ci-release: run {run_id} is from {path!r}, expected '.github/workflows/build.yml'")
if branch != "main":
    sys.exit(f"ci-release: run {run_id} was built from branch {branch!r}, expected 'main'")
if status != "completed" or conclusion != "success":
    sys.exit(f"ci-release: run {run_id} is not a passing build (status={status!r}, conclusion={conclusion!r})")
if not isinstance(run_id, int) or run_id <= 0:
    sys.exit(f"ci-release: invalid run id: {run_id!r}")
if not isinstance(head_sha, str) or not re.fullmatch(r"[0-9a-f]{40}", head_sha):
    sys.exit(f"ci-release: invalid head_sha: {head_sha!r}")
if not isinstance(run_url, str) or not run_url:
    sys.exit("ci-release: missing run html_url")

print(run_id)
print(head_sha)
print(run_url)
PY
)"
  local resolved=()
  mapfile -t resolved <<<"$raw_resolved"

  local run_id=${resolved[0]} head_sha=${resolved[1]} run_url=${resolved[2]}
  if [[ -n ${GITHUB_OUTPUT:-} ]]; then
    {
      echo "run_id=$run_id"
      echo "head_sha=$head_sha"
      echo "run_url=$run_url"
    } >>"$GITHUB_OUTPUT"
  fi
  echo "ci-release: resolved build run $run_id at $head_sha ($run_url)"
}

cmd_create_draft() {
  [[ $# == 1 ]] || die "usage: ci-release.sh create-draft <staged-dir>"
  local staged=$1
  local repo=${GITHUB_REPOSITORY:-}
  [[ -n $repo ]] || die "GITHUB_REPOSITORY is required"
  [[ -d $staged ]] || die "missing staged directory: $staged"

  shopt -s nullglob
  local debug_files=("$staged"/*debug*)
  shopt -u nullglob
  (( ${#debug_files[@]} == 0 )) || die "refusing staged directory containing debug files: ${debug_files[*]}"

  [[ -s "$staged/release.json" ]] || die "missing $staged/release.json"
  [[ -s "$staged/build.json" ]] || die "missing $staged/build.json"
  [[ -s "$staged/smoke-summary.txt" ]] || die "missing $staged/smoke-summary.txt"

  local raw_fields
  raw_fields="$(read_release_json "$staged/release.json")"
  local fields=()
  mapfile -t fields <<<"$raw_fields"
  local version=${fields[0]} label=${fields[1]} tag=${fields[2]} archive=${fields[3]}
  local size=${fields[4]} sha256=${fields[5]}

  verify_archive_integrity "$staged" "$archive" "$size" "$sha256"

  local expected_run_id=${EXPECTED_RUN_ID:-} expected_sha=${EXPECTED_HEAD_SHA:-}
  local raw_build_fields
  raw_build_fields="$(python3 -I - "$staged/build.json" "$expected_run_id" "$expected_sha" <<'PY'
import json
import re
import sys

path, expected_run_id, expected_sha = sys.argv[1], sys.argv[2], sys.argv[3]
try:
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
except (OSError, ValueError) as exc:
    sys.exit(f"ci-release: cannot read {path}: {exc}")

commit = data.get("commit")
run_id = str(data.get("run_id", ""))
run_url = data.get("run_url")

if not isinstance(commit, str) or not re.fullmatch(r"[0-9a-f]{40}", commit):
    sys.exit(f"ci-release: invalid commit in build.json: {commit!r}")
if not re.fullmatch(r"[0-9]+", run_id):
    sys.exit(f"ci-release: invalid run_id in build.json: {run_id!r}")
if expected_run_id and run_id != expected_run_id:
    sys.exit(f"ci-release: build.json run_id {run_id} != expected {expected_run_id}")
if expected_sha and commit != expected_sha:
    sys.exit(f"ci-release: build.json commit {commit} != expected {expected_sha}")
if not isinstance(run_url, str) or not run_url:
    sys.exit("ci-release: missing run_url in build.json")

print(commit)
print(run_id)
print(run_url)
PY
)"
  local build_fields=()
  mapfile -t build_fields <<<"$raw_build_fields"
  local commit=${build_fields[0]} run_id=${build_fields[1]} run_url=${build_fields[2]}

  if gh api "repos/${repo}/git/ref/tags/${tag}" >/dev/null 2>&1; then
    die "git tag $tag already exists in $repo"
  fi

  local releases_json
  releases_json="$(gh api --paginate "repos/${repo}/releases?per_page=100")"
  RELEASES_JSON="$releases_json" python3 -I - "$tag" <<'PY'
import json
import os
import sys

tag = sys.argv[1]
raw = os.environ["RELEASES_JSON"].strip()
decoder = json.JSONDecoder()
pos = 0
releases = []
while pos < len(raw):
    chunk, end = decoder.raw_decode(raw, pos)
    if isinstance(chunk, list):
        releases.extend(chunk)
    pos = end
    while pos < len(raw) and raw[pos].isspace():
        pos += 1

for rel in releases:
    if isinstance(rel, dict) and rel.get("tag_name") == tag:
        kind = "draft release" if rel.get("draft") else "release"
        url = rel.get("html_url", "(no url)")
        sys.exit(f"ci-release: a {kind} for tag {tag} already exists: {url}")
PY

  local prerelease_mode=${PRERELEASE:-auto} is_prerelease=0
  case "$prerelease_mode" in
    auto) [[ $version == *-* ]] && is_prerelease=1 ;;
    true) is_prerelease=1 ;;
    false) is_prerelease=0 ;;
    *) die "invalid PRERELEASE mode '$prerelease_mode' (expected auto, true, or false)" ;;
  esac

  local notes_body
  notes_body="$(python3 -I - "$staged/smoke-summary.txt" "$commit" "$run_id" "$run_url" "$archive" "$sha256" "${CUSTOM_NOTES:-}" <<'PY'
import sys

smoke_path, commit, run_id, run_url, archive, sha256, custom = sys.argv[1:]
smoke = open(smoke_path, encoding="utf-8").read().strip()
parts = []
if custom.strip():
    parts.append(custom.strip())
parts.append(
    "### Build verification\n\n"
    f"- Commit: `{commit}`\n"
    f"- Build run: [#{run_id}]({run_url})\n"
    f"- Archive: `{archive}`\n"
    f"- SHA-256: `{sha256}`\n\n"
    "Container smoke tests run on Xvfb with software rendering and do not cover real GPUs or Wayland desktops.\n\n"
    "```text\n"
    f"{smoke}\n"
    "```"
)
print("\n\n".join(parts))
PY
)"

  local gh_args=(
    "$tag"
    --repo "$repo"
    --draft
    --target "$commit"
    --title "Witty $label"
  )
  if (( is_prerelease )); then
    gh_args+=(--prerelease)
  fi
  gh_args+=(
    --notes "$notes_body"
    --generate-notes
    "$staged/$archive"
    "$staged/$archive.sha256"
  )

  local release_url
  release_url="$(gh release create "${gh_args[@]}")"
  echo "ci-release: created draft release $tag at $release_url"

  if [[ -n ${GITHUB_STEP_SUMMARY:-} ]]; then
    {
      echo "## Draft GitHub Release created"
      echo
      echo "- **Release:** $release_url"
      echo "- **Tag:** \`$tag\` (targets \`$commit\` on publish)"
      echo "- **Build run:** [#$run_id]($run_url)"
      echo "- **Pre-release:** $( (( is_prerelease )) && echo yes || echo no )"
      echo
      echo "### Before clicking Publish release"
      echo
      echo "1. Inspect the \`smoke-results\` PNG screenshots on [Build run #$run_id]($run_url)."
      echo "2. Review and edit the draft release notes on GitHub."
      echo "3. Click **Publish release** to create the \`$tag\` tag and make the downloads live."
      echo "4. Update \`site/src/data/release.json\` (below) and \`site/src/data/systems.json\` if publishing to the site."
      echo
      echo "### \`release.json\`"
      echo
      echo '```json'
      cat "$staged/release.json"
      echo '```'
    } >>"$GITHUB_STEP_SUMMARY"
  fi
}

cmd=${1:-}
shift || true
case "$cmd" in
  image-tag) cmd_image_tag "$@" ;;
  stage-build) cmd_stage_build "$@" ;;
  resolve-build) cmd_resolve_build "$@" ;;
  create-draft) cmd_create_draft "$@" ;;
  *) die "unknown subcommand '$cmd' (expected image-tag, stage-build, resolve-build, or create-draft)" ;;
esac
