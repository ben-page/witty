# Installing Jetty

From a checkout, run:

```
scripts/install.sh
```

It installs `jetty`, `jetty-server`, `jetty-tray` and `jetty-keeper` with `cargo install --locked` (into
`~/.cargo/bin`), then the desktop entry and icons under `~/.local/share` (no root). Run it again after pulling to
upgrade.

- **A running server keeps its old build.** The script names it if one is running; open a window of the new build to
  move to it.
- **A new window meets an older server.** If the running server is too old to show the new window, the window says so
  and offers **Upgrade…** on Linux, when the old server can hand its terminals over (every program keeps running and
  every window reopens as the new build), else **Restart Now…**, which asks first and then restarts the server (every
  terminal ends; the workspaces come back with fresh shells). **Later** closes this window; the old server and your
  other windows keep working. See [Upgrading to a new build](workspaces.md#upgrading-to-a-new-build).
- **An old window meets a newer server.** The window says it is older than the server. Close it and start Jetty
  again.
- **The tray helper must sit next to the server.** The server starts `jetty-tray` from its own directory when a window
  with a workspace attaches and no helper is running, and starts it again when it ends unsuccessfully (at most 3
  launches in 10 minutes). With no `jetty-tray` there, there is no tray icon and no desktop notifications.
- **`scripts/install.sh --uninstall`** removes the four binaries, the desktop entry and the icons. Your settings and
  sessions stay.
