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
The tray icon needs a D-Bus session bus.

## Contribute

`scripts/check.sh` is the gate every change passes. It needs, besides the above, `cargo-deny`, `pkg-config`, `python3`
(the script tests run it), libclang and the PipeWire and SPA development files (`libpipewire-0.3`, `libspa-0.2`;
`tools/witty-latency-probe` links them).

## Where to look

- [User guides](docs/user/README.md): workspaces, keyboard, settings, notifications and the tray, agents.
- [Engineering standards](docs/engineering/standards.md) and [decision records](docs/adr/).
- [Rules index](docs/rules/README.md): how work, branches and landing are done here.
  [`CLAUDE.md`](CLAUDE.md) is for agent sessions.

Report bugs as [GitHub issues](https://github.com/ben-page/witty/issues), and vulnerabilities privately
([security](SECURITY.md)).

Licensed under either of [Apache-2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.
