# 0010. Project name: Witty

- Status: Accepted; revised 2026-12-09 (#605); revised 2026-12-16
- Date: 2026-12-05
- Deciders: owner

## Context
The project needed a name before production crates, binaries and on-disk paths existed (standards §8). The owner wanted a name that suggests a terminal (like Ghostty and Kitty, which end in "tty", or Konsole).

## Decision
The project is named **Witty**.
- It ends in "tty", as Ghostty and Kitty do.
- The owner chose it.

The name is used as follows:
- crate prefix `witty-` (for example `witty-core`, `witty-server`);
- client binary `witty`, server binary `witty-server`, and the helpers `witty-tray` and `witty-keeper`;
- app id `witty`, giving `$XDG_CONFIG_HOME/witty/`, `$XDG_STATE_HOME/witty/` and `$XDG_RUNTIME_DIR/witty/`;
- UI text "Witty"; window title `"<workspace name> | Witty"`, or "Witty" while the window shows no workspace (taskbar previews tell windows apart by it).

It is written "Witty" in text and `witty` in code, never "WiTTY".

## Alternatives considered
Vigil, Ostra, Quince, Orchard, Pult and others (see the conversation of 2026-12-05). "roost", "atrium" and "mezzanine" were excluded because competing agent terminals already use them.

## Consequences
- **Known namesakes:** two small terminal projects share the name, syssecfsu/witty (a browser terminal for teaching) and milesxu/witty. The owner accepted that.
- `witty` on crates.io is an unrelated crate; Witty publishes no crates.
- The owner searches the US trademark register before a release is tagged.

## Revisions

- 2026-12-09 (recorded for #605). Decision replaced the title rule so Plasma's taskbar previews
  could distinguish windows by workspace. The previous rule read

  > - window title and UI text "Jetty".
- 2026-12-16 (`docs/superpowers/specs/2026-12-15-preview-1-design.md` §4): the product is renamed from Jetty to Witty. Replaced the title line:
  > # 0010. Project name: Jetty

  Replaced, in Decision:
  > ## Decision
  > The project is named **Jetty**.
  > - A jetty is a pier where boats tie up: agents dock here while they work.
  > - "Jet" suggests speed.
  > - It ends in "tty".
  >
  > The name is used as follows:
  > - crate prefix `jetty-` (for example `jetty-core`, `jetty-server`);
  > - client binary `jetty`, server binary `jetty-server`;
  > - app id `jetty`, giving `$XDG_CONFIG_HOME/jetty/`, `$XDG_STATE_HOME/jetty/` and `$XDG_RUNTIME_DIR/jetty/`;
  > - UI text "Jetty"; window title `"<workspace name> | Jetty"`, or "Jetty" while the window shows no workspace (taskbar previews tell windows apart by it).

  Replaced, in Consequences:
  > ## Consequences
  > - **Known namesake:** Eclipse Jetty, a Java web server (Eclipse Foundation). Searches for "jetty" will be shared with it, and some distributions ship `jetty` packages. A trademark check was **deferred by the owner until release.**
  > - Revisit this name before any public release.

  Why: JETTY is a US registered trademark of the Eclipse Foundation for development software (registration 3654634), and Eclipse's trademark policy forbids a project name inside another product's name.
