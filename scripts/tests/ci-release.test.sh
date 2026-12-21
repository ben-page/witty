#!/usr/bin/env bash
# Tests for scripts/ci-release.sh (build staging, run resolution, draft release validation and creation).
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
PASS=0; FAIL=0; FAILED=()

ok()  { PASS=$((PASS+1)); echo "PASS $1"; }
bad() { FAIL=$((FAIL+1)); FAILED+=("$1"); echo "FAIL $1: $2"; }

SCRIPT="$HERE/scripts/ci-release.sh"

# Create a valid dist directory resembling scripts/package.sh + scripts/package-smoke.sh output.
make_dist() {
  local dir=$1 version=${2:-0.1.0-preview.1} label=${3:-preview 1}
  local archive="witty-${version}-x86_64-linux.tar.xz"
  mkdir -p "$dir/smoke"
  printf 'fake-archive-payload-%s\n' "$version" >"$dir/$archive"
  printf 'fake-debug-symbols\n' >"$dir/witty-${version}-x86_64-linux-debug.tar.xz"
  (cd "$dir" && sha256sum "$archive" >"$archive.sha256")
  local sha size
  sha="$(awk '{print $1}' "$dir/$archive.sha256")"
  size="$(wc -c <"$dir/$archive" | tr -d ' ')"
  cat >"$dir/release.json" <<JSON
{
  "version": "$version",
  "label": "$label",
  "tag": "v$version",
  "archive": "$archive",
  "size": $size,
  "sha256": "$sha"
}
JSON
  cat >"$dir/smoke/summary.txt" <<'TXT'
ubuntu:24.04@sha256:1111 must PASS done
ubuntu:26.04@sha256:2222 must PASS done
debian:13@sha256:3333 must PASS done
fedora:45@sha256:4444 must PASS done
ubuntu:22.04@sha256:5555 tried PASS done
debian:12@sha256:6666 tried PASS done
TXT
}

# Create a fake gh CLI in bin_dir controlled by env vars.
make_fake_gh() {
  local bin_dir=$1
  mkdir -p "$bin_dir"
  cat >"$bin_dir/gh" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >>"${FAKE_GH_LOG}"
if [[ $1 == api ]]; then
  shift
  while [[ ${1:-} == --* ]]; do shift; done
  endpoint=$1
  case "$endpoint" in
    *"/actions/workflows/build.yml/runs"*)
      printf '%s\n' "${FAKE_GH_RUNS_JSON}"
      exit 0
      ;;
    *"/actions/runs/"*)
      if [[ -n ${FAKE_GH_RUN_ERR:-} ]]; then
        echo "${FAKE_GH_RUN_ERR}" >&2
        exit 1
      fi
      printf '%s\n' "${FAKE_GH_RUN_JSON}"
      exit 0
      ;;
    *"/git/ref/tags/"*)
      if [[ ${FAKE_GH_TAG_EXISTS:-0} == 1 ]]; then
        echo '{"ref":"refs/tags/exists"}'
        exit 0
      fi
      echo 'Not Found' >&2
      exit 1
      ;;
    *"/releases"*)
      printf '%s\n' "${FAKE_GH_RELEASES_JSON:-[]}"
      exit 0
      ;;
  esac
  echo "unexpected gh api endpoint: $endpoint" >&2
  exit 99
fi
if [[ $1 == release && $2 == create ]]; then
  shift 2
  printf '%s\0' "$@" >"${FAKE_GH_ARGS_FILE}"
  echo "${FAKE_GH_RELEASE_URL:-https://github.com/ben-page/witty/releases/tag/untagged-draft}"
  exit 0
fi
echo "unexpected gh command: $*" >&2
exit 99
SH
  chmod +x "$bin_dir/gh"
}

t_image_tag_matches_package_sh() {
  local name=${FUNCNAME[0]} got want channel digest
  [ -x "$SCRIPT" ] || { bad "$name" "missing executable $SCRIPT"; return; }
  channel="$(python3 -I -c 'import tomllib; print(tomllib.load(open("'"$HERE"'/rust-toolchain.toml","rb"))["toolchain"]["channel"])')"
  digest="$(sha256sum "$HERE/packaging/Containerfile" | awk '{print $1}')"
  want="witty-package:${channel}-${digest:0:12}"
  got="$(cd "$HERE" && bash "$SCRIPT" image-tag)" || { bad "$name" "non-zero exit"; return; }
  [ "$got" = "$want" ] && ok "$name" || bad "$name" "got '$got', want '$want'"
}

