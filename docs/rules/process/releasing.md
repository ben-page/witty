# Releasing

Read when: preparing a release, packaging the download, installing, or running the windowed gates.

## The windowed gates

- **What each gate measures and its bar: the product spec §6.** `release-gate.sh`'s summary thresholds must match
  it; a change to a bar changes both in one commit.
- **The owner runs `scripts/release-gate.sh`; an agent never starts it.** It opens windows and types into them. Its
  header is the reference for refusals, outcomes, exit codes and the run folder.
- **The owner runs `scripts/install.sh` and `scripts/install-desktop.sh`; an agent never does.** Why: they replace the
  owner's installed Witty. `scripts/tests/install.test.sh` and `install-desktop.test.sh` run them in a sandbox.
- **An agent may prepare (`build_release_apps` in `scripts/bench-common.sh`: `cargo build --release --locked -p <app>`
  for each app alone) and record the results.** Why: one build of several packages unifies features and links other
  binaries than the gate runs.
- **A gate run records every variable the gate scripts read from the caller, and refuses test seams outside a test
  run; it does not record variables the measured binaries read, such as `WITTY_LOG` (#273).** `env.txt` and the
  summary's first line name the knobs set (`CASES=scrolling` shows); the header lists the seams.
- **A release is a commit on `main`.** The script runs on any clean commit, so the owner can also bisect a regression
  by running it from a worktree of an older commit that contains `scripts/release-gate.sh`; it measures the checkout it
  lives in. Commits before it need the individual gate scripts.
- **Run the release gate before tagging every release.** Only a preview (`X.Y.Z-preview.N`) may be tagged after a
  failed gate (exit 1). Every other release needs a pass. The gate measures its own host build. We accept the
  difference from the container build people download for previews. Make no speed or memory claims for previews.

## Owner steps

1. Bump the version first: set `[workspace.package] version` and the internal `[workspace.dependencies]` entries'
   `version` in the root `Cargo.toml` (every member inherits it), run `cargo update --workspace` to refresh
   `Cargo.lock`, and land it. The locked gate fails a bump that forgot the lockfile.
2. Choose the commit on `main` and the version to tag it with. The tree is clean.
3. Run `scripts/check-ignored.sh` (the GPU, D-Bus, X11 raise, Wayland raise and system font tests the gate skips); a red set blocks
   the release.
4. Run `scripts/bench-setup.sh` once (again after a pin in `scripts/bench-common.sh` changes): the gate refuses
   reference tools that are missing or off the pins; the vtebench pin is its commit only, so a checkout with local
   edits passes (#272).
5. Stop other work, including other agent sessions' builds; set the governor to `performance`; unlock the screen. The
   script holds a screen-lock inhibitor; if neither `kde-inhibit` nor `systemd-inhibit` exists, turn off automatic
   screen locking and blanking for the run. Approve the latency probe's screen-share dialog once beforehand with a
   separate `LATENCY_TARGET=witty REFRESH_HZ=<Hz> scripts/perf-latency.sh` run, so it doesn't appear mid-run.
6. Run `REFRESH_HZ=<monitor Hz> scripts/release-gate.sh` and keep hands off until it finishes.
7. On a pass (exit 0), keep the results for the release record and go on.
8. On a failure (exit 1), file an issue for each failed gate with the numbers from the summary. Stop for an ordinary
   release, but for a preview, go on.
9. Anything else (refused, preflight refused, build failed, a gate reported an unfit environment, cancelled): fix what
   stderr or the summary names and rerun; don't tag. The script header lists the exit codes.
10. In every case, restore the governor.

After a pass or an allowed preview failure, continue with [publishing step 3](#publishing-a-download)
for a download. For a release without one, record the results, tag the chosen commit and push the tag.

## Packaging the download

- **An agent may run `scripts/package.sh` and `scripts/package-smoke.sh`.** They write only under `target/` and run
  containers. They never tag, upload or install on the host. Only the owner tags, pushes and publishes a release.
- **Run the archive's `install.sh` only in a sandboxed `HOME` (`scripts/tests/package-install.test.sh`) or a
  container** when testing it.
- **Check for nested licences when updating dependencies.** `cargo-about` scans crate roots. Include nested texts
  explicitly in `packaging/about.toml` or vendor them under `packaging/licenses/` (ADR-0062). The apps share one
  config but have different dependency graphs. Expect `config found for a crate not present in the graph` when a
  clarification applies only to another app.
- **After updating a Wayland binding crate, run `python3 -I scripts/protocol-notices.py --write` and update its rows in
  `packaging/licenses/supplemental.txt`.** Read the diff for a new licence label (ADR-0062). Enforced by:
  `scripts/check.sh`.

## GitHub release pipeline

- **Release-candidate builds run automatically on code or packaging pushes to `main` (and on `workflow_dispatch`) via
  `.github/workflows/build.yml`.** It runs `scripts/package.sh` and `scripts/package-smoke.sh`, uploads `smoke-results`
  (logs and screenshots) and, only on a pass, stages `release-package` (`<archive>`, `<archive>.sha256`, `release.json`,
  `build.json`, `smoke-summary.txt`). Never upload `*-debug.tar.xz` as a workflow artifact: artifacts on a public repo
  are downloadable by signed-in users. Enforced by: `scripts/tests/release-workflows.test.sh` and
  `scripts/tests/ci-release.test.sh`.
- **Promote a passing build to a Draft GitHub Release manually via `.github/workflows/release.yml` (`workflow_dispatch`).**
  Leave `build_run_id` blank to promote the latest passing `Build` run on `main`, or pass a specific `Build` run ID.
  The workflow verifies the run's workflow path, `main` branch, passing conclusion, commit SHA, archive checksum and
  absence of an existing tag or release, then creates a Draft GitHub Release targeting that exact commit (auto-marking
  versions with `-` as pre-release unless overridden) with `<archive>` and `<archive>.sha256` attached. Inspect the
  `smoke-results` PNGs on the Build run and review the draft notes before clicking **Publish release** in GitHub; the
  tag is created only on publish.
- **Pin every GitHub Action to a full commit SHA and keep `build.yml` read-only.** Enforced by:
  `scripts/tests/release-workflows.test.sh`.

## Publishing a download

The owner publishes the preview in this order.

1. Set the version and land it as in owner step 1. Suggested version `0.1.0-preview.1` gives tag
   `v0.1.0-preview.1` and label “preview 1”.
2. On that clean commit, run owner steps 3 to 6 and follow steps 7 to 10 for the outcome. Keep the gate results in the
   run folder under `target/` for `docs/releases/<version>.md`. Leave the checkout clean until packaging finishes.
3. Search the US trademark register for WITTY in software. Stop on a live conflicting mark.
4. Run `scripts/package.sh`, then `scripts/package-smoke.sh`. Require exit 0 from both. Inspect the PNGs under
   `target/dist/smoke/` for a shell prompt in Witty. Ubuntu 24.04 and 26.04, Debian 13 and current Fedora must pass.
   File an issue for any failed trial on Ubuntu 22.04 or Debian 12 and omit it from the site. Add
   `target/dist/smoke/summary.txt` and the archive's SHA-256 to the [release record](#the-release-record).
   Move `target/dist/…-debug.tar.xz` out of `target/` before `cargo clean` deletes it. Keep it privately for crash
   reports. Never upload it.
5. Check that the commit printed by `scripts/package.sh` matches the gate's commit. Tag that exact commit and push
   the tag. Name the distributions tried in the notes and say that the containers cover no real GPU or Wayland
   desktop. Publish the pre-release with the archive and checksum from `target/dist/`.

   ```sh
   gh release create <tag> --verify-tag --prerelease --title "Witty <label>" --notes-file <notes> <archive> <archive>.sha256
   ```

6. Copy `target/dist/release.json` to `site/src/data/`. Replace the placeholder in `site/src/data/systems.json`
   with a `passed` list naming only distributions that passed in the smoke summary. Land both files together
   with the final screenshots from the release binaries and the rewritten `docs/user/install.md` and root
   `README.md` ([site rules](site.md), #715).
7. Once only, set GitHub Pages to publish from GitHub Actions and fill in the repository description and website.
8. Push `main`. Check that the live download link answers. Download the archive and checksum from the live page
   and run `sha256sum -c <archive>.sha256` in their folder.

## The release record

- **Write `docs/releases/<version>.md` with the gate's `summary.txt` and `env.txt`.**
  For a download, include the smoke summary and checksum from publishing step 4. Land the record separately with
  `scripts/land.sh` (docs-only, so the code gate is skipped).
- **Record the release's `PROTO_VERSION` in `crates/witty-protocol/src/lib.rs`'s version list (ADR-0029).** Why: from
  v1.1 each client also speaks the previous release's version, so the next release must know which one that is. Bound:
  `lib.rs` is not docs-only, so `scripts/land.sh` runs the code gate on the change that records it.
