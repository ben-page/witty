# Packaging (the preview 1 download) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags (one, with a default taken; answer before Task 3):**
1. **A new build-time tool for the third-party notices: `cargo-about`, pinned `=0.9.3`** (newest on crates.io on
   2026-12-16; Task 0 re-checks). The pin lives in `packaging/Containerfile`: it is installed into the build image
   with `cargo install --locked`, so neither the host nor `scripts/check.sh` needs it. Recommended because it
   identifies each licence text by content, not file name, and reports which text it used per crate. Cost: about 3
   minutes added to the image build, once; an `accepted` list in `packaging/about.toml` copying `deny.toml`'s (a test
   keeps them equal); and a post-processor (`scripts/notices.py`) for crates that ship no text, which both options
   need. Cheaper, no new tool: `scripts/notices.py` reads `cargo metadata` and takes each crate's
   `LICENSE*`/`COPYING*`/`NOTICE*` files by name (how the facts below were measured). Its cost: a file's name is
   trusted for its content, and the matching rules are ours. Without an answer, Task 3 uses `cargo-about`.

**Names.** This plan runs after the rename (spec §4), which landed in faa10093, and every name in it is
the renamed one: programs `witty`, `witty-server`, `witty-tray`, `witty-keeper`; packages `witty-<app>-app`; crates
`witty-*` in `crates/witty-*`; app id, icons and folders `witty`; variables `WITTY_*`. The facts were checked before the
rename, under the old names.