t_stage_build_copies_only_release_files_and_excludes_debug() {
  local name=${FUNCNAME[0]}
  local work="$TMP/$name"
  [ -x "$SCRIPT" ] || { bad "$name" "missing executable $SCRIPT"; return; }
  make_dist "$work/dist" 0.1.0-preview.1 "preview 1"
  local sha="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
  local summary="$work/summary.md"
  GITHUB_SHA="$sha" GITHUB_REF="refs/heads/main" GITHUB_REF_NAME="main" \
    GITHUB_RUN_ID="123456" GITHUB_RUN_NUMBER="42" \
    GITHUB_SERVER_URL="https://github.com" GITHUB_REPOSITORY="ben-page/witty" \
    GITHUB_STEP_SUMMARY="$summary" \
    bash "$SCRIPT" stage-build "$work/dist" "$work/staged" || { bad "$name" "stage-build failed"; return; }
  local files
  files="$(cd "$work/staged" && ls -1 | sort | tr '\n' ' ')"
  local want="build.json release.json smoke-summary.txt witty-0.1.0-preview.1-x86_64-linux.tar.xz witty-0.1.0-preview.1-x86_64-linux.tar.xz.sha256 "
  [ "$files" = "$want" ] || { bad "$name" "staged files: '$files', want: '$want'"; return; }
  [ ! -e "$work/staged/witty-0.1.0-preview.1-x86_64-linux-debug.tar.xz" ] || { bad "$name" "debug archive leaked"; return; }
  python3 -I - "$work/staged/build.json" "$sha" <<'PY' || { bad "$name" "invalid build.json"; return; }
import json, sys
data = json.load(open(sys.argv[1]))
assert data["commit"] == sys.argv[2]
assert data["run_id"] == "123456"
assert data["run_number"] == "42"
assert data["run_url"] == "https://github.com/ben-page/witty/actions/runs/123456"
assert data["ref_name"] == "main"
PY
  grep -Fq '123456' "$summary" && grep -Fq 'witty-0.1.0-preview.1-x86_64-linux.tar.xz' "$summary" \
    && ok "$name" || bad "$name" "summary missing run id or archive"
}

t_stage_build_rejects_missing_smoke_or_corrupt_checksum() {
  local name=${FUNCNAME[0]}
  local work="$TMP/$name"
  [ -x "$SCRIPT" ] || { bad "$name" "missing executable $SCRIPT"; return; }
  make_dist "$work/dist1"
  rm -f "$work/dist1/smoke/summary.txt"
  if GITHUB_SHA="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" GITHUB_REF="refs/heads/main" GITHUB_REF_NAME="main" \
      GITHUB_RUN_ID="1" GITHUB_RUN_NUMBER="1" GITHUB_SERVER_URL="https://github.com" GITHUB_REPOSITORY="ben-page/witty" \
      bash "$SCRIPT" stage-build "$work/dist1" "$work/out1" 2>/dev/null; then
    bad "$name" "accepted missing smoke summary"; return
  fi
  make_dist "$work/dist2"
  printf 'tampered' >>"$work/dist2/witty-0.1.0-preview.1-x86_64-linux.tar.xz"
  if GITHUB_SHA="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" GITHUB_REF="refs/heads/main" GITHUB_REF_NAME="main" \
      GITHUB_RUN_ID="1" GITHUB_RUN_NUMBER="1" GITHUB_SERVER_URL="https://github.com" GITHUB_REPOSITORY="ben-page/witty" \
      bash "$SCRIPT" stage-build "$work/dist2" "$work/out2" 2>/dev/null; then
    bad "$name" "accepted tampered archive"; return
  fi
  ok "$name"
}

