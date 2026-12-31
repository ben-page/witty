#!/usr/bin/env bash
# Generate notices from hand-written cargo-about reports and check the real manifests.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)" || exit 1
trap 'rm -rf "$TMP"' EXIT

generate() {
  python3 -I "$HERE/scripts/notices.py" --title 'Example notices' \
    --vendored licenses/crates.txt --assets licenses/assets.txt --out notices "$@"
}

refuses() {
  local expected=$1 rc=0
  shift
  generate "$@" 2>err || rc=$?
  [[ $rc == "$expected" && ! -e notices && -s err ]]
  if grep -q 'Traceback\|can.t open file' err; then return 1; fi
}

t_a_crates_own_text_is_used() {
  generate client.json
  [[ $(head -1 notices) == 'Example notices' ]]
  grep -Fxq 'paint 1.2.3' notices
  grep -Fxq 'Shared terms' notices
}

t_a_crate_with_no_text_takes_the_vendored_one() {
  echo 'egui 0.39.0 egui' >licenses/crates.txt
  generate fallback.json
  grep -Fxq 'egui 0.39.0' notices
  grep -Fxq 'Upstream terms' notices
  grep -Fxq 'Bundled font terms' notices
  if grep -Eq 'Generic terms|Provenance' notices; then return 1; fi
}

t_a_crate_with_no_text_fails_naming_it() {
  refuses 1 fallback.json unlisted.json
  grep -Fq 'egui 0.39.0' err
  grep -Fq 'hidden 1.0.0' err
}

t_a_vendored_text_for_another_version_fails() {
  echo 'egui 0.38.0 egui' >licenses/crates.txt
  refuses 1 fallback.json
  grep -Fq 'egui 0.38.0' err
  grep -Fq 'egui 0.39.0' err
}

t_a_stale_vendored_line_fails() {
  printf '%s\n' 'extra 0.0.1 egui' 'paint 1.2.3 egui' >licenses/crates.txt
  refuses 1 client.json
  grep -Fq 'extra 0.0.1' err
  grep -Fq 'paint 1.2.3' err
}

t_the_unicode_tables_notice_supplements_the_crate_licence() {
  cp -r "$HERE/packaging/licenses/regex-syntax" licenses/
  cp "$HERE/packaging/licenses/supplemental.txt" licenses/
  sed 's/paint/regex-syntax/g; s/1\.2\.3/0.8.12/g' client.json >regex.json
  generate regex.json
  python3 -I - <<'PY'
from hashlib import sha256
from pathlib import Path
notice = Path("licenses/regex-syntax/LICENSE-UNICODE").read_bytes()
assert sha256(notice).hexdigest() == "74db5baf44a41b1000312c673544b3374e4198af5605c7f9080a402cec42cfa3"
output = Path("notices").read_bytes()
assert output.count(b"regex-syntax 0.8.12\n\n" + notice) == 1
assert b"regex-syntax 0.8.12\n\nShared terms" in output
PY
}

t_a_missing_supplemental_text_fails() {
  echo 'paint 1.2.3 missing' >licenses/supplemental.txt
  refuses 2 client.json
  grep -Fq 'missing' err
}

t_stale_supplemental_texts_fail() {
  printf 'Shared terms' >licenses/duplicate
  printf '%s\n' 'paint 1.2.2 egui/FONT' 'paint 1.2.3 duplicate' >licenses/supplemental.txt
  refuses 1 client.json
  grep -Fq 'paint 1.2.2' err
  grep -Fq 'paint 1.2.3' err
}

t_a_supplement_cannot_replace_a_missing_crate_licence() {
  echo 'egui 0.39.0 egui/FONT' >licenses/supplemental.txt
  refuses 1 fallback.json
  grep -Fq 'missing licence text for egui 0.39.0' err
}

t_one_text_is_printed_once_for_all_its_crates() {
  generate client.json tray.json
  [[ $(grep -Fxc 'Shared terms' notices) == 1 ]]
  [[ $(grep -Ex 'draw 2.0.0|paint 1.2.3' notices) == $'draw 2.0.0\npaint 1.2.3' ]]
}

t_a_crate_in_two_apps_appears_once() {
  generate client.json tray.json
  [[ $(grep -Fxc 'paint 1.2.3' notices) == 1 ]]
}

t_the_workspaces_own_crates_are_left_out() {
  generate client.json
  if grep -Eq 'app 1.0.0|Workspace terms' notices; then return 1; fi
}

