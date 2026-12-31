# Witty

Witty is an agent-aware terminal emulator written in Rust. A background server owns the terminals, so they keep
running when a window closes. Client windows attach to it, and Witty knows which agents (Claude Code, for example)
run in which terminal and what each one needs from you. Tabs are grouped into workspaces, and each window shows one;
an Overview and a tray icon show every terminal's status.

**Status.** Pre-release. The current build is a release candidate its author uses daily on Linux. There is no tagged
release and no package: install from a checkout. Windows and macOS are planned, in that order.

## Install

From a checkout, run `scripts/install.sh`, then start `witty`. [Installing Witty](docs/user/install.md) covers
upgrading, uninstalling and what a running server does with a new build.

To install you need a Linux desktop session (Wayland or X11, with a working Vulkan or OpenGL driver) and
[rustup](https://rustup.rs): `rust-toolchain.toml` pins the toolchain, and `cargo install` needs a C linker (`cc`).
The windowing libraries load at run time, so no development packages are needed to build the installed binaries.
`scripts/install.sh` looks for a running server with `pgrep` (Debian's `procps`).
The tray icon needs a D-Bus session bus, and [Git tabs](docs/user/workspaces.md#git-tabs) need Git 2.45 or newer.

## Contribute

Start with the [core rules](docs/rules/core.md) and [task index](docs/rules/README.md). In the shared checkout,
run `scripts/new-worktree.sh <name>` before editing and work in the directory it prints. Follow the
[GUI check instructions](docs/rules/process/gui-checks.md) to keep test builds away from live terminals.
[`AGENTS.md`](AGENTS.md) points coding assistants to the same guidance.

`scripts/check.sh` is the code quality gate. Besides the above, it needs:

- to build and lint: `cargo-deny`, `pkg-config`, `python3`, libclang and the PipeWire and SPA development files
  (`libpipewire-0.3`, `libspa-0.2`; `tools/witty-latency-probe` links them);
- to run the tests: Git 2.45 or newer, `zsh`, fish 4 or newer, `xz`, `file`, `ssh-keygen`, `gio` (or `trash-put`), and
  the libxkbcommon and libwayland-client libraries.

On Debian 13, that is `cargo install --locked cargo-deny` and:

```
sudo apt install git curl gcc libc6-dev pkg-config python3 libclang-dev libpipewire-0.3-dev libspa-0.2-dev \
  procps zsh fish xz-utils file openssh-client libglib2.0-bin libxkbcommon0 libwayland-client0
```

Ubuntu 24.04 builds and installs Witty, but its Git 2.43 and fish 3.7 are too old for the tests.

## Where to look

- [User guides](docs/user/README.md): workspaces, keyboard, settings, notifications and the tray, agents.
- [Engineering standards](docs/engineering/standards.md) and [decision records](docs/adr/).

Report bugs as [GitHub issues](https://github.com/ben-page/witty/issues), and vulnerabilities privately
([security](SECURITY.md)).

Licensed under either of [Apache-2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.