**Goal:** `scripts/package.sh` turns a clean commit into the preview 1 download (an x86-64 Linux archive for glibc 2.35
and newer, with installer, uninstaller and third-party notices, #77), its SHA-256, the `release.json` the site reads and
a separate debug-symbols archive; `scripts/package-smoke.sh` proves it in clean containers; `releasing.md` gains the
owner's release steps and the preview-gate rule.

**Architecture:** one script in two halves, joined by a folder layout (`/out`).
- In a container (`scripts/package.sh --in-container`, image `packaging/Containerfile`, Ubuntu 22.04, glibc 2.35):
  build each app alone with the pinned toolchain, split each binary into a stripped program and a debug file, measure
  the newest glibc symbol needed, and write `cargo-about`'s JSON per app.
- On the host (`scripts/package.sh`): refuse a dirty tree, run the container, check its output (glibc, home paths),
  assemble the notices (`scripts/notices.py`) and the archive folder, and move the outputs into `target/dist/` only
  when every check passed.
- The archive mirrors the repo where it reuses a script: `scripts/install-desktop.sh` ships unchanged beside
  `assets/icons/`. The archive's own installer is `packaging/install.sh`.

**Tech Stack:** bash; Python 3 (`-I`, standard library); podman or docker; Ubuntu 22.04 image with rustup and
`cargo-about` 0.9.3; binutils (`objcopy`, `readelf`); `tar`, `xz`. No Rust change, no new crate.

**Spec:** `docs/superpowers/specs/2026-12-15-preview-1-design.md` §3 (preview-gate rule), §9 (the download), §10
(owner's steps). Read all of it: §6 (download page) and §7 (`install.md`) consume what this plan produces. The site plan
(`2026-12-16-site.md`) reads `release.json` with the same types, and adds `site/src/data/systems.json`.

**Binding:** `docs/rules/core.md`; `docs/rules/process/releasing.md`, `public-repo.md`, `specs-and-plans.md`,
`tracker.md`; `docs/engineering/standards.md` §1.2, §3; ADR-0008, 0021 (the tray's program name), 0024 (bundled
assets), 0037 and 0055 (keeper, upgrade).

## Facts the tasks rest on (checked at bb0adbab, before the rename)

- **`scripts/install.sh`'s `apps()`** prints `<dir> <package>`: `client witty-client-app`, `server witty-server-app`,
  `tray witty-tray-app`, `keeper witty-keeper-app`. Sourced, it only defines `apps`; `check.sh` and `bench-common.sh`
  source it and read `read -r dir pkg`, so a third column would break them. Each app has one `[[bin]]`: `witty`,
  `witty-server`, `witty-tray`, `witty-keeper`. `build_release_apps` (`scripts/bench-common.sh:39`) is `cargo build
  --release --locked -p <pkg>` per app; that file makes folders and sets traps when sourced, so `package.sh` repeats
  the loop.
- **`scripts/install-desktop.sh --bin <absolute path>`** writes `$XDG_DATA_HOME/applications/witty.desktop` (Exec =
  that path) and the icons, read from `$(dirname "$0")/../assets/icons` (`hicolor/<9 sizes>/apps/witty.png`,
  `witty.svg`, `witty-symbolic.svg`); `--uninstall` removes exactly those.
- **The programs find each other beside themselves:** `sibling_binary`, `sibling_present`, `own_in`
  (`crates/witty-platform/src/launch.rs:158-201`; a replaced running executable reads `<path> (deleted)` and its new
  sibling is started); the server starts `witty-tray` from `current_exe().parent()`
  (`apps/server/src/tray_helper.rs:11-17`). Hooks name `witty-server` by `current_exe` (`apps/server/src/hook.rs:112`).
  So all four go in one stable folder.
- **`rust-toolchain.toml`:** `channel = "1.100"`, plus `rustfmt`, `clippy` and the Windows and macOS targets.
  `RUSTUP_TOOLCHAIN=<channel>` overrides the file, so a container fetches no extra targets.
  **`[profile.release] debug = 1`** (line tables) goes into the debug files.
- **Version:** `[workspace.package] version = "0.1.0"`, and every internal `[workspace.dependencies]` entry says
  `version = "0.1.0"`, which does not match `0.1.0-preview.1`: a preview version is set in both (`releasing.md` step 1
  says so). `CARGO_PKG_VERSION` is used only as text (`git grep -n CARGO_PKG_VERSION -- crates apps`).
- **`deny.toml`** allows ten permissive licences; its exceptions add `0BSD` (`doctest-file`, `recvmsg`), `OFL-1.1` and
  `Ubuntu-font-1.0` (`epaint_default_fonts`).
- **Linked crates** (`cargo metadata --locked --filter-platform x86_64-unknown-linux-gnu`, normal edges from the four
  apps, proc-macros left out): 244 external. 14 ship no licence file: `accesskit 0.25.2`; `ecolor`, `eframe`, `egui`,
  `egui-wgpu`, `egui-winit`, `egui_glow`, `egui_system_font_provider`, `emath`, `epaint`, `epaint_default_fonts` (all
  `0.38.0`); `harfrust 0.5.2` (`0.15.0` has one); `profiling 1.0.18`; `spirv 0.4.0+sdk-1.4.341.0`. `dpi 0.1.1` (winit
  git source) has `LICENSE`. Neither `alacritty_terminal` nor any `rio-*` crate is linked: #77's named cases are gone.
- **Bundled non-crate assets:** Inter Regular and Medium (`assets/fonts/`, `assets/fonts/OFL.txt`, ADR-0024), compiled
  in by `crates/witty-ui/src/chrome.rs:43-49`. The icons are the project's own.
- **Native build needs:** a C compiler (`wayland-backend`'s build script) and `pkg-config` (`wayland-sys`, `dlopen`);
  no `-dev` packages. Measured in the design session: only `libgcc_s`, `libm`, `libc` are linked; the four programs
  ≈ 357 MB unstripped, ≈ 36.9 MB stripped, ≈ 9.6 MB as `.tar.xz`; the host build needs `GLIBC_2.44` (client), 2.39.
- **Script tests:** `scripts/tests/run-all.sh` runs every `scripts/tests/*.test.sh` at once under `env -i` with only
  `PATH HOME TMPDIR USER LOGNAME TERM LANG LANGUAGE LC_*`, under `timeout` (`WITTY_SUITE_TIMEOUT`, 300 s); a suite's
  last line is `Passed: N, Failed: M`. `install.test.sh` is the model: stand-ins (`cargo`, `pgrep`) first on `PATH`, a
  `mktemp -d` sandbox for `HOME` and `XDG_DATA_HOME`. `repo.test.sh` scans `scripts/*.sh` and `scripts/hooks/*`.
- **`witty --screenshot FILE MS`** saves a PNG after `MS` ms, closes the window, exits non-zero if it saved none
  (`apps/client/src/main.rs:46-59`). **"Upgrade…"** is offered only to an older server whose keeper can hand over,
  judged by protocol version (`crates/witty-ui/src/banner.rs:98-110`).
- **Here:** podman 6.2.1, docker 29.10.2, python3, xz, objcopy, readelf; no `cargo-about`, `cargo-deb`, `appimagetool`,
  `nfpm`. `target/` is ignored; `docs/releases/` does not exist yet.

## Global Constraints

- Own worktree: `scripts/new-worktree.sh packaging`, absolute paths, never the EnterWorktree tool, never commit on
  `main`.
- **The rename has landed** (Task 0). The site plan may run beside this one; shared: `docs/rules/README.md` and the
  next ADR number. Keep edits additive, number the ADR at landing, rebase before Task 8.
- TDD. Each script gets a suite in `scripts/tests/`, sandboxed in `mktemp -d` with stand-ins on `PATH`; no fixed path,
  port or socket. Show each new test failing once against the break its step names. Counts as "Passed: N, Failed: 0".
- **Never run `scripts/install.sh`, `install-desktop.sh`, `release-gate.sh` or the archive's `install.sh` against the
  owner's home**: the archive's installer runs only in a sandboxed `HOME` or a container. Never connect to the owner's
  running Witty; a window opens only in a container, on its own Xvfb.
- **`package.sh` and `package-smoke.sh` never tag, upload or install on the host.** They write only under `target/`
  (`target/package/` caches, `target/dist/` outputs) and run containers. An agent may run both.
- **Build:** in `docker.io/library/ubuntu:22.04` (glibc 2.35) pinned by digest, rustup-init pinned by version and
  sha256; the channel from `rust-toolchain.toml`; `cargo build --release --locked -p <pkg>` once per `apps()` line; the
  repo mounted read-only. ELF work and `cargo-about` run in the container; checks, notices and the archive on the host.
- **Programs:** stripped (`objcopy --only-keep-debug`, then `--strip-all --add-gnu-debuglink`); no program or debug
  file contains the host's `$HOME` or `/root/`.
- **Refuse** any tracked, staged or untracked change (`git status --porcelain` not empty; ignored files don't count).
  Version: `[workspace.package] version` in the root `Cargo.toml`, matching `^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$`.
- **Outputs in `target/dist/`**, for example for `0.1.0-preview.1`:
  - `witty-0.1.0-preview.1-x86_64-linux.tar.xz`, one top folder `witty-0.1.0-preview.1-x86_64-linux/`;
  - `witty-0.1.0-preview.1-x86_64-linux.tar.xz.sha256`, `sha256sum`'s format (`<64 hex>  <archive name>\n`);
  - `witty-0.1.0-preview.1-x86_64-linux-debug.tar.xz`: `witty.debug`, `witty-server.debug`, `witty-tray.debug`,
    `witty-keeper.debug` under a top folder of that name; never inside the main archive;
  - `release.json`, **the contract with the site plan** (spec §6, §10): exactly these six keys.

    ```json
    {
      "version": "0.1.0-preview.1",
      "label": "preview 1",
      "tag": "v0.1.0-preview.1",
      "archive": "witty-0.1.0-preview.1-x86_64-linux.tar.xz",
      "size": 10066329,
      "sha256": "<64 lowercase hex digits of the archive>"
    }
    ```

    `label`: `preview N` for `X.Y.Z-preview.N`, else the version. `tag`: `v` + version. `size`: bytes, a JSON integer.
    Download link: `https://github.com/ben-page/witty/releases/download/<tag>/<archive>`; the sum is that + `.sha256`.
    A placeholder marking is the site plan's; a file written here has none.
- **Archive top folder:** `install.sh` (`packaging/install.sh`), `README` (`packaging/README`), `LICENSE-MIT`,
  `LICENSE-APACHE`, `THIRD-PARTY-NOTICES.txt`, `bin/` with the four programs (0755), `scripts/install-desktop.sh`
  (unchanged), `assets/icons/` (the files `install-desktop.sh` lists).
- **Download page commands** (the site plan copies them): `sha256sum -c <archive>.sha256`, `tar xf <archive>`,
  `cd <top folder>`, `./install.sh`; to remove, `./install.sh --uninstall` from any version's folder.
- **Installer** (spec §9.2, detail in Task 4): per user, no root; programs to `~/.local/bin`; desktop files via
  `scripts/install-desktop.sh --bin "$HOME/.local/bin/witty"`; rerun to upgrade, safe while Witty runs; system checks
  before copying anything; `PATH` warnings; `--uninstall` keeps settings and sessions. Exit 0 done, 1 refused or
  failed, 2 bad arguments. **The running-server message is fixed copy** (never "restart", never promises Upgrade…):

  ```
  install: Witty's server is running (pid <pids>) on the build it started with.
    Open a new Witty window. If it offers Upgrade…, choose it: your terminals move to this build and keep running.
    If it does not, the old server keeps running until File › Quit and End Everything, which ends every terminal.
  ```
- **Notices** (spec §9.3): generated per build, one text per linked crate and per bundled font; a crate with no text
  takes one vendored in `packaging/licenses/` from its repository at the commit its `.cargo_vcs_info.json` names;
  packaging fails, naming every crate and version, when a crate has neither.
- **Proof** (spec §9.4): Ubuntu 24.04, Ubuntu 26.04, Debian 13 and the current Fedora must pass; Ubuntu 22.04 and
  Debian 12 are tried. A tried one that fails gets an issue and is left off the download page.
- Conventional Commits, scopes `scripts`, `packaging`, `docs`, `docs(adr)`; staged by path; `Refs #77` on notices.
- Keep a ledger of rulings (deviation, reason, cost if wrong); write it here at the end as "## Ledger of rulings".

## Review Focus

1. **Reinstall while Witty runs.** Programs are replaced by rename (no "Text file busy"; the running server keeps its
   file); a copy failing halfway leaves the old install whole. Pinned by
   `t_a_second_run_replaces_each_program_by_rename`, `t_a_failed_copy_changes_nothing` (Task 4).
2. **The archive under a path with spaces, or the installer run from another folder.** Pinned by
   `t_runs_from_another_folder_and_a_path_with_spaces` (Task 4).
3. **An earlier install from a checkout** (`~/.cargo/bin/witty` first on `PATH`): the installer says which `witty` a
   shell runs; the menu entry runs the new one. Pinned by `t_warns_when_another_witty_comes_first` (Task 4).
4. **`package.sh` failing, or run twice.** `target/dist/` stays as it was; another version's files (the debug archive
   the owner keeps) survive. Pinned by `t_a_failed_run_writes_nothing`, `t_other_versions_files_stay` (Task 5).
5. **A dependency bump** (egui 0.39, or a new crate without a licence file): packaging fails naming crate and version.
   Pinned by `t_a_vendored_text_for_another_version_fails`, `t_a_crate_with_no_text_fails_naming_it` (Task 3).

---

## Task 0: Pre-flight

- [x] **The rename has landed.** `git ls-files | grep -ic jetty` prints 0, and `git grep -il jetty` lists only
      `docs/adr/0010-project-name-witty.md`, `docs/rules/process/tracker.md` (its old-names rule), the preview-1 spec
      and `docs/superpowers/plans/2026-12-16-*.md` (plus the rename script and its test, if that plan kept them).
      Anything else: stop and report.
- [x] Create the worktree; `scripts/check.sh` green, counts recorded. Stop if red.
- [x] Re-check the facts under the new names; a change is a ruling: `apps()`, the `[[bin]]` names,
      `git grep -n 'sibling_binary\|sibling_present\|TRAY_PROGRAM' -- crates apps`, `rust-toolchain.toml`,
      `[profile.release]`, `icon_files` in `scripts/install-desktop.sh`.
- [x] Find out and record: `ubuntu:22.04`'s digest (`podman pull`, `podman image inspect --format '{{.Digest}}'`); the
      current rustup version and its `x86_64-unknown-linux-gnu` sha256
      (`https://static.rust-lang.org/rustup/archive/<version>/x86_64-unknown-linux-gnu/rustup-init.sha256`); the newest
      `cargo-about` (`cargo search cargo-about --limit 1`); the current Fedora release (`fedora:latest`'s
      `/etc/os-release`).

## Task 1: The packaging script's checks

**Files:** Create `scripts/package.sh`, `scripts/tests/package.test.sh`. Modify `scripts/tests/repo.test.sh` (scan
`packaging/*.sh` too).

**Interfaces (produces), in `scripts/package.sh`; sourced, it defines them and returns, as `install.sh` does:**
- `workspace_version <Cargo.toml>`: prints `[workspace.package] version`; 1 if missing or off the pattern.
- `release_label <version>`: `preview N` for `X.Y.Z-preview.N`, else the version.
- `bin_of <app folder>`: the `name` in the `[[bin]]` table of `<app folder>/Cargo.toml`.
- `require_clean <repo>`: 0 on empty `git -C <repo> status --porcelain`; else prints `package: the tree has
  uncommitted changes:` and the first 10 lines, returns 1.
- `container_engine`: prints `podman` if on `PATH`, else `docker`; else `package: needs podman or docker`, returns 1.
- `max_glibc <file>...`: the highest `GLIBC_x.y[.z]` in `readelf -V -W` of the files, compared per numeric part.
- `version_at_least <have> <need>`: per numeric part (`2.100` ≥ `2.35`).
- `home_leaks <home> <file>...`: prints each file whose bytes hold `<home>/` or `/root/` (`grep -aFl`); 1 if any.

- [x] **Step 1: Failing tests** in `package.test.sh` (sourcing `$HERE/scripts/package.sh`):
  - `t_version_is_the_workspace_packages`: a fixture `Cargo.toml` with `[workspace.dependencies] x = { version =
    "9.9.9" }` before `[workspace.package] version = "0.1.0-preview.1"` and `[package] version = "7.7.7"` after →
    `0.1.0-preview.1`. `t_a_bad_version_is_refused`: `0.1`, `v0.1.0`, `0.1.0 beta`, no section → 1.
  - `t_label_names_a_preview`: `0.1.0-preview.1` → `preview 1`, `0.1.0-preview.12` → `preview 12`, `1.0.0` and
    `1.0.0-rc.1` → themselves.
  - `t_bin_of_reads_each_apps_program`: over the real `apps()`: `witty witty-server witty-tray witty-keeper`.
  - `t_a_dirty_tree_is_refused`: a `git init` fixture (identity by `-c` flags, never `git config`): clean → 0; a
    modified, a staged and an untracked file → 1 each; an ignored file → 0.
  - `t_max_glibc_takes_the_highest`: a stand-in `readelf` printing `GLIBC_2.2.5`, `GLIBC_2.4`, `GLIBC_2.34`,
    `GLIBC_2.35`, `GLIBC_PRIVATE` → `2.35`. Break: a plain `sort` (gives `2.4`).
  - `t_version_at_least_compares_numerically`: `2.35 2.35`, `2.100 2.35`, `3.0 2.35` yes; `2.4 2.35` no.
  - `t_home_leaks_names_each_file`: files holding `$FAKEHOME/x`, `/root/.cargo`, nothing → first two named, 1.
  - `t_no_engine_is_refused`: neither on `PATH` → 1 and the message.
- [x] **Step 2:** Run `bash scripts/tests/package.test.sh`: FAIL (no script).
- [x] **Step 3:** Implement. The header says what it does and writes, that it never tags, uploads or installs, its exit
      codes (0 written, 1 a check failed, 2 refused or bad arguments) and prerequisites (podman or docker, git,
      python3, tar, xz, sha256sum).
- [x] **Step 4:** Suite green; `bash scripts/tests/run-all.sh` counts.
- [x] **Step 5:** Commit `feat(scripts): package.sh's checks: version, clean tree, glibc and home paths`.

## Task 2: The build in a container

**Files:** Create `packaging/Containerfile`. Modify `scripts/package.sh`, `scripts/tests/package.test.sh`.

**Interfaces:**
- Produces **the `/out` layout**, the contract between the halves: `/out/bin/<program>` (stripped, 0755),
  `/out/debug/<program>.debug`, `/out/glibc.txt` (one line, e.g. `2.35`), `/out/about/<app dir>.json` (Task 3). On
  the host, `/out` is a fresh `mktemp -d` under `target/package/`.
- `build_image <engine>`: prints `witty-package:<channel>-<12 hex of sha256(Containerfile)>`, building it
  (`--build-arg RUST_CHANNEL=<channel>`) only when the engine lacks it.
- `run_build <engine> <image> <out dir>`: runs `/src/scripts/package.sh --in-container` with the repo at `/src:ro`,
  `target/package/cargo` at `/cargo` and `target/package/target` at `/target` (read-write), `<out dir>` at `/out`;
  `CARGO_HOME=/cargo`, `CARGO_TARGET_DIR=/target`, `RUSTUP_TOOLCHAIN=<channel>`, `HOME=/tmp/build-home`; podman with
  `--userns=keep-id`, docker with `--user "$(id -u):$(id -g)"`, so the outputs are the user's.

- [x] **Step 1: `packaging/Containerfile`:** `FROM docker.io/library/ubuntu:22.04@sha256:<digest>`; `apt-get install
      --no-install-recommends build-essential pkg-config ca-certificates curl xz-utils binutils`; rustup-init fetched
      and checked with `sha256sum -c`, run with `--profile minimal --default-toolchain $RUST_CHANNEL`
      (`RUSTUP_HOME=/usr/local/rustup`, readable by any user); `cargo install --locked cargo-about --version =0.9.3`;
      `/usr/local/cargo/bin` on `PATH`. A comment per pin says how to move it.
- [x] **Step 2: Failing tests** (stand-in engine logging its arguments): `t_the_image_is_built_once` (`image exists`
      false → one `build`; true → none); `t_the_build_mounts_the_repo_read_only` (`<repo>:/src:ro`, the env above, no
      host `$HOME` in any argument); `t_docker_runs_as_the_user`.
- [x] **Step 3:** Implement `--in-container`: per `apps()` line, `cargo build --release --locked -p <pkg>`, then the
      `objcopy` split into `/out`; then `max_glibc /out/bin/* > /out/glibc.txt`. Outside a container (no
      `/.dockerenv`, no `/run/.containerenv`) it exits 2.
- [x] **Step 4: Real run** (a scratch script that sources `package.sh` and calls `build_image` and `run_build`).
      Record: image and build times; each program's size before and after; `glibc.txt` (expected ≤ 2.35); `readelf -n`
      showing a GNU build ID in each program and `.debug` (none: add `-C link-arg=-Wl,--build-id` via `RUSTFLAGS`, a
      ruling); `ldd` of each (expected `libgcc_s`, `libm`, `libc`, the loader); `home_leaks "$HOME"` (expected none).
- [x] **Step 5:** Suite green, `run-all.sh` counts. Commit `feat(packaging): the build image and the build in it`.

## Task 3: Third-party notices (#77)

**Files:** Create `packaging/about.toml`, `scripts/notices.py`, `scripts/tests/notices.test.sh` (fixtures in
`scripts/tests/fixtures/notices/`), `packaging/licenses/crates.txt`, `packaging/licenses/assets.txt`, the vendored
folders under `packaging/licenses/`. Modify `scripts/package.sh` (`--in-container` writes `/out/about/<dir>.json`).

**Interfaces:**
- `packaging/about.toml`: `accepted` = `deny.toml`'s `allow`, then the licences its `exceptions` allow (MIT first, so a
  dual-licensed crate's notice is its MIT text); `targets = ["x86_64-unknown-linux-gnu"]`;
  `ignore-build-dependencies`, `ignore-dev-dependencies`, `no-clearly-defined` all `true`.
- In the container, per app: `cargo about generate --format json --fail --locked --offline -c packaging/about.toml
  -m apps/<dir>/Cargo.toml > /out/about/<dir>.json`.
- `crates.txt`: lines `<crate> <version> <folder>` (`#` comments). Each folder holds the texts and a `SOURCE`: the
  repository URL, the commit (from `.cargo_vcs_info.json`, else the version's tag, said so) and each file's path there.
- `assets.txt`: lines `<asset glob> <licence file>`, e.g. `assets/fonts/Inter-*.ttf assets/fonts/OFL.txt`.
- `python3 -I scripts/notices.py --title <text> --vendored <crates.txt> --assets <assets.txt> --out <file>
  <about.json>...`: exit 0 written; 1 a crate has no text or `crates.txt` has a stale line (all listed on stderr,
  nothing written); 2 bad arguments or input.
- Rules: a crate is a name and version, once across all inputs; crates with no `source` (the workspace's) are left
  out; a crate's texts are the `cargo-about` licences listing it in `used_by` with a `source_path`; with none, its
  `crates.txt` folder's files (not `SOURCE`). A line is stale when its crate is not linked at that version or has a
  text of its own. Output: the title; one block per distinct text, with its crates (`name version`, sorted); then
  each asset with its licence.

- [x] **Step 1: Find out** what `cargo-about` gives, in the image on the real tree: for `egui`,
      `jq '.licenses[] | select(any(.used_by[]; .crate.name=="egui")) | {id, source_path}'` (expected `source_path`
      null); the keeper's JSON lacks `egui` and the client's has it (`-m` limits it to one app); the list of crates
      whose texts all lack `source_path`, against the 14. A difference, or a `--fail` stop on a crate that has a file,
      is handled in `about.toml` (a `clarify` with its checksum) and written in the ledger.
- [x] **Step 2: Vendor the texts.** Per crate of Step 1's list: read `.cargo_vcs_info.json` in its registry folder,
      fetch its repository's licence files at that commit (`git clone --filter=blob:none`, `git show <sha>:<path>`),
      write them with `SOURCE`. The egui family shares a folder only if all name one commit. `epaint_default_fonts`
      also takes its fonts' licences (OFL-1.1, the Ubuntu Font Licence) from its `fonts/` folder. Nothing is edited;
      a repository with no copyright line says so in `SOURCE`.
- [x] **Step 3: Failing tests** on hand-written `cargo-about`-shaped fixtures (one-line texts; no real text copied):
  - `t_a_crates_own_text_is_used`; `t_a_crate_with_no_text_takes_the_vendored_one`.
  - `t_a_crate_with_no_text_fails_naming_it`: two such crates → 1, both named with versions, no output file.
  - `t_a_vendored_text_for_another_version_fails`: `crates.txt` has `egui 0.38.0`, the input `egui 0.39.0` → 1,
    naming both versions.
  - `t_a_stale_vendored_line_fails`: a line for a crate not in the input; one for a crate with its own text.
  - `t_one_text_is_printed_once_for_all_its_crates`; `t_a_crate_in_two_apps_appears_once`;
    `t_the_workspaces_own_crates_are_left_out`; `t_assets_are_listed_with_their_licence`.
  - `t_accepted_licences_match_deny` (`tomllib` over the real files; break: drop `0BSD` from `about.toml`);
    `t_every_bundled_font_is_listed` (each `assets/fonts/*.ttf`/`*.otf` matches a glob in the real `assets.txt`);
    `t_every_vendored_folder_has_its_source` (each folder exists with a text and a `SOURCE` naming a 40-hex commit or
    a tag).
- [x] **Step 4:** Implement `notices.py`; suite green; then a real run over Step 1's JSON: exit 0; record the file's
      size and crate count (expected 244 ± what Step 1 found).
- [x] **Step 5:** Commit `feat(packaging): third-party notices from cargo-about, with vendored texts` (`Refs #77`).

## Task 4: The archive's installer

**Files:** Create `packaging/install.sh`, `packaging/README`, `scripts/tests/package-install.test.sh`.

**Interfaces:**
- `packaging/install.sh [--uninstall]` finds its folder with `$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)`; one line
  `MIN_GLIBC=2.35`, which `package.sh` reads (Task 5).
- Order: arguments → `uname -s`/`uname -m` → `getconf GNU_LIBC_VERSION` (`glibc X.Y`; anything else, or a failure, is
  "not glibc") → the four `bin/` files present and executable → each copied to `~/.local/bin/.witty-new-<program>.$$`
  → `mv -f` each into place → `bash scripts/install-desktop.sh --bin "$HOME/.local/bin/witty"` → `PATH` warnings →
  the running-server message (`pgrep -x witty-server`, skipped without `pgrep`) → `installed Witty in ~/.local/bin;
  start it from your app menu`. A failure before the renames removes the temporary files.
- Refusals end `Nothing was installed.`: `install: Witty runs on x86-64 Linux; this system is <uname -s> <uname -m>.`;
  `install: Witty needs glibc <MIN_GLIBC> or newer; this system has glibc <v>.` or `…; this system's C library is not
  glibc, or its version could not be read.`; `install: <path> is missing; unpack the archive again.`
- Warnings: `install: ~/.local/bin is not on your PATH, so a shell will not find witty (the app menu entry works
  without it). Add it to PATH in your shell's startup file.`; `install: the witty a shell runs is <path>, not
  ~/.local/bin/witty. Remove the other copy (from a checkout: scripts/install.sh --uninstall there), or put
  ~/.local/bin first on PATH.` A `PATH` entry `$HOME/.local/bin` with or without a trailing `/` counts.
- `--uninstall` removes `~/.local/bin/{witty,witty-server,witty-tray,witty-keeper}` and runs `scripts/install-desktop.sh
  --uninstall`, nothing else; prints `removed Witty; your settings and sessions are kept`. With a server running it
  adds `uninstall: Witty's server is still running (pid <pids>). Quit it with File › Quit and End Everything, which
  ends every terminal.`
- `packaging/README`, under 40 lines: spec §5.1's sentence on what Witty is; install and uninstall commands; needs
  (x86-64 Linux, glibc 2.35 or newer, a Wayland or X11 session, a Vulkan or OpenGL driver; on GNOME, the AppIndicator
  and KStatusNotifierItem Support extension for the tray icon); `https://ben-page.github.io/witty/docs/`;
  `https://github.com/ben-page/witty/issues`; the licence and `THIRD-PARTY-NOTICES.txt`.

- [x] **Step 1: Failing tests.** Each stages an archive folder in its sandbox (the real `packaging/install.sh`,
      `scripts/install-desktop.sh` and `assets/icons`, four `#!/bin/sh` stand-in programs with a build marker) and puts
      stand-ins for `uname`, `getconf`, `pgrep` first on `PATH` (default `Linux`, `x86_64`, `glibc 2.39`, no server):
  - `t_installs_the_four_programs_and_the_desktop_files`; `t_the_menu_entry_runs_the_installed_witty`.
  - `t_a_second_run_replaces_each_program_by_rename`: a new marker; each inode differs from the first install's; no
    `.witty-new-*` left. Break: `cp` in place.
  - `t_a_failed_copy_changes_nothing`: `chmod 000` the staged `bin/witty-keeper` over an install → 1; the installed
    four byte-identical to before; no temporary file left.
  - `t_a_running_server_gets_the_upgrade_advice`: the fixed copy's three lines, with the pid.
  - `t_warns_when_local_bin_is_not_on_path`; `t_warns_when_another_witty_comes_first`;
    `t_no_warning_when_local_bin_comes_first` (with and without a trailing `/`).
  - `t_refuses_another_system_before_copying` (`aarch64`; `Darwin`); `t_refuses_an_old_or_unknown_c_library`
    (`glibc 2.31`; `getconf` silent with exit 1): each → 1, its message, no `~/.local/bin`, no desktop entry.
    `t_accepts_glibc_from_the_minimum_up`: `glibc 2.35` and `glibc 2.100` install.
  - `t_refuses_a_missing_program`: staged `bin/witty-tray` absent → 1, named, nothing written.
  - `t_runs_from_another_folder_and_a_path_with_spaces`: the archive under `<sandbox>/my downloads/`, run from `/`.
  - `t_uninstall_removes_exactly_what_it_installed`: an `other` program in `~/.local/bin`,
    `~/.config/witty/config.toml` and `~/.local/state/witty/sessions.json` stay; the four, the entry and icons go.
    `t_uninstall_names_a_running_server`. `t_rejects_unknown_arguments` (`--bogus`; two arguments → 2).
- [x] **Step 2:** Run: FAIL. **Step 3:** Implement `install.sh`; write `README`.
- [x] **Step 4:** Suite green, breaks shown, `run-all.sh` counts (`repo.test.sh` now scans `packaging/*.sh`).
- [x] **Step 5:** Commit `feat(packaging): the download's installer and uninstaller`.

## Task 5: The archive, its sum, release.json and the debug archive

**Files:** Modify `scripts/package.sh` (main), `scripts/tests/package.test.sh`.

**Interfaces:**
- `stage_archive <top folder> <out dir> <notices file>`: the archive's top folder from the repo and `<out dir>/bin`.
- `write_release_json <file> <version> <archive>`: the six keys (`python3 -I`, `json.dump`, indent 2).
- `scripts/package.sh` (no arguments; any → 2): `require_clean` → `workspace_version` → `container_engine` →
  `build_image` → `run_build` → `version_at_least "$MIN_GLIBC" "$(<glibc.txt)"` (`MIN_GLIBC` read from
  `packaging/install.sh`; a failure names both) → `home_leaks "$HOME"` over `bin/` and `debug/` → `notices.py` →
  `stage_archive` → `tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@<commit time> | xz -9`, for both
  archives → `.sha256` → `release.json`. All in `target/package/run.XXXX/`; only at the end are the four outputs moved
  into `target/dist/`. Last line: `package: built <commit sha> as <archive>`.

- [x] **Step 1: Failing tests**, end to end, in a fixture repo the test commits: the real `scripts/package.sh`,
      `install.sh`, `install-desktop.sh`, `notices.py`, `packaging/`, `assets/icons/`, `assets/fonts/OFL.txt`,
      `LICENSE-*`, the four `apps/*/Cargo.toml`, and a root `Cargo.toml` at `0.1.0-preview.1`. A stand-in `podman`
      answers `image exists`, `build`, `run`; on `run` it fills the mounted `/out` per the layout (stand-in programs and
      `.debug` files, `glibc.txt` = `${STUB_GLIBC:-2.35}`, `about/<dir>.json` fixtures whose crates have texts);
      `STUB_LEAK=1` writes the sandbox `$HOME` into `bin/witty`.
  - `t_outputs_are_named_by_the_version`: exactly the four files.
  - `t_the_sum_checks_with_sha256sum`: `cd target/dist && sha256sum -c <archive>.sha256`.
  - `t_release_json_is_the_contract`: the six keys only; `size` an integer equal to `stat -c %s`; `sha256` the file's;
    `label` `preview 1`; `tag` `v0.1.0-preview.1`.
  - `t_the_archive_has_one_top_folder_and_the_layout`: every path under the top folder; the files of the layout, the
    programs at 0755, each icon `install-desktop.sh` lists; no `.debug` file.
  - `t_the_staged_archive_installs`: unpacked in the sandbox, its `install.sh` with Task 4's stand-ins → 0 and
    `witty.desktop` written.
  - `t_a_failed_run_writes_nothing`: after a good run, `STUB_GLIBC=2.39` → 1 naming `2.39` and `2.35`; `STUB_LEAK=1`
    → 1 naming `bin/witty`; each time `target/dist/` byte-identical to before, no `target/package/run.*` left.
  - `t_other_versions_files_stay`: a `witty-0.0.9-x86_64-linux-debug.tar.xz` survives.
  - `t_a_dirty_tree_writes_nothing`: an untracked file → 2, no engine call.
- [x] **Step 2:** Run: FAIL. **Step 3:** Implement. **Step 4:** Suite green, breaks shown, `run-all.sh` counts.
- [x] **Step 5: Real run:** `scripts/package.sh` on the committed tree. Record the four sizes (archive expected under
      10 MB), the time, `glibc.txt`, the notices' crate count; unpack and `sha256sum -c`. Run again and record whether
      the archive's sha256 repeats (reported, not required).
- [x] **Step 6:** Commit `feat(scripts): package.sh writes the download, its sum, release.json and debug symbols`.

## Task 6: Proof in clean containers

**Files:** Create `scripts/package-smoke.sh`, `packaging/smoke-in-container.sh`, `scripts/tests/package-smoke.test.sh`.

**Interfaces:**
- `scripts/package-smoke.sh [--only <image>]`: the archive from `target/dist/release.json`; for each of
  `MUST=(ubuntu:24.04 ubuntu:26.04 debian:13 fedora:<N>)` and `TRIED=(ubuntu:22.04 debian:12)`, runs
  `packaging/smoke-in-container.sh` with `target/dist/` mounted read-only and `target/dist/smoke/` read-write; writes
  `target/dist/smoke/<image, : as ->.{log,png}` and `summary.txt`, one line per image: `<image>@<digest> <must|tried>
  <PASS|FAIL> <step>`. Exit 0 every must-pass passed, 1 one failed, 2 no `release.json`, archive or engine, or bad
  arguments.
- `packaging/smoke-in-container.sh`, as root: installs the desktop minimum for its family (`/etc/os-release` `ID`,
  `ID_LIKE`; apt or dnf): Xvfb, Mesa's Vulkan (lavapipe) and OpenGL drivers, the Vulkan loader, `libxkbcommon-x11`, the
  X cursor, randr and input libraries, fontconfig and a monospace font, `xz`, `procps`. Then as a new user `tester`
  (`runuser -u tester --`): `sha256sum -c`; unpack in `/tmp`; `./install.sh` twice (the second is the upgrade path);
  Xvfb `:99` at 1280x800x24; the desktop entry's `Exec` path with `--screenshot /smoke/<name>.png 10000`,
  `WITTY_LOG=info` and fresh XDG runtime, state and config folders under `/tmp`; `./install.sh --uninstall`, then the
  four programs and `witty.desktop` are gone and the state folder stays. A failing step fails the image, named.
- The libraries the client loads: `strings -a bin/witty | grep -oE 'lib[a-zA-Z0-9_+-]+\.so(\.[0-9]+)*' | sort -u`; a
  missing one shows in the log, and the package list grows with a ruling.

- [x] **Step 1: Failing tests** (stand-in engine logging calls): `t_each_image_runs_with_the_archive_read_only` (six
      runs, `:ro`); `t_a_must_pass_failure_fails_the_run` (`STUB_FAIL=debian:13` → 1, `debian:13@… must FAIL`);
      `t_a_tried_failure_is_reported_not_fatal` (`ubuntu:22.04` → 0, `tried FAIL`); `t_no_release_json_is_refused` (2,
      no engine call); `t_only_runs_one_image`.
- [x] **Step 2:** Run: FAIL. **Step 3:** Implement. **Step 4:** Suite green, breaks shown, `run-all.sh` counts.
- [x] **Step 5: Real run:** `scripts/package-smoke.sh` over Task 5's archive. Look at each PNG (the Read tool shows
      it): a Witty window with a shell prompt is a pass; record the GPU adapter the log names. Every must-pass image is
      expected to pass; a failure is fixed here (installer or build) or reported to the owner (the distribution)
      before going on. A tried image that fails: `gh issue create --label bug --title "The download does not start on
      <distribution>"` with the step and the log's last lines.
- [x] **Step 6:** Commit `feat(scripts): package-smoke.sh installs and opens the download in clean containers`.

## Task 7: The records and the deferred work

**Files:** Modify `docs/rules/process/releasing.md`, `docs/rules/README.md`, `docs/engineering/standards.md` §1.2,
`docs/adr/0024-bundled-asset-licences.md`. Create `docs/adr/NNNN-the-linux-download.md` (numbered at landing).

- [x] **`releasing.md`** ("Read when" gains "packaging the download"):
  - **Preview-gate rule** (spec §3): a preview (`X.Y.Z-preview.N`) may be tagged when the release gate fails; the gate
    still runs before tagging and each failed gate becomes an issue; previews make no speed or memory claims; every
    other release needs a passing gate. The gate measures its host build, not the container build people download;
    for a preview that is accepted. Owner step 8 gains "for a preview, go on".
  - **An agent may run `scripts/package.sh` and `scripts/package-smoke.sh`**: they write only under `target/` and run
    containers; never tag, upload or install here. The archive's `install.sh` runs only in a sandboxed `HOME`
    (`scripts/tests/package-install.test.sh`) or a container.
  - **"Publishing a download"**, the owner's steps (spec §10, §4.1):
    1. Set the version and land it (step 1 above). Suggested `0.1.0-preview.1`, tag `v0.1.0-preview.1`, "preview 1".
    2. On that commit, run the gate (steps 3 to 6 above); record it in `docs/releases/<version>.md`; an issue per
       failed gate; for a preview, go on.
    3. Search the US trademark register for WITTY in software; stop on a live conflicting mark.
    4. Run `scripts/package.sh`, then `scripts/package-smoke.sh` (exit 0). Add `summary.txt` and the archive's sha256
       to the release record. Move `…-debug.tar.xz` out of `target/` (`cargo clean` deletes it) and keep it; it is
       not uploaded.
    5. Tag the commit `package.sh` named, push the tag, publish a pre-release: `gh release create <tag> --verify-tag
       --prerelease --title "Witty <label>" --notes-file <notes> <archive> <archive>.sha256`. The notes name the
       distributions tried, and say containers cover no real GPU or Wayland desktop.
    6. Land the real `release.json` (`target/dist/release.json` to `site/src/data/`), `site/src/data/systems.json`
       from the smoke summary's passed images, the final screenshots, and the rewritten `install.md` and `README.md`.
    7. Once only: Pages publishes from GitHub Actions; fill in the repo's description and website.
    8. Push `main`; check the live download (the link answers, `sha256sum -c` passes on the downloaded file).
  - Under 25 KB (`wc -c`).
- [x] **`docs/rules/README.md`:** the releasing row reads "preparing a release, packaging the download, installing,
      running the windowed gates".
- [x] **Standards §1.2:** a `packaging/` line: the build image, the download's installer and README, the notices
      config, the licence texts vendored for crates that ship none.
- [x] **New ADR, "The Linux download":** Context spec §9. Decision: the archive and its layout; the pinned Ubuntu 22.04
      build (glibc 2.35, the measured need); stripped programs with separate debug files; per-user install to
      `~/.local/bin` by rename; notices by `cargo-about` with vendored texts and the fail rule; the smoke matrix.
      Alternatives: `cargo-zigbuild` against an old glibc (no container, but zig in the release path); a static musl
      build (it cannot load the system's GPU and windowing libraries); `.deb`, AppImage or Flatpak now (issues below).
      Consequences: the measured sizes and the distributions that passed.
- [x] **ADR-0024**, revised in place (`; revised <date> (#77)`, the old text quoted in `## Revisions`): "Nothing checks
      this mechanically; review does." becomes: the download's notices include each listed asset's licence, and
      `scripts/tests/notices.test.sh` fails when a font in `assets/fonts/` is not in `packaging/licenses/assets.txt`.
- [x] **Issues**, label `feature`, each citing spec §2 or §9.2; first `gh issue list --state all --search <words>`,
      and link one the site or rename plan already filed:
  - "Offer Upgrade… for every new build, not only a newer protocol": an install with the same protocol leaves the old
    server running until File › Quit and End Everything. To close before preview 2.
  - "A .deb package"; "A Flatpak" (host shells only through `flatpak-spawn --host`: needs a design); "An AppImage";
    "An AUR package": each built from `package.sh`'s programs.
  - "An arm64 Linux download": the build image and the smoke matrix for `aarch64`.
  - "Automatic updates": Witty learns of a newer release and installs it.
- [x] `scripts/check.sh` green. Commits `docs(rules): releasing a download, and the preview-gate rule` and
      `docs(adr): the Linux download` (`Refs #77`).

## Task 8: Close the plan

- [x] **Follow-ups:** do the closely related ones that need no owner ruling and take half a day or less; file the rest.
- [x] **Rebase:** `git -c rerere.enabled=false rebase main`; read what the site plan changed in `docs/rules/` and
      `docs/adr/`; renumber the ADR to the next free number. Rebuild; `scripts/check.sh` green, counts recorded.
- [x] Write "## Ledger of rulings" here with the measurements (sizes, glibc need, image and build times, notices crate
      count, smoke summary); commit `docs(plans): the packaging plan's ledger of rulings`.
- [ ] **Land:** `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] **#77:** `gh issue close 77 --comment "Landed in <sha>: scripts/package.sh generates THIRD-PARTY-NOTICES.txt
      (cargo-about, with texts vendored under packaging/licenses/ for crates that ship none) into every download, and
      fails on a crate with no text. alacritty_terminal and rio-vt are no longer linked."`
- [ ] **Retire** this plan (`docs/rules/process/specs-and-plans.md`): decisions and measurements to the new ADR; the
      `/out` layout and the `release.json` contract to `scripts/package.sh`'s header; the installer's rules to
      `packaging/install.sh`'s header. `git grep -n 2026-12-16-packaging`, de-link, delete, name the sha of its last
      version in the commit, land. Retire the spec only if the rename and site plans have landed.
- [ ] **Clean up:** remove the worktree and the `plan/packaging` branch. Report the ledger, counts, smoke summary,
      issues filed, and the owner's steps now in `releasing.md`.

## Ledger of rulings

### Checks and measurements

The rename check at `4f197c92d` found zero tracked paths with the old name and only the five allowed documents.
The baseline gate passed 303 script tests and 7,719 Rust tests with 53 ignored. The sandbox refused private socket
binds. The host run with socket access passed. No test installed in the owner's home or used a live Witty session.

The build used the Ubuntu 22.04 digest in `packaging/Containerfile`, rustup 1.29.4, the workspace channel 1.100
(rustc 1.100.1) and cargo-about 0.9.3. The corrected image took 152.682 s with the rustup layers cached.
Building and splitting the programs took 176.330 s cold and 7.338 s warm.

| Program | Before stripping, bytes | Stripped, bytes | Debug, bytes |
|---|---:|---:|---:|
| witty | 253354432 | 26149792 | 226441080 |
| witty-server | 64127680 | 7388912 | 56514400 |
| witty-tray | 44069152 | 3866608 | 40087456 |
| witty-keeper | 17361456 | 1121016 | 16207504 |

Each debug file matched its program's GNU build ID. The highest glibc symbol required was 2.35.
The programs needed libgcc_s and libc, and the client also needed libm. The home-path scan found no matches.
Two runs at the same clean commit took 99.526 and 99.979 s. All four outputs matched byte for byte.

| Verification download at workspace version 0.1.0 | Bytes |
|---|---:|
| Main archive | 9258992 |
| Checksum | 98 |
| Debug archive | 40146408 |
| release.json | 211 |

The archive SHA-256 was `95d28e272d5ceac912aac49c01e212c530d2e6e25dc03b491654c6e7b978e64d`.
Both checksum checks passed. The 266989-byte notices file included all 247 reported crate versions and both
Inter fonts. The site's release validator accepted the six fields.

All six Podman containers passed. Each screenshot showed a Witty window with a shell prompt on Xvfb.
In the order below llvmpipe used LLVM 20.1.2, 22.1.2, 19.1.7, 23.1.6, 15.0.7 and 15.0.6.
Physical GPUs and Wayland desktops were outside this check. Docker had stand-in tests only.

```
ubuntu:24.04@sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a must PASS done
ubuntu:26.04@sha256:59ece4bf6b7ecc5850550e13c2703fd252715fa4b0108bddb402651f68274c4c must PASS done
debian:13@sha256:1c2fd3096624441883bc13fd646c376664b3ee8a990fde0f6246e567349512e9 must PASS done
fedora:45@sha256:53d138f25f6738257c78553d51369b662efc0e0eb1cd1556a2fe0ad5a115be88 must PASS done
ubuntu:22.04@sha256:9040fa528ca1bf83869d9572c53fa2047335e980ac5606774b369d3363d97591 tried PASS done
debian:12@sha256:1d04200c2ece1d4d75a2a6f8e11ebce7d86a2ae28b34bb2c9cbb3ee9f4953e75 tried PASS done
```

### Decisions and costs

- Bind sources can be absolute paths under the host home. The container uses its own HOME and both program
  and debug files are checked. A test with a separate HOME detects environment leaks independently of the mounts.
- Test an injected fourth-copy failure as well as mode 000. The mode check stops before the first copy. Only the
  injection checks cleanup of partial copies.
- Commit the archive step before measuring it because a dirty checkout is refused. Corrections need another commit.
- Use awk for the single bin name in the image and Python 3.11 or newer on the host. A change to the shape of
  shipped bin declarations needs another parser check.
- Give synthetic app reports a matching vendoring manifest and a matching font fixture. The real manifests
  are covered separately so stale entries remain errors.
- Include Hack and the emoji icon attribution as well as the OFL and Ubuntu Font Licence. The crate embeds
  both fonts. The extra text costs a few kilobytes.
- Enable cargo-about's cli feature and check its version in the image. Without it installation returned success
  with no executable. Check the feature again when changing the pin.
- Drop the removed ClearlyDefined option and fetch the lockfile before offline generation. Metadata requires
  packages outside a release build. This increases cold-cache downloads.
- Compare per-app trees. Workspace feature unification counted 244 versions. The four separate normal trees
  excluding procedural macros contained 228. Keeping the other 19 macro-related entries lengthens the notices.
- Scan crate roots to avoid treating an icon licence as the epaint_default_fonts crate licence. Use checksums for
  four missed texts and three nested cases. Review nested texts again on dependency changes. The 13 vendored
  crate versions use ten files checked byte for byte against their upstream commits.
- When another witty resolves and ~/.local/bin is absent, name the program the shell runs. The general missing
  PATH warning would misleadingly say the shell cannot find witty.
- Preserve previous outputs with hard links until publication completes. This requires hard links on one
  filesystem and recovers from a failed move. Concurrent publishing and a machine crash are outside that guarantee.
- Have the test user write the PNG privately, then copy it out with the mount owner's identity. The extra copy
  keeps directory permissions intact under rootless Podman.
- Rebase before writing the records and again before closing. The site took ADR-0061 and added its rules row.
  Keep the preview design while the site's release task is held in #715. The site plan's reference is plain text.
- Track the upgrade change under #718 and other package formats, arm64 and updates under #719–724.
  Two intermittent UI allocation failures occurred during checks. The settings case has a fix in #704.
  The tab-bar case passed on rerun and is tracked in #717.
- The checkout uninstaller shares and removes the desktop entry and icons. Prefer putting ~/.local/bin first
  on PATH and explain the extra install step after a checkout uninstall (#725). This adds a sentence but
  prevents an upgrade from leaving no launcher. Check only the effective user's server to avoid suggesting
  that another user's terminals need attention.
- The crate scan omitted the Unicode data licence inside regex-syntax (#726). Include that exact text
  separately, tied to its crate version. Dependency updates must review supplemental notices too.
  #727 tracks the separate review of Plasma protocol XML licence labels before publication. The Rust crate
  declares MIT. Some protocol definitions from which bindings are generated carry different labels.

### Final verification

After integrating the site and server changes from main, the final review fixes at `63fc0e1b7` passed
387 script tests and 7,731 Rust tests, with zero failures and 53 ignored. All four cargo-deny checks passed.
The cached build took 73.537 s, with glibc 2.35 and no home-path matches. The download was 9,282,876 bytes,
the debug archive 40,217,412 bytes, the checksum 98 bytes and the JSON 211 bytes. The download SHA-256 was
`78f3149c3f6c692781f6c1335af26001e686264898e6d6b36604ec9abb02c597`.
The site's validator accepted it. The 269,859-byte notices file covered 247 crate versions, including
the original 2,847-byte Unicode notice exactly once. All 68 focused packaging tests passed.
One smoke run stopped during the Debian 12 screenshot. The full rerun took 160.747 s and passed on
the six digests above with the same adapters. All six screenshots showed a Witty window with a shell prompt.
