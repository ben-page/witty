# 0062. The Linux download

- Status: Accepted
- Date: 2026-12-17
- Deciders: owner, Codex session

## Context
The first preview needs one download that people can install without Rust or root access. The owner's local
build required glibc 2.44. Even Ubuntu 24.04 supplied only 2.39. Shipping compiled programs also means
distributing the licences of the crates and fonts in them (#77). See
[the preview design, §9](../superpowers/specs/2026-12-15-preview-1-design.md#9-the-download).

## Decision
Ship `witty-<version>-x86_64-linux.tar.xz` and its `.sha256` file. Unpacking creates one folder named
`witty-<version>-x86_64-linux/`.

- `bin/` with `witty`, `witty-server`, `witty-tray` and `witty-keeper`
- `install.sh`, `scripts/install-desktop.sh`, `assets/icons/` and a short `README`
- `LICENSE-MIT`, `LICENSE-APACHE` and `THIRD-PARTY-NOTICES.txt`

Build from a clean commit with `scripts/package.sh`, using Podman or Docker and a read-only checkout.
Pin the Ubuntu 22.04 image by digest in `packaging/Containerfile` to build against glibc 2.35.
Use the repository toolchain and lockfile. Build each app separately to avoid unifying features across apps.
Reject a higher glibc requirement than the installer accepts. The highest symbol version measured with
`readelf` across the four programs was `GLIBC_2.35`.

Use `objcopy` to save each program's debug information, strip the program and add a GNU debug link.
Check both files for embedded home paths. The owner keeps the matching `-debug.tar.xz` privately to read
crash reports. The site gets `release.json` from the same build (ADR-0061).

Install per user. Check the architecture, glibc and programs before copying. Stage all four programs in
`~/.local/bin` and rename each into place. Each replacement is atomic and running processes keep their old
files. Reuse `scripts/install-desktop.sh` for icons and the desktop entry. Rerun `./install.sh` to upgrade,
or use `./install.sh --uninstall` to remove the installation and keep settings and sessions.

Generate notices for each build. Fetch the locked dependencies first so `cargo-about` can read metadata
offline, including packages omitted from a release build. Run it for each app and combine the reports in
`scripts/notices.py` with the font licences from `packaging/licenses/assets.txt` (ADR-0024). A generic
SPDX template cannot supply an upstream copyright line. When a crate ships no text, vendor the upstream
licence under `packaging/licenses/` from the commit in its `.cargo_vcs_info.json`. Record the source and
map the exact crate version in `crates.txt`. Fail packaging and name every crate and version without a
shipped or vendored text. Reject stale vendored entries too.

Scan crate roots and list nested licences explicitly. An unrestricted scan took a nested icon licence
for the licence of `epaint_default_fonts` itself and missed Hack. Check nested files on dependency updates.
The verification build covered all 228 external crate versions in the apps' combined normal dependencies
excluding procedural macros. We kept 19 more from macro dependencies in the reports. Of the 247 versions,
13 needed vendored texts. Check for a primary licence before adding any extra notice from
`packaging/licenses/supplemental.txt`. Its versioned entries preserve terms such as the Unicode data
notice shipped inside `regex-syntax` (#726). Review them when updating the dependency.

Ship the notices of the Wayland protocol files that binding crates generate code from, whatever licence
the crate declares (#727). `scripts/protocol-notices.py --write` copies each file's notice from the locked
crates into `packaging/licenses/wayland/`, and `scripts/check.sh` fails when a notice or the text of a
licence it names is missing or out of date. `cargo deny` reads only the declared licence, so it
does not see these labels:

- `wayland-protocols-plasma` 0.3.12 and `wayland-protocols-misc` 0.3.12 declare MIT. KDE labels 17 of the
  30 files the first generates from, and `server-decoration.xml` in the second, LGPL-2.1-or-later. The
  other files with a notice in the six binding crates carry permissive terms. `fullscreen-shell.xml` has
  no notice.
- Both crates come in through winit and smithay-clipboard. A build compiles every protocol in them. Of
  the LGPL-labelled ones, only winit's window blur (`blur.xml`) is used: the stripped `witty` program
  contains the names of its two interfaces and their five requests, and no interface name from the others.
  winit binds the protocol when the compositor offers it. Witty never asks for blur.
- Upstream views differ on whether the label reaches generated code. A wayland-rs maintainer says it does
  not ([wayland-rs#796](https://github.com/Smithay/wayland-rs/issues/796), open). Fedora labelled its
  `wayland-protocols-misc` package `LGPL-2.1-or-later AND MIT` and added the licence text
  ([review](https://bugzilla.redhat.com/show_bug.cgi?id=2344240)). A request to make winit's blur optional
  for this reason is open ([winit#4833](https://github.com/rust-windowing/winit/issues/4833)). KDE has
  since relicensed `appmenu.xml` to MIT, but not `blur.xml`
  ([commit](https://github.com/KDE/plasma-wayland-protocols/commit/d5e0289c15)).

These are facts as of 2026-12-31, not a legal conclusion. Shipping the notices does not settle whether
[ADR-0008](0008-license-mit-or-apache.md)'s rule against copyleft dependencies covers `blur.xml`.

Test the archive in fresh containers with `scripts/package-smoke.sh`. Require Ubuntu 24.04, Ubuntu 26.04,
Debian 13 and current Fedora to pass. Try Ubuntu 22.04 and Debian 12 too. File an issue for a failed
trial and leave it off the download page. As an ordinary user, verify the checksum, unpack, install twice,
launch the desktop entry's command on Xvfb, capture a screenshot and uninstall. Check that state survives.
Inspect each screenshot for a shell prompt before publishing.

## Alternatives considered
- `cargo-zigbuild` could target an older glibc without a container but would add Zig to the release toolchain.
- A static musl executable cannot dynamically load the system's GPU and windowing libraries.
- A `.deb` (#719) covers only one distribution family. Flatpak (#720) needs a design for launching host shells
  via `flatpak-spawn --host`. AppImage (#721) adds a runtime and another packaging step. These formats and
  an AUR package (#722) can reuse the same programs.

## Consequences
Stripping reduced the four programs to about a tenth of their original size in the x86-64 verification
build (workspace version `0.1.0`, first pair of repeat builds).

| Contents | Bytes |
|---|---:|
| Four programs before stripping | 378,912,720 |
| Four stripped programs | 38,526,328 |
| Download including notices | 9,258,992 |
| Separate debug archive | 40,146,408 |

On the verification host, building the Podman image took 2 min 33 s with layers cached through rustup.
Building and splitting the programs alone took 2 min 56 s cold and 7 s warm. Two full packaging runs with
the image and build cache warm took 99.5 s and 100.0 s. The archives, checksum and site metadata matched
byte for byte across those runs.

After integrating concurrent changes and the review fixes, the verification build took 73.5 s with
the cache warm. It produced a 9,282,876-byte download including 269,859 bytes of notices and a
40,217,412-byte debug archive. The checksum file was 98 bytes and the site data was 211 bytes.
The build required glibc 2.35. The site validator accepted the generated release data.

Ubuntu 22.04, 24.04 and 26.04, Debian 12 and 13, and Fedora 45 all passed with Podman. Each screenshot
showed a shell prompt. Xvfb and llvmpipe exercised software rendering only. Real GPUs and Wayland desktops
remain outside this test. An arm64 download needs its own build and smoke runs (#723).

Updates are manual (#724). A new window offers **Upgrade…** only for a newer protocol (#718).
With the same protocol the old server keeps running until **File › Quit and End Everything**, which
ends every terminal.
