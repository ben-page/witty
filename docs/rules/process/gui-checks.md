# Checking a branch build on Linux

**Keep the test build separate from live terminals.** Starting a client on the default socket can attach it to
the user's running server. Closing the window leaves that server and its terminals running.

## Manual checks

For a check on the real desktop, give the owner the steps and expected result. Build the worktree's binaries
side by side. From the worktree root with Cargo's default target directory, preview the launch with

```sh
cargo build --locked --bin witty --bin witty-server --bin witty-keeper --bin witty-tray
scripts/gui-check-raise.sh --dry-run
```

The owner can run [`scripts/gui-check-raise.sh`](../../../scripts/gui-check-raise.sh) without `--dry-run` for
the actual check. Use `--bin-dir DIR` for a different build directory. The script prints the sandbox and log
paths. Enter stops the sandbox. It shares the desktop session bus for tray and notification checks.

## Screenshots and automated input

- **Use the worktree's binaries and a fresh, short, absolute sandbox path per run.** Give the run its own
  `XDG_RUNTIME_DIR` (mode 0700), `XDG_STATE_HOME` and `XDG_CONFIG_HOME`. A menu action can save settings.
  For automated checks also isolate `HOME` and the session bus. Start with a clean environment as in the
  [X11 test harness](../../../apps/client/tests/x11/mod.rs).
- **Resolve a relative `WAYLAND_DISPLAY` against the original runtime directory before changing `XDG_RUNTIME_DIR`.**
  If `--screenshot FILE MS` stalls on Wayland, use X11 with `WAYLAND_DISPLAY` unset.
- **Send synthetic input only to a private display.** Use Xvfb on a free display for XTEST and point both the
  client and input driver at it. Without a window manager, focus the mapped Witty window first. The manual
  launcher's `--x11` option uses the real desktop and is unsafe for injected input.
- **Check the window log and `$XDG_STATE_HOME/witty/server.log` with `WITTY_LOG=debug`.** Ask the owner to
  verify interactions that depend on real pointer drags or desktop timing.
- **Stop only the processes you launched.** Verify the exact sandbox `XDG_RUNTIME_DIR` in
  `/proc/<pid>/environ` before signalling a process. Never stop Witty by process name.

See [releasing](releasing.md) for the owner-run installation and windowed performance gates.