t_resolve_build_defaults_to_latest_passing_main_run() {
  local name=${FUNCNAME[0]}
  local work="$TMP/$name"
  [ -x "$SCRIPT" ] || { bad "$name" "missing executable $SCRIPT"; return; }
  make_fake_gh "$work/bin"
  local out="$work/gh_output" log="$work/gh.log"
  : >"$out"; : >"$log"
  local sha="bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
  PATH="$work/bin:$PATH" GITHUB_REPOSITORY="ben-page/witty" GITHUB_OUTPUT="$out" \
    FAKE_GH_LOG="$log" \
    FAKE_GH_RUNS_JSON='{"workflow_runs":[{"id":987654,"path":".github/workflows/build.yml","head_branch":"main","head_sha":"'"$sha"'","status":"completed","conclusion":"success","html_url":"https://github.com/ben-page/witty/actions/runs/987654"}]}' \
    BUILD_RUN_ID="" \
    bash "$SCRIPT" resolve-build || { bad "$name" "resolve-build failed"; return; }
  grep -Fxq "run_id=987654" "$out" && grep -Fxq "head_sha=$sha" "$out" \
    && grep -Fxq "run_url=https://github.com/ben-page/witty/actions/runs/987654" "$out" \
    && ok "$name" || bad "$name" "unexpected outputs: $(cat "$out")"
}

t_resolve_build_rejects_bad_runs() {
  local name=${FUNCNAME[0]}
  local work="$TMP/$name"
  [ -x "$SCRIPT" ] || { bad "$name" "missing executable $SCRIPT"; return; }
  make_fake_gh "$work/bin"
  local out="$work/gh_output" log="$work/gh.log"
  local sha="cccccccccccccccccccccccccccccccccccccccc"

  # 1. Non-numeric run id
  : >"$out"; : >"$log"
  if PATH="$work/bin:$PATH" GITHUB_REPOSITORY="ben-page/witty" GITHUB_OUTPUT="$out" FAKE_GH_LOG="$log" \
      BUILD_RUN_ID="123;rm -rf /" bash "$SCRIPT" resolve-build 2>/dev/null; then
    bad "$name" "accepted non-numeric run id"; return
  fi
  # 2. Wrong workflow
  if PATH="$work/bin:$PATH" GITHUB_REPOSITORY="ben-page/witty" GITHUB_OUTPUT="$out" FAKE_GH_LOG="$log" \
      BUILD_RUN_ID="111" \
      FAKE_GH_RUN_JSON='{"id":111,"path":".github/workflows/site.yml","head_branch":"main","head_sha":"'"$sha"'","status":"completed","conclusion":"success","html_url":"https://example.com/111"}' \
      bash "$SCRIPT" resolve-build 2>/dev/null; then
    bad "$name" "accepted site.yml run"; return
  fi
  # 3. Non-main branch
  if PATH="$work/bin:$PATH" GITHUB_REPOSITORY="ben-page/witty" GITHUB_OUTPUT="$out" FAKE_GH_LOG="$log" \
      BUILD_RUN_ID="112" \
      FAKE_GH_RUN_JSON='{"id":112,"path":".github/workflows/build.yml","head_branch":"plan/other","head_sha":"'"$sha"'","status":"completed","conclusion":"success","html_url":"https://example.com/112"}' \
      bash "$SCRIPT" resolve-build 2>/dev/null; then
    bad "$name" "accepted non-main branch run"; return
  fi
  # 4. Failed conclusion
  if PATH="$work/bin:$PATH" GITHUB_REPOSITORY="ben-page/witty" GITHUB_OUTPUT="$out" FAKE_GH_LOG="$log" \
      BUILD_RUN_ID="113" \
      FAKE_GH_RUN_JSON='{"id":113,"path":".github/workflows/build.yml","head_branch":"main","head_sha":"'"$sha"'","status":"completed","conclusion":"failure","html_url":"https://example.com/113"}' \
      bash "$SCRIPT" resolve-build 2>/dev/null; then
    bad "$name" "accepted failed run"; return
  fi
  # 5. Empty latest list
  if PATH="$work/bin:$PATH" GITHUB_REPOSITORY="ben-page/witty" GITHUB_OUTPUT="$out" FAKE_GH_LOG="$log" \
      BUILD_RUN_ID="" FAKE_GH_RUNS_JSON='{"workflow_runs":[]}' \
      bash "$SCRIPT" resolve-build 2>/dev/null; then
    bad "$name" "accepted empty runs list"; return
  fi
  ok "$name"
}

prepare_staged_for_draft() {
  local work=$1 version=$2 label=$3 sha=$4 run_id=$5
  make_dist "$work/raw" "$version" "$label"
  GITHUB_SHA="$sha" GITHUB_REF="refs/heads/main" GITHUB_REF_NAME="main" \
    GITHUB_RUN_ID="$run_id" GITHUB_RUN_NUMBER="7" \
    GITHUB_SERVER_URL="https://github.com" GITHUB_REPOSITORY="ben-page/witty" \
    bash "$SCRIPT" stage-build "$work/raw" "$work/staged" >/dev/null
}

