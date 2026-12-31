# Text settings Implementation Plan (#72)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Two live-previewed Appearance settings: a minimum contrast for terminal text, and OpenType font features.

**Architecture:** The contrast lives in `ColorScheme` (the `[colors]` table) and so in the renderer's `Palette`; the row
builder lifts a cell's text colour once its drawn background is known. The features live in `FontSettings`; the atlas
adds them when it shapes with the primary family.

**Tech Stack:** Rust, cosmic-text 0.19 (harfrust), the settings catalogue.

## Design (approved by the owner, 2026-12-31)

- `colors.minimum_contrast`: a WCAG ratio, 1.0 to 21.0, default 1.0 (off). Text below it moves toward white or black only
  as far as needed. Measured against the background as drawn, with selection and search tints. Applies after dim.
- Unchanged by it: hidden text, emoji, images, box drawing, block and Powerline shapes, explicit underline colours.
- Text a program hides by matching its background shows. An unfocused pane's dimming and a translucent window can still
  bring text below the ratio.
- `font.features`: up to 32 of `tag`, `+tag`, `-tag`, `tag=N`; default empty. Main family only, never `font.fallbacks`.
  With ligatures on, `-ss03` turns off one of the sets Witty enables for Monaspace.
- Both on the Appearance page: a number field, and a text field of words.

**Approaches:** (1) move the colour as little as needed and one feature list: chosen. (2) Force black or white, as kitty
does: loses the colour. (3) A feature list per font: needs a new editor. (4) Shape whole rows, so contextual features
work: reverses ADR-0023.

## Global Constraints

- No per-cell allocation; with the setting at 1.0 a row builds the same instances as before.
- Rules of `docs/engineering/standards.md`; no new dependency.

## Review Focus

- Text equal to its background (Solarized Dark's bright black): becomes readable. Task 2.
- A mid-grey background where only one of black and white reaches the ratio: that one is used. Task 2.
- A ratio nothing reaches (21 on grey): the stronger of black and white, no loop or panic. Task 2.
- Picking another scheme in the dialog: keeps the contrast. Task 1.
- A tag the font lacks, or a feature for a fallback's glyph: text draws as before. Task 3.

### Task 1: the settings

**Files:** `crates/witty-config/src/schema/{catalogue.rs,settings/color.rs,settings/sections.rs}`, a new
`settings/features.rs`, their tests; `crates/witty-ui/src/settings_dialog/field_text.rs` and its control; `docs/user/settings.md`.

**Produces:** `ColorScheme::minimum_contrast: f32`; `FontSettings::features: Vec<String>`;
`FontFeature { tag: [u8; 4], value: u32 }` with `FontFeature::parse(&str) -> Result<Self, String>`;
`FontSettings::font_features(&self) -> impl Iterator<Item = FontFeature>`; `MAX_FONT_FEATURES = 32`; `Kind::Features { max }`.

- [ ] Failing tests: parse `cv01`, `+cv01` (1), `-ss03` (0), `cv01=2` (2); refuse ``, `cv1`, `cv012`, `cv01=`, `cv01=x`,
  `-cv01=1`, `cv 1`, `cv01=1000`. Contrast 0.5, 22 and nan are refused, 4.5 loads. Writing `colors.scheme` keeps a 4.5
  contrast. The catalogue's own tests cover the ranges, the docs and the dialog.
- [ ] Implement, run `cargo test -p witty-config` and `cargo test -p witty-ui settings_dialog`, commit.

### Task 2: contrast in the renderer

**Files:** `crates/witty-render/src/{color.rs,grid.rs,ligature.rs}` and tests.

**Produces:** `readable(fg: Rgb, bg: Rgb, min: f32) -> Rgb` in `color.rs`; `Palette::minimum_contrast`.

- [ ] Failing tests: over a grid of colour pairs at 3, 4.5 and 7, the result reaches the ratio whenever black or white
  does, and is `fg` itself where it already did; one step less would miss it. A row with the setting on lifts text,
  dim text, selected text and an armed link; leaves box, block and Powerline shapes and a hidden cell. The cursor's
  `under` colours match the row's. A run across two backgrounds splits. At 1.0 the golden row is unchanged.
- [ ] Implement with a 256-entry luminance table and a binary search, keep the last pair's answer, commit.

### Task 3: features in the atlas

**Files:** `crates/witty-render/src/{atlas.rs,atlas/fonts.rs}` and tests.

- [ ] Failing tests on the bundled Monaspace: `cv01=2` changes the glyph of `0` and not of `a`; an unknown tag changes
  nothing; with ligatures on, `-ss03` stops `->` joining while `!=` still joins; a fallback's shaping gets no features.
- [ ] Implement, commit.

### Task 4: close

- [ ] `scripts/check.sh`; a sandboxed look at the Appearance page and a sample screen (process/gui-checks.md).
- [ ] Product spec §11: move the line to what is built. Retire this plan, land, comment on and close #72.
