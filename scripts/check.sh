#!/usr/bin/env bash
# Pre-commit gate: fmt, script tests, clippy (the workspace, then each shipped app alone), a Windows check, tests,
# cargo-deny. Runs from the repo root. Every cargo command that resolves dependencies runs `--locked`, so a stale
# Cargo.lock fails here.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
# shellcheck source=scripts/install.sh
source scripts/install.sh   # defines apps(): the one list of what ships
cargo fmt --check
bash scripts/tests/run-all.sh
cargo clippy --locked --workspace --all-targets -- -D warnings
# One build per app, as `cargo install` builds it: features unify across a workspace build, so only this lints the
# code behind a feature the shipped binary leaves off (`jetty-core/conformance`, `jetty-dbus/testing`).
while read -r _ pkg; do
  cargo clippy --locked -p "$pkg" -- -D warnings
done < <(apps)
# The client and the tray never link the PTY library (`jetty-platform` feature `pty`); a workspace build cannot show it.
linked=0
while read -r name pkg; do
  [ "$name" = server ] && continue
  tree="$(cargo tree --locked -p "$pkg" -e normal)"
  if grep -q 'portable-pty' <<<"$tree"; then
    echo "check: $pkg links portable-pty; only the server may (jetty-platform feature pty)" >&2
    linked=1
  fi
done < <(apps)
[ "$linked" -eq 0 ] || exit 1
# A Windows build of `jetty-platform` and the pure crates (ADR-0038): Unix code stays in `jetty-platform`'s `src/unix/`
# and its desktop modules, so a Unix-only call in a shared file fails here, not at the start of a port.
cargo check --locked --target x86_64-pc-windows-gnu -p jetty-platform -p jetty-core -p jetty-protocol -p jetty-vt \
  -p jetty-term -p jetty-dbus --features jetty-platform/window-session
cargo test --locked --workspace
cargo deny --locked check
