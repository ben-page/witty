#!/usr/bin/env bash
# Builds Witty's Linux release in a container. Caches under target/package/ and writes
# the archive, sha256 sum, debug archive and release.json under target/dist/.
# The container writes /out/bin/<program> (stripped, 0755), /out/debug/<program>.debug,
# /out/glibc.txt (highest required version) and /out/about/<app dir>.json (cargo-about).
# release.json gives the site exactly version, label ("preview N" for X.Y.Z-preview.N,
# otherwise the version), tag (v + version), archive (basename), size (integer bytes)
# and sha256 (lowercase hex). The debug archive is separate and stays with the owner.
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
  LC_ALL=C readelf -V -W "$@" | sed '/^File:/d' | grep -oE 'GLIBC_[0-9]+\.[0-9]+(\.[0-9]+)?' |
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
  # String constants lie end to end, so AT-SPI's `/org/a11y/atspi/accessible/root` can precede one that starts with `/`.
  LC_ALL=C grep -aPl -e "\\Q${home%/}/\\E|(?<!/org/a11y/atspi/accessible)/root/" -- "$@" || rc=$?
  case $rc in
    0) return 1 ;; # grep printed the files containing a home path
    1) return 0 ;; # no matches
    *) return "$rc" ;;
  esac
}

# Both host helpers run from the checkout root.
rust_channel() {
  python3 -I -c 'import tomllib
with open("rust-toolchain.toml", "rb") as f:
    print(tomllib.load(f)["toolchain"]["channel"])'
}

build_image() {
  local engine=$1 channel digest tag rc=0
  channel="$(rust_channel)" || return 1
  digest="$(sha256sum packaging/Containerfile)" || return 1
  tag="witty-package:$channel-${digest:0:12}"
  if [[ $engine == docker ]]; then
    "$engine" image inspect "$tag" >/dev/null 2>&1 || rc=$?
  else
    "$engine" image exists "$tag" >/dev/null || rc=$?
    # Podman returns 1 for a missing image and 125 on a storage error.
    (( rc <= 1 )) || return 1
  fi
  if (( rc )); then
    "$engine" build --build-arg "RUST_CHANNEL=$channel" -t "$tag" -f packaging/Containerfile packaging >&2 || return 1
  fi
  echo "$tag"
}

