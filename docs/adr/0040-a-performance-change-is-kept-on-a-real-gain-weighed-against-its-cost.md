# 0040. A performance change is kept on a real gain, weighed against its cost

- Status: Accepted (2026-12-11)
- Date: 2026-12-11
- Deciders: owner, Claude session
- Amends: [0017](0017-quiet-machine-gates-one-command.md) (its rule for `scripts/bench-ab.sh` verdicts)

## Context
ADR-0017 gave `scripts/bench-ab.sh` one rule for every change: "faster" needed a B/A median below 0.90 with separated
ranges, "slower" above 1.10. That answered two questions with one number: whether a gain is real, and whether it is
worth its change. A free change with a real 5% gain was reverted as "no measurable change", and a costly change with
an 11% gain passed. The criterion benches repeat within about ±3% interleaved, so most real micro-bench gains sit
under the 10% bar. The owner had also approved a second rule for the v1 performance wave (criterion's own comparison
against a saved baseline), which is not interleaved and has no A/A floor, so the two rules disagreed.

## Decision
- **Real:** a gain or loss is real when `scripts/bench-ab.sh` (interleaved rounds, at least 5, after a clean A/A run)
  shows the two sides' ranges separated: B's max below A's min ("faster") or B's min above A's max ("slower"), of any
  size. The script prints that verdict on each result line. Criterion's own comparison against a saved baseline is
  not evidence.
- **Worth its change:** a change with no cost (no new `unsafe`, dependency or wider API, and no harder to read) is
  kept on any real gain on its target, with "slower" on no case. A change with a cost needs a real gain of at least
  10% on its target end to end, or the owner's ruling. The commit or its review names which kind it is; the owner
  rules a dispute.
- A change with no measurable gain may still land when it is simpler; it claims no speed.

## Alternatives considered
- **The flat 10% bar (ADR-0017).** It rejects real gains of free changes, and does not weigh cost at all.
- **Criterion's comparison against a saved baseline.** The two runs are minutes or hours apart, with no A/A floor,
  so heat, clock and load drift read as gains.
- **A magnitude floor (say 3%) on top of separation.** It does not remove the noise that matters: a code layout
  shift moves tiny benches by up to about 10% with separated ranges, a real property of the binary that no floor
  separates from the change. Checking such a result against a second base does.

## Consequences
- Small real gains of free changes are kept, and add up.
- More cases read "faster" or "slower" than under the 10% bar, including by chance: with 5 samples a side,
  identical sides separate about once in 126 cases, so a run over many cases can show one. The A/A run and a repeat
  of the one case settle it.
- Judging cost is the reviewer's, and so a matter of judgment; the owner rules a dispute.
