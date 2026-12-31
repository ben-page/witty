#!/usr/bin/env bash
# Pre-commit gate: fmt, script tests, clippy (the workspace, then each shipped app alone), Windows and macOS checks,
# docs (the workspace, then each library crate alone), tests, cargo-deny, Wayland protocol notices. Runs from the repo root. Every cargo command that resolves dependencies runs `--locked`, so
# a stale Cargo.lock fails here.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
# shellcheck source=scripts/install.sh
source scripts/install.sh   # defines apps(): the one list of what ships
cargo fmt --check
bash scripts/tests/run-all.sh
cargo clippy --locked --workspace --all-targets -- -D warnings
# One build per app, as `cargo install` builds it: features unify across a workspace build, so only this lints the
# code behind a feature that only tests and tools turn on (`testing`, `conformance`).
while read -r _ pkg; do
  cargo clippy --locked -p "$pkg" -- -D warnings
done < <(apps)
# Only the server links the PTY library (`witty-platform` feature `pty`); a workspace build cannot show it.
linked=0
while read -r name pkg; do
  [ "$name" = server ] && continue
  tree="$(cargo tree --locked -p "$pkg" -e normal)"
  if grep -q 'portable-pty' <<<"$tree"; then
    echo "check: $pkg links portable-pty; only the server may (witty-platform feature pty)" >&2
    linked=1
  fi
done < <(apps)
[ "$linked" -eq 0 ] || exit 1
# Windows and macOS builds of the crates that build there (ADR-0038), linted with warnings denied: OS code stays in
# `witty-platform`'s `src/unix/` and its desktop modules, so an OS-only call in a shared file fails here, not at the
# start of a port. macOS adds the crates whose Unix calls it has; the rest need Linux-only names (`ProcFs`,
# `ProcessHandle`, the pty waker's eventfd). Off Linux the latency probe builds only its stub; listing it keeps the stub
# and its `cfg`-gated dependency table compiling.
portable=(-p witty-platform -p witty-core -p witty-protocol -p witty-vt -p witty-term -p witty-dbus
  -p witty-latency-probe)
cargo clippy --locked --target x86_64-pc-windows-gnu "${portable[@]}" --features witty-platform/window-session \
  -- -D warnings
cargo clippy --locked --target aarch64-apple-darwin "${portable[@]}" -p witty-config -p witty-persist -p witty-preview \
  -p witty-render -p witty-tray --features witty-platform/window-session -- -D warnings
# The public docs, as a reader sees them (no `--document-private-items`: only that build lacks the private-link lint).
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps
# Each library crate alone, with only the features it and its dependencies turn on: features unify across the
# workspace build, so only this finds a link to an item behind a feature the crate does not enable (#612).
for dir in crates/*/; do
  RUSTDOCFLAGS="-D warnings" cargo doc --locked -p "$(basename "$dir")" --no-deps
done
cargo test --locked --workspace
cargo deny --locked check
# cargo-deny reads the licence a crate declares, not the labels in the protocol files it generates code from.
python3 -I scripts/protocol-notices.py
