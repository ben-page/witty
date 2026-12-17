# Wave 6 · Performance implementation plan

**Scope** — 36 issues on the [initiative](../specs/2026-12-17-waves-4-6-design.md) snapshot.
Read its execution and review rules before starting a batch. This plan groups work by dependency.
Review each batch separately. Split independent changes into their own worktrees.

Begin after Wave 5's exit review. Preserve one shared overnight campaign for the three deferred
release-gate parts. Do the tooling and environment checks first. A workload is a measurement request
until its evidence justifies a change. The owner controls the timing of the live session.

## Preflight

- [ ] Check the preceding handoff, current main and open issues including comments. Reconcile renamed
      paths and already completed parts. Pre-rename issue text follows the [tracker rule](../../rules/process/tracker.md).
- [ ] Confirm the active batch and any owner decisions. Record the baseline, files, existing tests,
      adversarial cases and exclusions in the batch ledger. Use the initiative's worktree and review procedure.

## Baseline

### Measurement readiness

[#404](https://github.com/ben-page/witty/issues/404), [#3](https://github.com/ben-page/witty/issues/3),
[#5](https://github.com/ben-page/witty/issues/5), [#7](https://github.com/ben-page/witty/issues/7),
[#11](https://github.com/ben-page/witty/issues/11), [#51](https://github.com/ben-page/witty/issues/51),
[#138](https://github.com/ben-page/witty/issues/138), [#139](https://github.com/ben-page/witty/issues/139),
[#482](https://github.com/ben-page/witty/issues/482), [#653](https://github.com/ben-page/witty/issues/653)

- [ ] Confirm prerequisites and live probe coverage. Run one quiet overnight campaign with #404 including the
      outstanding release gate, refresh rate and retained raw reports. Include the router-lock latency cases.
      Check control variability before comparing fixes.

Read the current release rules and all #404 comments. Start with the recorded hardware, refresh rate,
session and live permissions. Set `REFRESH_HZ` to the measured display rate in Hz and run
`REFRESH_HZ="${REFRESH_HZ:?set the display rate}" scripts/perf-overnight.sh --dry-run`. Validate
the pinned tools, probe setup, D-Bus daemon and clean tree. Leave noise overrides and test seams unset.
Arrange a quiet session with the owner. Keep the display awake and unlocked for the windowed portion.

Check #418 before reserving the night. The default switch base `8530aaa` contains the old drainbench
package name. The current harness builds and copies `witty-drainbench`. Inspect both manifests and
verify both executables can be built and located before relying on the comparison. The harness supports
`BENCH_AB_BUILD`. Check the resulting command against both revisions and preserve identical workloads.
Do not substitute a newer baseline that has already switched engines. A dry run alone cannot prove this.

With prerequisites met, run `REFRESH_HZ="${REFRESH_HZ:?set the display rate}" scripts/perf-overnight.sh` once on the selected
clean revision. Record the printed directory, environment, step logs, profiles and summary against #404.
Include the router-lock resize and typing cases. Identify any cases outside the script and measure them
separately. Check for failed or missing rows even if the runner reached the summary. Restore the machine
settings with the owner. Retain the evidence before removing a worktree.

## Evidence required

### Responsiveness and memory risks

[#631](https://github.com/ben-page/witty/issues/631), [#469](https://github.com/ben-page/witty/issues/469),
[#395](https://github.com/ben-page/witty/issues/395), [#399](https://github.com/ben-page/witty/issues/399),
[#687](https://github.com/ben-page/witty/issues/687), [#708](https://github.com/ben-page/witty/issues/708)

- [ ] Start with bounded reproductions for memory pressure, stalls and backlog. Move a demonstrated
      correctness or availability failure forward immediately. Respect any active tracker blockers.

At intake, check the potential over-cap decode in #631 and the blocked monitor in #469. Use a bounded
fixture for memory and a controlled slow adapter for event progress. Check #469's blocker before proposing
a new thread. Compare long logical lines, style collection, missing canonical folders and an unfocused X11
window against quiet controls. Record worst waits and memory as well as throughput.

### Measured optimization

[#89](https://github.com/ben-page/witty/issues/89), [#97](https://github.com/ben-page/witty/issues/97),
[#106](https://github.com/ben-page/witty/issues/106), [#131](https://github.com/ben-page/witty/issues/131),
[#159](https://github.com/ben-page/witty/issues/159), [#393](https://github.com/ben-page/witty/issues/393),
[#394](https://github.com/ben-page/witty/issues/394), [#400](https://github.com/ben-page/witty/issues/400),
[#414](https://github.com/ben-page/witty/issues/414), [#416](https://github.com/ben-page/witty/issues/416),
[#417](https://github.com/ben-page/witty/issues/417), [#418](https://github.com/ben-page/witty/issues/418),
[#419](https://github.com/ben-page/witty/issues/419), [#508](https://github.com/ben-page/witty/issues/508),
[#540](https://github.com/ben-page/witty/issues/540), [#575](https://github.com/ben-page/witty/issues/575),
[#601](https://github.com/ben-page/witty/issues/601), [#636](https://github.com/ben-page/witty/issues/636),
[#697](https://github.com/ben-page/witty/issues/697), [#698](https://github.com/ben-page/witty/issues/698)

- [ ] Rank by the measured end-to-end cost across engine, renderer, server and UI. Rebuild the old E1–E6 order
      from the results. Confirm a real gain and rerun the same workload before keeping a change.

Separate costs by workload and subsystem. For #417 verify the measured margin before tightening bounds.
For #418 preserve the engine and end-to-end comparisons. For #419 use the profiles to choose a change.
For #697 and #698 compare unchanged and edited frames. Use `scripts/bench-ab.sh HEAD` for a same-build
control before an alternating comparison with the same cases and rounds. Report spread and machine load.
A noisy comparison is inconclusive. Follow the performance criteria in engineering standards §6 and rerun
the related correctness checks. Keep only changes whose cost is justified. Record negative results too.

## Exit review

Publish the baseline revision, environment and results for review, including missing or noisy
measurements. Rank proposed changes by measured user impact, risk and cost. For each accepted change
retain a repeatable before and after comparison, regression evidence and disposition on the issue.
Keep unresolved results visible. Do not infer that a release is ready from a partial campaign.

- [ ] Check all primary assignments against the tracker and review the ledger with the owner.
- [ ] Follow the initiative's closeout procedure for the completed wave. Leave later plans intact.
