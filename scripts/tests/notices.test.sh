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
  grep '^regex-syntax ' "$HERE/packaging/licenses/supplemental.txt" >licenses/supplemental.txt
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

t_the_wayland_protocol_notices_reach_the_archive() {
  cp -r "$HERE/packaging/licenses/wayland" licenses/
  grep '^wayland-protocols-plasma ' "$HERE/packaging/licenses/supplemental.txt" >licenses/supplemental.txt
  sed 's/paint/wayland-protocols-plasma/g; s/1\.2\.3/0.3.12/g' client.json >plasma.json
  generate plasma.json
  python3 -I - <<'PY'
from pathlib import Path
output = Path("notices").read_text()
assert """/blur.xml
  SPDX-FileCopyrightText: 2015 Martin Gräßlin
  SPDX-FileCopyrightText: 2015 Marco Martin

  SPDX-License-Identifier: LGPL-2.1-or-later
""" in output
for name in ("LGPL-2.1-or-later", "MIT-CMU", "BSD-3-Clause"):
    text = Path(f"licenses/wayland/{name}.txt").read_text()
    assert output.count("wayland-protocols-plasma 0.3.12\n\n" + text) == 1, name
assert "GNU LESSER GENERAL PUBLIC LICENSE" in output
PY
}

# binding_crate LICENCE LABEL: a stand-in cargo that reports one crate, bindings 1.0.0, declaring LICENCE. Its source
# names one protocol file, which carries LABEL.
binding_crate() {
  mkdir -p bin bindings/src bindings/protocols
  cat >bin/cargo <<STUB
#!/bin/sh
cat <<'JSON'
{"packages": [
  {"name": "bindings", "version": "1.0.0", "source": "registry+example", "license": "$1",
   "manifest_path": "$PWD/bindings/Cargo.toml", "dependencies": [{"name": "wayland-scanner"}]},
  {"name": "paint", "version": "1.2.3", "source": "registry+example", "license": "MIT",
   "manifest_path": "$PWD/paint/Cargo.toml", "dependencies": []}
]}
JSON
STUB
  chmod +x bin/cargo
  echo 'generate!("./protocols/glow.xml");' >bindings/src/lib.rs
  cat >bindings/protocols/glow.xml <<XML
<protocol name="glow">
  <copyright><![CDATA[
    SPDX-FileCopyrightText: 2015 Example Author

    SPDX-License-Identifier: $2
  ]]></copyright>
</protocol>
XML
  touch bindings/protocols/unused.xml
}

protocol_notices() {
  PATH="$PWD/bin:$PATH" python3 -I "$HERE/scripts/protocol-notices.py" --licenses licenses "$@"
}

t_protocol_notices_are_written_from_the_locked_crates() {
  binding_crate MIT LGPL-2.1-or-later
  printf '%s\n' 'bindings 1.0.0 wayland/bindings.txt' 'bindings 1.0.0 wayland/LGPL-2.1-or-later.txt' \
    >licenses/supplemental.txt
  protocol_notices --write
  protocol_notices
  grep -Fxq 'protocols/glow.xml' licenses/wayland/bindings.txt
  grep -Fxq '  SPDX-FileCopyrightText: 2015 Example Author' licenses/wayland/bindings.txt
  if grep -Fq 'unused.xml' licenses/wayland/bindings.txt; then return 1; fi
}

t_a_changed_protocol_notice_fails() {
  binding_crate MIT MIT
  echo 'bindings 1.0.0 wayland/bindings.txt' >licenses/supplemental.txt
  protocol_notices --write
  sed -i 's/Example Author/Another Author/' bindings/protocols/glow.xml
  local rc=0
  protocol_notices 2>err || rc=$?
  [[ $rc == 1 && $(wc -l <err) == 1 ]]
  grep -Fq 'bindings.txt does not match bindings 1.0.0' err
}

t_a_protocol_label_without_its_licence_text_fails() {
  binding_crate MIT LGPL-2.1-or-later
  echo 'bindings 1.0.0 wayland/bindings.txt' >licenses/supplemental.txt
  local rc=0
  protocol_notices --write 2>err || rc=$?
  [[ $rc == 1 && $(wc -l <err) == 1 ]]
  grep -Fq 'supplemental.txt lacks: bindings 1.0.0 wayland/LGPL-2.1-or-later.txt' err
}

t_protocol_notices_refuse_a_lock_without_bindings() {
  binding_crate MIT MIT
  rm bindings/protocols/glow.xml
  local rc=0
  protocol_notices 2>err || rc=$?
  [[ $rc == 2 ]]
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

# Packaging refuses a row for a version that is not in the build. Say so when the lock changes, not at the next release.
t_every_listed_crate_version_is_locked() {
  cd "$HERE"
  python3 -I - <<'PY'
from pathlib import Path
import tomllib
locked = {(p["name"], p["version"]) for p in tomllib.loads(Path("Cargo.lock").read_text())["package"]}
for manifest in ("crates.txt", "supplemental.txt"):
    rows = [tuple(line.split()[:2]) for line in Path("packaging/licenses", manifest).read_text().splitlines()
            if line.strip() and not line.startswith("#")]
    assert rows
    assert set(rows) <= locked, sorted(set(rows) - locked)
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
