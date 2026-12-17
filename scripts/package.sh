#!/usr/bin/env bash
# Builds Witty's Linux release in a container. Caches under target/package/ and writes
# the archive, sha256 sum, debug archive and release.json under target/dist/.
# Never tags, uploads or installs. Requires podman or docker, git, python3 (3.11+), tar, xz, sha256sum.
# Exit 0 when written, 1 when a check fails, 2 for refusal or bad arguments.

workspace_version() {
  python3 -I - "$1" <<'PY'
import re
import sys
import tomllib

try:
    with open(sys.argv[1], "rb") as manifest:
        version = tomllib.load(manifest)["workspace"]["package"]["version"]
except (OSError, ValueError, KeyError, TypeError):
    sys.exit(1)
if not isinstance(version, str) or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?", version):
    sys.exit(1)
print(version)
PY
}

release_label() {
  if [[ $1 =~ ^[0-9]+\.[0-9]+\.[0-9]+-preview\.([0-9]+)$ ]]; then
    printf 'preview %s\n' "${BASH_REMATCH[1]}"
  else
    printf '%s\n' "$1"
  fi
}

bin_of() {
  # The build image has awk. Each shipped manifest declares one [[bin]].
  awk '
    /^[[:space:]]*\[/ { bin_table = ($0 ~ /^[[:space:]]*\[\[bin\]\][[:space:]]*(#.*)?$/) }
    bin_table && /^[[:space:]]*name[[:space:]]*=[[:space:]]*"[^"]+"/ {
      split($0, parts, "\""); print parts[2]; found = 1; exit
    }
    END { if (!found) exit 1 }
  ' "$1/Cargo.toml"
}

require_clean() {
  local status
  status="$(git -C "$1" status --porcelain --untracked-files=all)" || return 1
  [[ -z $status ]] && return 0
  echo 'package: the tree has uncommitted changes:' >&2
  sed -n '1,10p' <<<"$status" >&2
  return 1
}

container_engine() {
  local engine
  for engine in podman docker; do
    if command -v "$engine" >/dev/null; then
      echo "$engine"
      return 0
    fi
  done
  echo 'package: needs podman or docker' >&2
  return 1
}

max_glibc() (
  set -o pipefail
  LC_ALL=C readelf -V -W "$@" | grep -oE 'GLIBC_[0-9]+\.[0-9]+(\.[0-9]+)?' |
    cut -d_ -f2 | sort -V | tail -n 1
)

version_at_least() {
  awk -v have="$1" -v need="$2" 'BEGIN {
    nh = split(have, h, /\./); nn = split(need, n, /\./)
    for (i = 1; i <= nh || i <= nn; i++) {
      if (h[i]+0 != n[i]+0) exit (h[i]+0 < n[i]+0)
    }
  }'
}

home_leaks() {
  local home=$1 rc=0
  shift
  LC_ALL=C grep -aFl -e "${home%/}/" -e '/root/' -- "$@" || rc=$?
  case $rc in
    0) return 1 ;; # grep printed the files containing a home path
    1) return 0 ;; # no matches
    *) return "$rc" ;;
  esac
}

[[ "${BASH_SOURCE[0]}" != "$0" ]] && return 0
echo 'package: archive assembly is not available yet' >&2
exit 2