t_create_draft_prerelease_auto_and_assets() {
  local name=${FUNCNAME[0]}
  local work="$TMP/$name"
  [ -x "$SCRIPT" ] || { bad "$name" "missing executable $SCRIPT"; return; }
  make_fake_gh "$work/bin"
  local sha="dddddddddddddddddddddddddddddddddddddddd"
  prepare_staged_for_draft "$work" "0.1.0-preview.1" "preview 1" "$sha" "555"
  local args="$work/args.bin" log="$work/gh.log" summary="$work/summary.md"
  : >"$log"
  PATH="$work/bin:$PATH" GITHUB_REPOSITORY="ben-page/witty" GITHUB_STEP_SUMMARY="$summary" \
    FAKE_GH_LOG="$log" FAKE_GH_ARGS_FILE="$args" \
    EXPECTED_RUN_ID="555" EXPECTED_HEAD_SHA="$sha" PRERELEASE="auto" CUSTOM_NOTES="First public preview." \
    bash "$SCRIPT" create-draft "$work/staged" || { bad "$name" "create-draft failed"; return; }
  python3 -I - "$args" "$sha" "$work/staged" <<'PY' || { bad "$name" "wrong gh release create args"; return; }
import sys
raw = open(sys.argv[1], "rb").read().split(b"\0")
args = [x.decode() for x in raw if x]
sha, staged = sys.argv[2], sys.argv[3]
assert args[0] == "v0.1.0-preview.1", args
assert "--draft" in args, args
assert "--prerelease" in args, args
assert "--generate-notes" in args, args
assert args[args.index("--target") + 1] == sha, args
assert args[args.index("--title") + 1] == "Witty preview 1", args
notes = args[args.index("--notes") + 1]
assert "First public preview." in notes, notes
assert "ubuntu:24.04@sha256:1111 must PASS done" in notes, notes
assert "Xvfb" in notes, notes
assert "https://github.com/ben-page/witty/actions/runs/555" in notes, notes
assets = args[-2:]
assert assets == [
    f"{staged}/witty-0.1.0-preview.1-x86_64-linux.tar.xz",
    f"{staged}/witty-0.1.0-preview.1-x86_64-linux.tar.xz.sha256",
], assets
PY
  grep -Fq 'https://github.com/ben-page/witty/releases/tag/untagged-draft' "$summary" \
    && grep -Fq '"version": "0.1.0-preview.1"' "$summary" \
    && ok "$name" || bad "$name" "summary missing draft URL or release.json"
}

t_create_draft_stable_auto_and_prerelease_overrides() {
  local name=${FUNCNAME[0]}
  local work="$TMP/$name"
  [ -x "$SCRIPT" ] || { bad "$name" "missing executable $SCRIPT"; return; }
  make_fake_gh "$work/bin"
  local sha="eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
  prepare_staged_for_draft "$work" "0.2.0" "0.2.0" "$sha" "556"
  local args="$work/args.bin" log="$work/gh.log"
  : >"$log"
  PATH="$work/bin:$PATH" GITHUB_REPOSITORY="ben-page/witty" \
    FAKE_GH_LOG="$log" FAKE_GH_ARGS_FILE="$args" \
    EXPECTED_RUN_ID="556" EXPECTED_HEAD_SHA="$sha" PRERELEASE="auto" CUSTOM_NOTES="" \
    bash "$SCRIPT" create-draft "$work/staged" || { bad "$name" "stable auto failed"; return; }
  python3 -I - "$args" <<'PY' || { bad "$name" "unexpected prerelease flag for stable"; return; }
import sys
args = [x.decode() for x in open(sys.argv[1], "rb").read().split(b"\0") if x]
assert "--prerelease" not in args, args
assert args[args.index("--title") + 1] == "Witty 0.2.0", args
PY

  PATH="$work/bin:$PATH" GITHUB_REPOSITORY="ben-page/witty" \
    FAKE_GH_LOG="$log" FAKE_GH_ARGS_FILE="$args" \
    EXPECTED_RUN_ID="556" EXPECTED_HEAD_SHA="$sha" PRERELEASE="true" CUSTOM_NOTES="" \
    bash "$SCRIPT" create-draft "$work/staged" || { bad "$name" "prerelease=true override failed"; return; }
  python3 -I - "$args" <<'PY' || { bad "$name" "prerelease=true did not set flag"; return; }
import sys
args = [x.decode() for x in open(sys.argv[1], "rb").read().split(b"\0") if x]
assert "--prerelease" in args, args
PY
  ok "$name"
}

