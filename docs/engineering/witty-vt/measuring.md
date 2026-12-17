# witty-vt: measuring

Part of the engine doc; index: [witty-vt.md](../witty-vt.md).

## Measuring speed and memory

The gate compares speed and memory with rio-vt as Witty builds it: the owner's fork, grapheme clustering
off as in `witty-term`. The thresholds are the constants in `tools/vt-diff/src/gate.rs` and `measure.rs`. The memory
budget is the server's (10 MB of process plus 10,000 lines × 103 columns × 24 bytes), looser than an engine-only
reading; the comparison with rio-vt is the binding check, and a tie passes. The feed bench lives in `vt-diff`, not
`witty-vt`: the payloads are `vt-diff`'s, and a `witty-vt` dev-dependency on `vt-diff` would build two copies of
`witty-vt`'s types.

**Speed is an in-process A/B.** rio-vt and `witty-vt` run in one release binary on the same payload, rounds interleaved
(the order alternates each round), so clock drift and cache warmth hit both sides and a ratio stays comparable across
fixes. The verdict rule is `scripts/bench-ab.sh`'s: a median ratio past the threshold counts only when the two sample
ranges do not overlap. An A/A run (rio against a second rio) first sets the noise floor: if it reads "slower" or
"faster" on any payload, the machine is too noisy to judge anything.

**Quiet machine.** The gate reads the CPU governor (`performance`) and the one-minute load average (under 1.00) before
and after the run. A debug build, a machine that is not quiet, or a noisy A/A gives NOT MEASURED, which is not a
verdict: the gate never changes the machine to obtain one.

**Memory runs in child processes**, because resident memory does not shrink after a drop: `mem <engine>` feeds 200,000
lines in a fresh process, and the gate compares the medians of five runs per engine, alternating, against rio-vt and
the server's byte budget.

**Commands.** The gate needs rio-vt, so it runs from `tools/vt-reference`, outside the workspace (ADR-0059):
`cargo run --release --manifest-path tools/vt-reference/Cargo.toml -- gate` decides it, `bench` there prints a quick
throughput table over all three engines, and `mem <engine>` is one memory run. On witty-vt alone, in the workspace:
`cargo run --release -p vt-diff -- fingerprint` prints a hash of the engine's whole final snapshot per payload, taken
on a fresh engine fed that payload once, and `bench` and `mem` measure it; `cargo bench -p vt-diff --bench feed` is the
criterion bench of all five payloads (ids `feed/{payload}/witty-vt`), for before and after baselines, and
`cargo bench --manifest-path tools/vt-reference/Cargo.toml --bench feed` is rio-vt's (`feed/{payload}/rio`).

**Measuring a fix.** A fix to `witty-vt` lands with a criterion baseline comparison, unchanged fingerprints (the fix
changed speed, not behavior) and a gate re-run on a quiet machine. Bound: neither `vt-diff gate` nor the end-to-end
`scripts/bench-ab.sh` check through the real server has a recorded run since the switch (#418).
