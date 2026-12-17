# 0013. Wayland latency probe as the latency gate

- Status: Accepted (2026-12-06, after the owner's first live gate run passed); superseded in part by 0017 (gate cadence); revised 2026-12-14 (#7, #10)
- Date: 2026-12-05
- Deciders: owner, Claude session

## Context
Spec §6 requires keystroke-to-screen latency on par with Alacritty, within about one frame. ADR-0009 left toolkit confirmation for latency pending a Typometer session, and ADR-0002's status says latency confirmation is pending (see ADR-0009). Typometer doesn't work on KDE Plasma Wayland: its injected keys never reached the target, even after the permission prompt was approved. We need a repeatable measurement that can also act as a gate. Design: `docs/superpowers/specs/2026-12-05-latency-probe-design.md`.

## Decision
Build our own probe, `tools/witty-latency-probe` (binary `latency-probe`), and use it as the latency gate.
- **Input:** a virtual keyboard through `/dev/uinput` types `.` and Backspace.
- **Observation:** the xdg-desktop-portal ScreenCast plus PipeWire, with frames timestamped on arrival.
- **Calibration:** before sampling, typing `.` must change a region that is stable across repeats, small (under 5% of the screen) and quiet otherwise. If not, the probe reports which check failed. If the target reacted to every key (the region was only unstable or too large), it retries, up to 3 attempts per block; if a key showed no change, it stops typing at once.
- **Safety while sampling:** the probe checks that the target is still running before every key, and stops after 5 timeouts in a row, so keys don't go to another window.
- **Sampling:** random gaps of 50–150 ms, so samples decorrelate from vsync. Terminals are compared in interleaved A/B blocks, each launched fresh and recalibrated. Timeouts are counted and reported, never dropped.
- **Gate:** `scripts/perf-latency.sh` runs `compare alacritty "$LATENCY_TARGET" --gate` (default target: the spike; a command as `cmd:<command>`). It fails if p50(B) − p50(Alacritty) exceeds one frame at the display refresh rate, with medians that rank timeouts as the slowest samples. It also fails if more than 5% of either terminal's samples time out, if the capture dropped more than 5% of either terminal's sample count in frames, counted from just before each key is typed until the wait for its change ends (each such frame can delay a sample by a frame; one dropped in the gap between keys delays nothing, because the queue is emptied before the next key), or if either result is implausible (spec validation): a median outside (0, 3 frames], or a spread (p95 − min) under half a frame. It prints every reason. An `#[ignore]` test (`live_gate_spike_vs_alacritty`) wraps the same check for the spike, and `live_alacritty_is_plausible` checks Alacritty alone.

## Alternatives considered
- **Phone slow-motion video:** true end-to-end, but manual. Rejected by the owner.
- **Typometer under X11/XWayland:** measures the X11 path, not the Wayland path the owner uses, and failed on Plasma Wayland.
- **Hardware light sensor:** overkill for now.
- **Keyspeed (GNOME):** measures event delivery to its own window, not a terminal's rendering.

## Consequences
- The portal asks for approval once per machine; a restore token is then stored in `$XDG_STATE_HOME/latency-probe/`.
- The probe measures key injection to a composited frame received. It excludes display scan-out and pixel response. These are the same for every terminal, so comparisons are fair, but absolute numbers are not end-to-end.
- The gate is opt-in and not in CI, since it needs a graphical session and types into real windows.
- Linux and Wayland only for now; only KWin has been tested.
- Known limit: a change that happens only in step with typing can't be told apart from the typed text.
- Plans touching `render`, `ui`, `server`, `protocol`, `term` or `pty` must pass the gate before merge (standards §3). The gate only means something for v1 plans once `apps/client` exists and the probe has a preset for it; that preset must then be B (`LATENCY_TARGET`). Until then it gates the v0 spike.
- The refresh rate defaults to the capture's negotiated rate, which the probe prints; `--refresh-hz` (`REFRESH_HZ` in the scripts) overrides it, and the probe warns when the two differ by more than 5%. With no flag and no negotiated rate, the probe stops and asks for the flag.
- First run (2026-12-06, 120 Hz): the spike's p50 was 11.1 ms against Alacritty's 7.9 ms (Δp50 +3.2 ms, under one frame of 8.3 ms), so the gate passed. ADR-0002 and ADR-0009 were flipped to Accepted for latency; numbers are in the results doc.

## Revisions

- 2026-12-14 (#7): the gate counts the frames dropped while a key's change is awaited, and a command target is `cmd:<command>`. Replaced, in Decision, the "Gate" bullet:
  > **Gate:** `scripts/perf-latency.sh` runs `compare alacritty "$LATENCY_TARGET" --gate` (default target: the spike). It fails if p50(B) − p50(Alacritty) exceeds one frame at the display refresh rate (`REFRESH_HZ`), with medians that rank timeouts as the slowest samples. It also fails if more than 5% of either terminal's samples time out, or if either result is implausible (spec validation): a median outside (0, 3 frames], or a spread (p95 − min) under half a frame. It prints every reason. An `#[ignore]` test (`live_gate_spike_vs_alacritty`) wraps the same check for the spike, and `live_alacritty_is_plausible` checks Alacritty alone.

  Why: a frame dropped while a key's change is awaited can be the one that showed it, so the sample reads slower than the terminal is. Drops between keys are not counted: the probe reads no frames in the gap, so any busy screen fills the queue there, and those frames are discarded before the next key.
- 2026-12-14 (#10): the refresh rate defaults to the negotiated rate. Replaced, in Consequences:
  > The refresh rate is given by hand (default 60 Hz, lenient on faster monitors). The probe prints the capture's negotiated rate and warns when they differ by more than 5%.

  Why: the 60 Hz default made the gate lenient on a faster monitor, and the negotiated rate is the one the capture runs at.
