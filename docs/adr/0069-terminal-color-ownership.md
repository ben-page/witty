# 0069. Let the server own each terminal’s effective colors

- Status: Accepted
- Date: 2026-12-21
- Decider: owner

## Context

One program can be visible in two windows and keep running after both disconnect.
A query for the current background or a subscription to changes in the color scheme
needs one answer. Desktop services belong to the window process under ADR-0021.

## Decision

A profile may specify two named schemes in light, dark order. With no pair or no desktop
preference, the terminal uses the configured colors. When a pair exists on Linux, the window
watches the [XDG Settings portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Settings.html)
on a worker. A focused window reports the preference to the server. Reports from windows
without focus have no effect. The last accepted preference still applies while detached.

The server selects the base colors by profile name on launch and on settings or preference
changes. Each terminal retains its own program overrides until reset. Its reader applies the
latest pending base colors between batches and uses the ordinary response queue for mode
2031 notifications. Repeating the effective light or dark setting produces no notification.
Clients draw from the terminal update, so a second view can show the same program without
sending it a second answer.

## Consequences

A portal change while no window has focus waits for focus to return. When an appearance
signal is lost, the watcher reads the setting again within its 30 second polling interval.
A server without a connected window can start without a session bus. If the named profile
disappears, its existing terminals fall back to the configured scheme.