t_assets_are_listed_with_their_licence() {
  mkdir fonts
  touch fonts/Example-{Light,Regular}.ttf
  echo 'Font licence' >fonts/OFL.txt
  echo 'fonts/Example-*.ttf fonts/OFL.txt' >licenses/assets.txt
  generate client.json
  grep -Fxq 'fonts/Example-Light.ttf' notices
  grep -Fxq 'fonts/Example-Regular.ttf' notices
  [[ $(grep -Fxc 'Font licence' notices) == 2 ]]
}

t_bad_inputs_are_refused() {
  echo '{}' >bad.json
  refuses 2 bad.json
  sed 's/"source_path": "LICENSE"/"source_path": ""/' client.json >bad.json
  refuses 2 bad.json
  echo 'missing-*.ttf OFL.txt' >licenses/assets.txt
  refuses 2 client.json
}

t_invalid_crate_sources_are_refused() {
  sed '/"package"/s/"registry+example"/false/' client.json >bad.json
  refuses 2 bad.json
  sed '/"crate"/s/"registry+example"/42/' client.json >bad.json
  refuses 2 bad.json
}

t_accepted_licences_match_deny() {
  cd "$HERE"
  python3 -I - <<'PY'
import tomllib
deny = tomllib.load(open("deny.toml", "rb"))["licenses"]
about = tomllib.load(open("packaging/about.toml", "rb"))
allowed = deny["allow"] + [name for e in deny["exceptions"] for name in e["allow"]]
assert about["accepted"] == list(dict.fromkeys(allowed))
assert about["accepted"][0] == "MIT"
PY
}

t_every_bundled_font_is_listed() {
  cd "$HERE"
  python3 -I - <<'PY'
from pathlib import Path
patterns = [line.split()[0] for line in Path("packaging/licenses/assets.txt").read_text().splitlines()
            if line.strip() and not line.startswith("#")]
for font in Path("assets/fonts").iterdir():
    if font.suffix.lower() in {".ttf", ".otf"}:
        assert any(font in Path().glob(pattern) for pattern in patterns), font
PY
}

t_every_bundled_scheme_has_its_own_licence() {
  cd "$HERE"
  python3 -I - <<'PY'
from pathlib import Path
rows = dict(line.split() for line in Path("packaging/licenses/assets.txt").read_text().splitlines()
            if line.strip() and not line.startswith("#"))
schemes = sorted(Path("crates/witty-config/src/schema/schemes").glob("*.rs"))
assert schemes
for scheme in schemes:
    assert rows.get(str(scheme)) == f"packaging/licenses/schemes/{scheme.stem}.txt", scheme
PY
}

t_egui_default_fonts_include_all_their_notices() {
  cd "$HERE/packaging/licenses"
  local folder file
  folder="$(awk '$1 == "epaint_default_fonts" { print $3 }' crates.txt)"
  [[ -n $folder ]]
  for file in LICENSE-MIT OFL.txt UFL.txt Hack-Regular.txt emoji-icon-font-mit-license.txt; do
    [[ -s $folder/$file ]]
  done
}

t_every_vendored_folder_has_its_source() {
  cd "$HERE/packaging/licenses"
  local name version folder file
  while read -r name version folder; do
    [[ -z $name || $name == '#'* ]] && continue
    grep -Eq '^Commit [0-9a-f]{40}$|^Tag [^ ]+$' "$folder/SOURCE"
    grep -Eq '^https?://' "$folder/SOURCE"
    [[ -n $(find "$folder" -maxdepth 1 -type f ! -name SOURCE -size +0c -print) ]]
    for file in "$folder"/*; do
      if [[ ${file##*/} != SOURCE ]]; then grep -Fq "${file##*/}" "$folder/SOURCE"; fi
    done
  done <crates.txt
}

pass=0; fail=0
for test in $(compgen -A function t_); do
  (
    set -e
    mkdir -p "$TMP/$test/licenses/egui"
    cd "$TMP/$test"
    cp "$HERE"/scripts/tests/fixtures/notices/*.json .
    touch licenses/{crates,assets,supplemental}.txt
    echo 'Provenance' >licenses/egui/SOURCE
    echo 'Upstream terms' >licenses/egui/LICENSE
    echo 'Bundled font terms' >licenses/egui/FONT
    "$test"
  )
  if [[ $? == 0 ]]; then
    echo "PASS $test"; ((pass+=1))
  else
    echo "FAIL $test"; ((fail+=1))
  fi
done
echo "Passed: $pass, Failed: $fail"
(( fail == 0 ))