run_build() {
  local engine=$1 image=$2 out=$3 cache="$PWD/target/package" channel
  local user=(--userns=keep-id)
  [[ $out == /* ]] || out="$PWD/$out"
  if [[ $engine == docker ]]; then
    user=(--user "$(id -u):$(id -g)")
  fi
  channel="$(rust_channel)" || return 1
  mkdir -p "$cache/cargo" "$cache/target" || return 1
  "$engine" run --rm "${user[@]}" -v "$PWD:/src:ro" -v "$cache/cargo:/cargo" \
    -v "$cache/target:/target" -v "$out:/out" -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/target \
    -e "RUSTUP_TOOLCHAIN=$channel" -e HOME=/tmp/build-home "$image" /src/scripts/package.sh --in-container
}

build_apps() {
  cd /src
  source scripts/install.sh # apps()
  mkdir -p "$HOME" /out/bin /out/debug /out/about
  # cargo-about consults workspace metadata offline, including unbuilt dependencies.
  cargo fetch --locked
  local folder pkg program binary debug
  while read -r folder pkg; do
    program="$(bin_of "apps/$folder")"
    cargo build --release --locked -p "$pkg"
    cargo about generate --format json --fail --locked --offline -c packaging/about.toml \
      -m "apps/$folder/Cargo.toml" >"/out/about/$folder.json"
    binary="/target/release/$program"
    debug="/out/debug/$program.debug"
    objcopy --only-keep-debug "$binary" "$debug"
    objcopy --strip-all --add-gnu-debuglink="$debug" "$binary" "/out/bin/$program"
    chmod 0755 "/out/bin/$program"
  done < <(apps)
  max_glibc /out/bin/* >/out/glibc.txt
}

stage_archive() (
  local top=$1 out=$2 notices=$3 size icon
  umask 022
  mkdir -p "$top/bin" "$top/scripts"
  install -m 0755 "$out"/bin/* "$top/bin/"
  install -m 0755 packaging/install.sh "$top/"
  install -m 0755 scripts/install-desktop.sh "$top/scripts/"
  install -m 0644 packaging/README LICENSE-MIT LICENSE-APACHE "$top/"
  install -m 0644 "$notices" "$top/THIRD-PARTY-NOTICES.txt"
  # Mirror the files install-desktop.sh needs, excluding ignored files in assets/.
  for size in 16 22 24 32 48 64 128 256 512; do
    icon="assets/icons/hicolor/${size}x${size}/apps/witty.png"
    install -Dm 0644 "$icon" "$top/$icon"
  done
  install -m 0644 assets/icons/witty{,-symbolic}.svg "$top/assets/icons/"
)

write_release_json() {
  python3 -I - "$1" "$2" "$3" "$(release_label "$2")" <<'PY'
import hashlib
import json
from pathlib import Path
import sys

_, output, version, path, label = sys.argv
archive = Path(path)
with archive.open("rb") as f:
    digest = hashlib.file_digest(f, "sha256").hexdigest()
with open(output, "w", encoding="utf-8") as f:
    json.dump({
        "version": version, "label": label, "tag": f"v{version}",
        "archive": archive.name, "size": archive.stat().st_size, "sha256": digest,
    }, f, indent=2)
    f.write("\n")
PY
}

publish() {
  local run=$1 file earlier published=()
  shift
  mkdir -p target/dist "$run/previous"
  # Keep hard links until the last rename succeeds. This also refuses a directory
  # in place of any output before replacing the first file.
  for file in "$@"; do
    if [[ -e target/dist/$file || -L target/dist/$file ]]; then
      ln -PT "target/dist/$file" "$run/previous/$file"
    fi
  done
  for file in "$@"; do
    if ! mv -fT "$run/$file" "target/dist/$file"; then
      for earlier in "${published[@]}"; do
        if [[ -e $run/previous/$earlier || -L $run/previous/$earlier ]]; then
          ln -fPT "$run/previous/$earlier" "target/dist/$earlier"
        else
          rm -f "target/dist/$earlier"
        fi
      done
      return 1
    fi
    published+=("$file")
  done
}

[[ "${BASH_SOURCE[0]}" != "$0" ]] && return 0
set -euo pipefail
if [[ $# == 1 && $1 == --in-container ]]; then
  if [[ ! -f /.dockerenv && ! -f /run/.containerenv ]]; then
    echo 'package: --in-container requires a container' >&2
    exit 2
  fi
  build_apps
  exit 0
fi
if (( $# )); then
  echo "usage: $0" >&2
  exit 2
fi

unset CDPATH
cd "$(dirname "${BASH_SOURCE[0]}")/.."
require_clean . || exit 2
version="$(workspace_version Cargo.toml)" || {
  echo 'package: invalid workspace version in Cargo.toml' >&2
  exit 2
}
engine="$(container_engine)" || exit 2
set -E
trap 'exit 1' ERR
commit="$(git rev-parse HEAD)"
timestamp="$(git show -s --format=%ct "$commit")"
image="$(build_image "$engine")"
mkdir -p target/package
run="$(mktemp -d "$PWD/target/package/run.XXXXXXXX")"
trap 'rm -rf -- "$run"' EXIT
run_build "$engine" "$image" "$run"

MIN_GLIBC="$(sed -n 's/^MIN_GLIBC=//p' packaging/install.sh)"
required="$(<"$run/glibc.txt")"
if [[ ! $MIN_GLIBC =~ ^[0-9]+\.[0-9]+$ || ! $required =~ ^[0-9]+\.[0-9]+(\.[0-9]+)?$ ]] ||
    ! version_at_least "$MIN_GLIBC" "$required"; then
  echo "package: build requires glibc $required, installer promises glibc $MIN_GLIBC" >&2
  exit 1
fi
if ! home_leaks "$HOME" "$run"/bin/* "$run"/debug/* >&2; then
  echo 'package: home path check failed' >&2
  exit 1
fi
source scripts/install.sh # apps()
reports=()
while read -r folder pkg; do
  program="$(bin_of "apps/$folder")"
  for file in "$run/bin/$program" "$run/debug/$program.debug"; do
    [[ -s $file ]] || { echo "package: missing $file" >&2; exit 1; }
  done
  reports+=("$run/about/$folder.json")
done < <(apps)
python3 -I scripts/notices.py --title "Witty $version third-party notices" \
  --vendored packaging/licenses/crates.txt --assets packaging/licenses/assets.txt \
  --out "$run/notices" "${reports[@]}"

top="witty-$version-x86_64-linux"
archive="$top.tar.xz"
stage_archive "$run/$top" "$run" "$run/notices"
mv "$run/debug" "$run/$top-debug"
(
  cd "$run"
  for dir in "$top" "$top-debug"; do
    tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$timestamp" -cf - "$dir" |
      xz -9 >"$dir.tar.xz"
  done
  sha256sum "$archive" >"$archive.sha256"
  write_release_json release.json "$version" "$archive"
)

publish "$run" "$archive" "$archive.sha256" "$top-debug.tar.xz" release.json
echo "package: built $commit as $archive"