t_create_draft_rejects_debug_file_mismatch_or_existing_tag_or_release() {
  local name=${FUNCNAME[0]}
  local work="$TMP/$name"
  [ -x "$SCRIPT" ] || { bad "$name" "missing executable $SCRIPT"; return; }
  make_fake_gh "$work/bin"
  local sha="ffffffffffffffffffffffffffffffffffffffff"
  local log="$work/gh.log" args="$work/args.bin"
  : >"$log"

  # 1. Debug archive present
  prepare_staged_for_draft "$work/c1" "0.1.0-preview.1" "preview 1" "$sha" "601"
  touch "$work/c1/staged/witty-0.1.0-preview.1-x86_64-linux-debug.tar.xz"
  if PATH="$work/bin:$PATH" GITHUB_REPOSITORY="ben-page/witty" FAKE_GH_LOG="$log" FAKE_GH_ARGS_FILE="$args" \
      EXPECTED_RUN_ID="601" EXPECTED_HEAD_SHA="$sha" PRERELEASE="auto" \
      bash "$SCRIPT" create-draft "$work/c1/staged" 2>/dev/null; then
    bad "$name" "accepted debug archive in staged dir"; return
  fi

  # 2. Commit mismatch
  prepare_staged_for_draft "$work/c2" "0.1.0-preview.1" "preview 1" "$sha" "602"
  if PATH="$work/bin:$PATH" GITHUB_REPOSITORY="ben-page/witty" FAKE_GH_LOG="$log" FAKE_GH_ARGS_FILE="$args" \
      EXPECTED_RUN_ID="602" EXPECTED_HEAD_SHA="1111111111111111111111111111111111111111" PRERELEASE="auto" \
      bash "$SCRIPT" create-draft "$work/c2/staged" 2>/dev/null; then
    bad "$name" "accepted mismatched commit"; return
  fi

  # 3. Existing git tag
  if PATH="$work/bin:$PATH" GITHUB_REPOSITORY="ben-page/witty" FAKE_GH_LOG="$log" FAKE_GH_ARGS_FILE="$args" \
      FAKE_GH_TAG_EXISTS="1" EXPECTED_RUN_ID="602" EXPECTED_HEAD_SHA="$sha" PRERELEASE="auto" \
      bash "$SCRIPT" create-draft "$work/c2/staged" 2>/dev/null; then
    bad "$name" "accepted existing git tag"; return
  fi

  # 4. Existing draft release for same tag
  if PATH="$work/bin:$PATH" GITHUB_REPOSITORY="ben-page/witty" FAKE_GH_LOG="$log" FAKE_GH_ARGS_FILE="$args" \
      FAKE_GH_RELEASES_JSON='[{"tag_name":"v0.1.0-preview.1","draft":true,"html_url":"https://github.com/ben-page/witty/releases/tag/untagged-1"}]' \
      EXPECTED_RUN_ID="602" EXPECTED_HEAD_SHA="$sha" PRERELEASE="auto" \
      bash "$SCRIPT" create-draft "$work/c2/staged" 2>/dev/null; then
    bad "$name" "accepted existing draft release"; return
  fi

  # 5. Tampered checksum
  printf 'x' >>"$work/c2/staged/witty-0.1.0-preview.1-x86_64-linux.tar.xz"
  if PATH="$work/bin:$PATH" GITHUB_REPOSITORY="ben-page/witty" FAKE_GH_LOG="$log" FAKE_GH_ARGS_FILE="$args" \
      EXPECTED_RUN_ID="602" EXPECTED_HEAD_SHA="$sha" PRERELEASE="auto" \
      bash "$SCRIPT" create-draft "$work/c2/staged" 2>/dev/null; then
    bad "$name" "accepted tampered archive"; return
  fi

  ok "$name"
}

for t in $(declare -F | awk '{print $3}' | grep '^t_'); do $t; done
echo "Passed: $PASS, Failed: $FAIL"
[ $FAIL -eq 0 ] || { printf 'failed: %s\n' "${FAILED[@]}"; exit 1; }
