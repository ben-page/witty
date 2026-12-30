#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
source "$here/lib.sh"

declare -A crops=(
  [needs-you]=800x1050+0+0
  [working]=800x1050+0+0
  [done]=800x1050+0+0
  [overview]=715x765+180+136
)

fail() { echo "$*" >&2; exit 1; }
names=(needs-you working done overview light git files images split scratch shortcuts palette tabs menus bottom search manager workspaces stage history merge rebase wrap scroll both)
bin=$repo/target/release
only=
while (($#)); do
  case $1 in
    --bin-dir) bin=$(realpath "${2:?Missing binary directory}") ;;
    --only)
      only=${2:?Missing capture name}
      [[ $only =~ ^[a-z-]+$ && " ${names[*]} " == *" $only "* ]] || fail "Unknown capture: $only"
      ;;
    *) fail "Usage: $0 [--bin-dir DIR] [--only NAME]" ;;
  esac
  shift 2
done
for app in witty witty-server witty-keeper; do
  [[ -x $bin/$app ]] || fail "Missing $bin/$app"
done
for tool in Xvfb magick python3 fc-match; do
  command -v "$tool" >/dev/null || fail "Missing $tool"
done
python3 -I -c 'import Xlib' || fail "Missing python3 Xlib"
[[ $(fc-match -f '%{family}' 'JetBrains Mono') == 'JetBrains Mono'* ]] || fail "Missing JetBrains Mono"

run=
tmp=$(mktemp -d)
cleanup() {
  local status=$?
  if [[ -n ${run:-} ]]; then stop_run "$run" || status=$?; fi
  rm -rf -- "$tmp" || status=$?
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
mkdir "$tmp/shots"
if [[ -n $only ]]; then
  # Reuse the other pictures when refreshing one guide illustration.
  cp "$repo"/site/public/shots/*.webp "$tmp/shots/"
fi
for name in "${names[@]}"; do
  [[ -z $only || $only == "$name" ]] || continue
  echo "Capturing $name"
  run=$tmp/$name
  mkdir -p "$run/home" "$run/config/witty" "$run/state"
  cd "$run/home"
  # Start with no DISPLAY at all. Only the new server supplies the number.
  capture_env "$run" 1 >"$run/env"
  mapfile -t base < <(grep -v '^DISPLAY=' "$run/env")
  n=
  : >"$run/display"
  env -i "${base[@]}" "$(command -v Xvfb)" -displayfd 3 -nolisten tcp -screen 0 2560x1600x24 3>"$run/display" 2>"$run/xlog" &
  xvfb=$!
  echo "$xvfb" >"$run/xvfb"
  for _ in {1..100}; do
    if read -r n <"$run/display"; then break; fi
    sleep .05
  done
  kill -0 "$xvfb" && capture_env "$run" "$n" >"$run/env" || {
    cat "$run/xlog"; fail "Unsafe or unavailable Xvfb display"
  }
  mapfile -t values <"$run/env"
  isolated=(env -i "${values[@]}")
  "${isolated[@]}" "$here/project.sh" "$run/home"
  config=$run/config/witty/config.toml
  python3 -I -c 'import json, sys; print("shell =", json.dumps(sys.argv[1:]))' "$here/scenes.sh" >"$config"
  cat "$here/config.toml" >>"$config"
  grid=134x42
  delay=14000
  case $name in
    overview|workspaces|manager) delay=24500 ;;
    wrap|scroll|light|both|bottom|menus) grid=112x9 ;;
  esac
  args=(--grid "$grid" --debug-action new_tab --debug-action new_tab --debug-action new_tab)
  case $name in
    overview|workspaces|manager) printf '\n[workspaces]\nwindow_mode = "single"\n' >>"$config" ;;
    menus) printf '\n[menus]\nposition = "bottom"\n' >>"$config" ;;
    bottom) printf '\nposition = "bottom"\n' >>"$config" ;;
    both) printf '\nposition = "bottom"\n[menus]\nposition = "bottom"\n' >>"$config" ;;
    scroll) printf '\nstyle = "scroll"\n' >>"$config" ;;
    done) args+=(--debug-action go_to_tab_1) ;;
    light) printf '\n[colors]\nscheme = "crisp-light"\n' >>"$config" ;;
  esac
  realpath "$bin/witty" >"$run/client"
  png=$run/window.png
  kill -0 "$xvfb"
  "${isolated[@]}" timeout 75 "$bin/witty" "${args[@]}" --screenshot "$png" "$delay" >"$run/log" 2>&1 &
  client=$!
  for _ in {1..100}; do
    [[ -e $run/ready-4 && -e $run/ready-3 && -e $run/ready-2 && -e $run/ready-1 ]] && break
    sleep .1
  done
  sleep 3
  for i in {1..4}; do
    [[ -f $run/ready-$i ]] || { cat "$run/log"; fail "Missing scene $i"; }
  done
  if [[ $name != done ]]; then
    kill -0 "$xvfb"
    # Wait for all the tabs before sending shortcuts to the private window.
    "${isolated[@]}" python3 -I "$here/focus.py" "$run" ":$n" || { cat "$run/log"; exit 1; }
  fi
  wait "$client" || { cat "$run/log"; exit 1; }
  stop_run "$run"
  wait "$xvfb" || true
  run=
  magick identify "$png"
  # A wrapped tab bar can add a row. Keep the bottom menus and controls.
  magick "$png" -resize '1920x>' -quality 90 "$tmp/shots/$name-wide.webp"
  if [[ -v crops[$name] ]]; then
    magick "$png" -crop "${crops[$name]}" +repage -quality 90 "$tmp/shots/$name-narrow.webp"
  fi
  if [[ $name == needs-you ]]; then
    magick "$png" -crop 1200x630+0+0 +repage "$tmp/social.png"
  fi
done

cd "$tmp"
python3 -I - "${names[@]}" >shots.json <<'PY'
import json, os, subprocess, sys

def image(name, size):
    path = f"shots/{name}-{size}.webp"
    dimensions = subprocess.check_output(["magick", "identify", "-format", "%w %h", path])
    width, height = map(int, dimensions.split())
    return dict(file=path, width=width, height=height)

shots = [dict(name=name, wide=image(name, "wide"),
              narrow=image(name, "narrow") if os.path.exists(f"shots/{name}-narrow.webp") else None) for name in sys.argv[1:]]
print(json.dumps(shots, indent=2))
PY
mkdir -p "$repo/site/public/shots" "$repo/site/src/data"
cp shots/"${only:+$only-}"*.webp "$repo/site/public/shots/"
if [[ -f social.png ]]; then cp social.png "$repo/site/public/"; fi
cp shots.json "$repo/site/src/data/"
