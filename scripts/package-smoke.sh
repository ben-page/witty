#!/usr/bin/env bash
# Test the release.json archive on fresh Linux desktops in containers.
# Usage: scripts/package-smoke.sh [--only <image>] (e.g. --only ubuntu:24.04)
# Exit 0 if all selected must-pass images passed, 1 on failure, 2 on refusal.
# Inspect target/dist/smoke/*.png for shell prompts before publishing.
set -euo pipefail
unset CDPATH
cd "$(dirname "${BASH_SOURCE[0]}")/.."
source scripts/package.sh # container_engine

MUST=(ubuntu:24.04 ubuntu:26.04 debian:13 fedora:45)
TRIED=(ubuntu:22.04 debian:12)
usage() {
  echo "usage: $0 [--only <image>] (images: ${MUST[*]} ${TRIED[*]})" >&2
  exit 2
}
only=
if (( $# )); then
  [[ $# == 2 && $1 == --only && -n $2 ]] || usage
  only=$2
  [[ " ${MUST[*]} ${TRIED[*]} " == *" $only "* && $only != *' '* ]] || usage
fi

dist="$PWD/target/dist"
out="$dist/smoke"
archive="$(python3 -I -c 'import json, re, sys
try:
    with open(sys.argv[1]) as f:
        archive = json.load(f)["archive"]
except (OSError, KeyError, TypeError, ValueError):
    sys.exit("package-smoke: cannot read archive from release.json")
if not isinstance(archive, str) or not re.fullmatch(r"witty-[0-9A-Za-z.-]+-x86_64-linux\.tar\.xz", archive):
    sys.exit("package-smoke: invalid archive in release.json")
print(archive)' "$dist/release.json")" || exit 2
if [[ ! -s $dist/$archive || ! -s $dist/$archive.sha256 ]]; then
  echo 'package-smoke: missing release archive or checksum' >&2
  exit 2
fi
engine="$(container_engine)" || exit 2
mkdir -p "$out"
: >"$out/summary.txt"
status=0

smoke() {
  local image=$1 tier=$2 name=${1/:/-} tag=docker.io/library/$1
  local log="$out/$name.log" ref digest=unknown result=FAIL step=pull
  [[ -z $only || $image == "$only" ]] || return 0
  rm -f "$out/$name.png"
  if "$engine" pull "$tag" >"$log" 2>&1; then
    step=inspect
    if ref="$("$engine" image inspect --format '{{index .RepoDigests 0}}' "$tag" 2>>"$log")" &&
        [[ ${ref##*@} =~ ^sha256:[0-9a-f]{64}$ ]]; then
      digest=${ref##*@}
      if "$engine" run --rm -v "$dist:/dist:ro" -v "$out:/out:rw" \
          -v "$PWD/packaging/smoke-in-container.sh:/smoke-in-container.sh:ro" \
          "${tag%:*}@$digest" bash /smoke-in-container.sh "$archive" "$name" >>"$log" 2>&1; then
        if [[ -s $out/$name.png ]]; then
          result=PASS
          step=done
        else
          step=screenshot
        fi
      else
        step="$(sed -n 's/^smoke: \([a-z-]*\)$/\1/p' "$log" | tail -1)"
        step=${step:-container}
      fi
    fi
  fi
  if [[ $result == FAIL && $tier == must ]]; then status=1; fi
  echo "$image@$digest $tier $result $step" | tee -a "$out/summary.txt"
}
for image in "${MUST[@]}"; do smoke "$image" must; done
for image in "${TRIED[@]}"; do smoke "$image" tried; done
exit "$status"
