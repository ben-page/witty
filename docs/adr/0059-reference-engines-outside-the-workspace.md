# 0059. The reference engines live outside the workspace, in `tools/vt-reference`

- Status: Accepted; revised 2026-12-15 (#625); revised 2026-12-18 (#672)
- Date: 2026-12-10
- Deciders: owner, Claude session
- Amends: [0020](0020-own-vt-engine.md) decision 6

## Context
ADR-0020 decision 6 kept rio-vt and alacritty_terminal as comparison engines in `vt-diff` after the switch to
`witty-vt`. `vt-diff` is a workspace member, so `scripts/check.sh` built and tested both engines on every commit (#242):

- `tests/conformance.rs` ran every corpus case on all three engines and held their known failures exact, both ways.
  Every entry named `alacritty` (83) or `rio` (71); none named witty-vt. A patch release of either engine could break
  the gate with no Witty change, and every new witty-vt case had to be triaged on two engines Witty does not ship.
- `tests/corpus.rs` checked rio-vt against alacritty on the built-in corpus, which says nothing about Witty.
- The root `Cargo.toml` patched rio-vt to the owner's fork at a fixed rev, and `deny.toml` allowed that git source. If
  the fork became unreachable, a fresh clone could not resolve the workspace.
- rio-vt brought a C++ build (`simdutf`) into every workspace build (#244).

## Decision
1. **Two tools.** `tools/vt-diff` stays in the workspace and in the gate. It holds the case loader, the witty-vt
   adapter, the comparison, both ratchets, the corpus, the random generators and the measurements, and names no
   foreign engine. Its `known-failures.toml` lists witty-vt's failures only (none today). `tools/vt-reference` holds
   the rio-vt and alacritty adapters, their supported-feature rule, `verdicts.toml`, the reference engines' known
   failures, the differential commands (`diff`, `fuzz`, `dump`), a three-engine `conformance` and `bench`, and the
   speed and memory gate against rio (`gate`, with `mem` for its child runs). It depends on `vt-diff` by path and
   reaches its runner through `vt_diff::conformance::EngineUnderTest`.
2. **Outside the workspace.** `tools/vt-reference` is in the root `exclude` list (as `spike/` is) and is its own
   workspace root, with its own `Cargo.lock` and `target/`. The root graph holds neither engine and no git source;
   `deny.toml` has no `allow-git`. The tool's lockfile was seeded from the root's, so the engines stay at the judged
   versions: rio-vt 0.5.32 at the fork rev `b054f40`, alacritty_terminal 0.26.0.
3. **Checked by hand.** `scripts/check-vt-reference.sh` runs fmt, clippy (`-D warnings`, all targets) and the tests,
   all `--locked`. The tool copies the root's lint tables; `scripts/tests/repo.test.sh` keeps the copy equal. It is
   never added to `members`, to `scripts/check.sh` or to a root manifest table, and runs no cargo-deny: it never ships.
4. **A reference gap is its own class.** rio-vt and alacritty implement only `?1049` and ignore `?47`, `?1047` and
   `?1048`. A stream where they agree and witty-vt differs is replayed with those modes replaced by one no engine
   knows. If the difference goes, or only an intended one remains (rows a reflow kept over the cap), it is a reference
   gap, listed in its own section and count. If any other remains, it is a lead, with a note that the modes do not
   explain it. If the references differ in the replay, it proves nothing and the stream stays a lead. A panic in
   witty-vt is never a reference gap. The generator in `vt-diff` mixes the set and reset forms of `?47`, `?1047`,
   `?1048` and `?1049` with other sequences and resizes. Reproducing a stream takes both the generator
   revision and the seed.
   Bound: a fault in witty-vt's own handling of these modes also reads as a gap. So does a fault that shows only on
   the screen the mode leads to, such as a resize fault on the alternate screen entered by `?47h`: the replay never
   makes that switch. The corpus is what checks both.

This amends ADR-0020 decision 6: rio-vt and alacritty_terminal stay as comparison engines, in `tools/vt-reference`,
not in `vt-diff`, and the gate no longer runs them.

## Alternatives considered
- **Keep them in `vt-diff` (ADR-0020 as written).** The gate keeps pinning two foreign engines and the fork.
- **A cargo feature on `vt-diff` that turns the engines on.** The root lockfile and `cargo deny` still resolve the
  fork and the C++ build, and a `--workspace --all-features` run builds them anyway.
- **Run `vt-reference` in the gate.** The fork and both engines are back in every commit.

## Consequences
- **Gains:** the gate depends on witty-vt alone; a fresh clone resolves the workspace without the fork; the root graph
  loses rio-vt, alacritty_terminal and the C++ build: 16 fewer packages in `Cargo.lock`.
- **Costs:** run by hand, the tool can go stale. A new corpus case that a reference engine fails, or a change to
  `vt-diff`'s API, breaks it unseen until the next run of `scripts/check-vt-reference.sh`. Its criterion baselines
  (`feed/{payload}/rio`) sit in its own `target/`, apart from `vt-diff`'s `feed/{payload}/witty-vt`.
- **What we now must do:** run `scripts/check-vt-reference.sh` after changing `vt-diff`'s public API or the corpus;
  triage a reference engine's new failure there, not in the gate. On a reference version bump, the test
  `the_references_ignore_every_gap_mode` says whether the list of modes in Decision 4 still holds.

## Revisions
- 2026-12-15 (#625): Added, replacing no text: Decision 4 and its Consequences line. Why: a stream that uses a mode
  only witty-vt implements was reported as a lead, though the references' silence says nothing about witty-vt.
- 2026-12-18 (#672) replaced the following text in Decision 4. The fuzz runs now exercise all three modes in the
  reference gap check, including cursor save and restore alongside screen switches.

  > The generator is unchanged: it keeps emitting `?47`, and emits neither `?1047`
  > nor `?1048`, so the fuzz does not exercise those two; the corpus does.
