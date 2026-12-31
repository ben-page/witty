# 0024. Licences of bundled assets such as fonts

- Status: Accepted; revised 2026-12-10 (#223); revised 2026-12-17 (#77); revised 2026-12-22 (#784); revised 2026-12-31 (#134)
- Date: 2026-12-08
- Deciders: owner, Claude session

## Context
ADR-0008 sets the licence of Witty's own code and has `deny.toml` police the licences of crate dependencies. Witty also bundles files that are not crates: the Inter Regular and Medium fonts in `assets/fonts/`, under the SIL Open Font License 1.1 (the UI refresh's chrome: `docs/superpowers/plans/2026-12-08-ui-refresh-1-chrome.md` and piece 1, Font, of `docs/superpowers/specs/2026-12-08-ui-refresh-design.md`). `cargo deny` never sees them, and ADR-0008 does not say which licences such assets may use.

## Decision
- A bundled asset that is not a crate, such as a font, may use a permissive asset licence like SIL OFL 1.1.
- Each asset ships unmodified, with its licence file beside it.
- Bundled assets are listed here:
  - Inter Regular and Medium, `assets/fonts/`, SIL OFL 1.1, licence in `assets/fonts/OFL.txt`.
  - [Monaspace Neon NF 1.400](https://github.com/githubnext/monaspace/releases/tag/v1.400), Regular, Bold, Italic
    and Bold Italic in `assets/fonts/`, SIL OFL 1.1, licence in `assets/fonts/Monaspace-LICENSE.txt`.
  - Liberation Mono Regular 2.1.5, `crates/witty-render/testdata/fonts/`, SIL OFL 1.1, licence in `crates/witty-render/testdata/fonts/OFL.txt`; for tests only, never shipped.
- Another project's terminal colour scheme may be bundled when that project publishes it under MIT or Apache-2.0. Its
  values are written out in `crates/witty-config/src/schema/schemes/`, one file per project, whose module doc names the
  source and anything Witty changed. Its licence is in `packaging/licenses/schemes/` under the same name.
- Any other asset licence, or a modified asset, needs a new decision.

This adds a case ADR-0008 does not cover. It does not supersede it.

## Alternatives considered
- Amend ADR-0008: accepted ADRs are not edited beyond their status line.

## Consequences
- Adding a font or other asset means adding its licence file beside it and a line to this list.
- The download's `THIRD-PARTY-NOTICES.txt` includes the licence of each listed asset it ships (ADR-0062).
  `scripts/tests/notices.test.sh` fails if a font in `assets/fonts/` or a scheme file has no matching entry in
  `packaging/licenses/assets.txt`.

## Revisions

2026-12-31 (#134) added other projects' colour schemes to **Decision**, and replaced this line in
**Consequences**, since the owner asked for the popular schemes and the same test now covers them.

> `scripts/tests/notices.test.sh` fails if a font in `assets/fonts/` has no matching entry in

2026-12-22 (#784) added the bundled terminal faces and their licence to the list in **Decision**.
No text was replaced.

2026-12-17 (#77) replaced this line in **Consequences**.

> - Nothing checks this mechanically; review does.

The download now carries generated notices, so the test checks the font list used to build them.
- 2026-12-10 (#223). Decision added Liberation Mono Regular and its licence to the asset list
  so rendering tests could run independently of the machine's fonts. The font is for tests
  only. No text was replaced.
