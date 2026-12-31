//! Glyph atlas: a CPU-side RGBA sheet that starts at 512x512 and doubles up to 4096x4096, a
//! shaping/rasterizing front end built on cosmic-text, and dirty-rect tracking so the GPU copy
//! is updated with sub-rectangle uploads only.
//!
//! [`Sheet`] (packing, growth, dirty rects, eviction; `sheet.rs`) is pure and unit-tested.
//! `raster.rs` turns shaped glyph images into one RGBA bitmap and `families.rs` lists the
//! installed families. [`Atlas`] keeps the glyph cache here; its font state (the primary family,
//! the fallbacks, the emoji font and the cell measure) is the child module `fonts`, and the font
//! bundled for tests (`testdata/fonts/`) is `test_font`. The unit tests draw with that font; the
//! ignored GPU tests (`tests/gpu_smoke.rs`) draw it on a real adapter.
//!
//! Growth keeps every glyph's pixel position, so cached glyph rects stay valid (instances store
//! texel coordinates; the shader normalizes by the texture size). When the sheet is full at the
//! maximum size it is **evicted**: cleared, the glyph cache dropped and [`Atlas::epoch`] bumped,
//! so every grid rebuilds its instances. This never panics; a glyph larger than the maximum sheet
//! is simply not drawn.

use crate::emoji::wants_emoji_font;
use crate::fallback;
use crate::ligature::{MAX_LIGATURE_RUN, RunShaper};
use crate::raster;
use cosmic_text::{Attrs, Buffer, Family, FontSystem, Shaping, Style, SwashCache, Weight};
use std::collections::HashMap;
use witty_config::FontFeature;

pub(crate) use crate::families::FontFamilies;
pub(crate) use crate::sheet::{INITIAL_SIZE, MAX_SIZE, Rect, Sheet};

/// Last resort in a database with neither the bundled family nor a desktop match.
pub(crate) const DEFAULT_MONOSPACE_FAMILY: &str = "Noto Sans Mono";
/// The locale of an atlas built by [`Atlas::with_font_db`].
const FONT_DB_LOCALE: &str = "en-US";

/// The regional indicators `ZZ`: CLDR's code for an unknown region, so never a flag.
const NO_REGION: &str = "\u{1F1FF}\u{1F1FF}";
/// Glyph cache entries (blank ones included) before the cache is cleared and the epoch bumped.
pub(crate) const MAX_CACHE_ENTRIES: usize = 65_536;
/// Zero-width chars kept after a cell's base char; the rest are dropped before keying/shaping.
/// The same cap the server applies to rows it sends.
pub(crate) const MAX_ZEROWIDTH_PER_CELL: usize = witty_protocol::MAX_ZEROWIDTH_PER_CELL;

/// Truncates cell text to the base char plus [`MAX_ZEROWIDTH_PER_CELL`] more chars.
#[must_use]
pub(crate) fn truncate_cell_text(text: &str) -> &str {
    match text.char_indices().nth(1 + MAX_ZEROWIDTH_PER_CELL) {
        Some((i, _)) => &text[..i],
        None => text,
    }
}

/// Largest accepted glyph bitmap edge: below the sheet size and at most 16 cells, but at least
/// 256 px (color emoji bitmaps are ~136 px even in small cells).
#[must_use]
pub(crate) fn max_glyph_edge(cell_w: f32, cell_h: f32) -> u32 {
    let cells = (cell_w.max(cell_h) * 16.0) as u32;
    cells.clamp(256, MAX_SIZE - 2)
}

/// True if a `w` x `h` glyph box may be rasterized (checked before any buffer is allocated).
#[must_use]
pub(crate) fn glyph_box_ok(w: i64, h: i64, cell_w: f32, cell_h: f32) -> bool {
    let max = i64::from(max_glyph_edge(cell_w, cell_h));
    w > 0 && h > 0 && w <= max && h <= max
}

/// Metrics of one cell, in physical pixels (whole numbers).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CellMetrics {
    /// Cell width.
    pub w: f32,
    /// Cell height.
    pub h: f32,
    /// Underline/strike thickness.
    pub line_th: f32,
    /// Underline top, from the cell top.
    pub underline_y: f32,
    /// Strike-through top, from the cell top.
    pub strike_y: f32,
}

/// A rasterized glyph: its texel rect and where it sits relative to its cell's top-left.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GlyphInfo {
    /// Texels in the sheet.
    pub src: Rect,
    /// Offset of the bitmap's top-left from the cell's top-left, in px.
    pub offset: [f32; 2],
    /// Color bitmap (emoji, premultiplied RGBA) rather than a coverage mask.
    pub color: bool,
}

#[derive(Clone, Copy)]
enum Slot {
    Unknown,
    Blank,
    Glyph(GlyphInfo),
}

/// Shapes and rasterizes cell text into the [`Sheet`], caching by (text, bold, italic).
pub(crate) struct Atlas {
    fonts: FontSystem,
    swash: SwashCache,
    scratch: Buffer,
    family: Option<String>,
    /// The family name the primary font resolved to (see [`fallback::resolve_primary`]); set
    /// by `measure`, so once per font change.
    primary: Option<String>,
    /// The configured fallback list, as last set.
    fallbacks: Vec<String>,
    /// The configured OpenType features, for the primary family alone.
    features: Vec<FontFeature>,
    /// The installed entries of `fallbacks`, in order; missing families are skipped here.
    usable_fallbacks: Vec<String>,
    emoji: String,
    px: f32,
    /// Cell metrics for the current font and scale.
    pub metrics: CellMetrics,
    cache: HashMap<String, [Slot; 4]>,
    /// Whether the emoji font draws a pair of regional indicators as one flag, per pair asked
    /// (at most 26 * 26). Dropped with `cache`.
    flags: HashMap<(char, char), bool>,
    /// The packed sheet.
    pub sheet: Sheet,
    epoch: u64,
    tmp: Vec<u8>,
    rasterized: u32,
    #[cfg(test)]
    fallback_trials: u32,
}

impl Atlas {
    /// Increments whenever previously returned glyph rects became invalid (eviction or font
    /// change). Consumers must rebuild their instances when it changes.
    #[must_use]
    pub(crate) fn epoch(&self) -> u64 {
        self.epoch
    }

    #[cfg(test)]
    fn cache_len(&self) -> usize {
        self.cache.len()
    }

    /// Glyphs rasterized since the last call.
    pub(crate) fn take_rasterized(&mut self) -> u32 {
        std::mem::take(&mut self.rasterized)
    }

    fn clear(&mut self) {
        self.cache.clear();
        self.flags.clear();
        self.sheet.evict();
        self.epoch += 1;
    }

    /// The glyph for `text` (a cell's base char plus zero-width chars), rasterizing on first
    /// use. `None` for blank text or a glyph that cannot fit the sheet.
    pub(crate) fn glyph(&mut self, text: &str, bold: bool, italic: bool) -> Option<GlyphInfo> {
        let text = truncate_cell_text(text);
        let v = usize::from(bold) | (usize::from(italic) << 1);
        if let Some(slots) = self.cache.get(text) {
            match slots[v] {
                Slot::Glyph(g) => return Some(g),
                Slot::Blank => return None,
                Slot::Unknown => {}
            }
        }
        if self.cache.len() >= MAX_CACHE_ENTRIES {
            self.clear();
        }
        let slot = self.rasterize(text, bold, italic);
        self.cache
            .entry(text.to_owned())
            .or_insert([Slot::Unknown; 4])[v] = slot;
        match slot {
            Slot::Glyph(g) => Some(g),
            _ => None,
        }
    }

    /// The flag of the regional indicators `first` and `second` as one glyph; `None` when the
    /// emoji font has no such flag, or only a placeholder. A flag has no bold or italic. Shapes only on a pair's first
    /// use.
    pub(crate) fn flag(&mut self, first: char, second: char) -> Option<GlyphInfo> {
        let mut buf = [0; 8];
        let mid = first.encode_utf8(&mut buf).len();
        let end = mid + second.encode_utf8(&mut buf[mid..]).len();
        let text = std::str::from_utf8(&buf[..end]).ok()?;
        let one = if let Some(&known) = self.flags.get(&(first, second)) {
            known
        } else {
            self.shape_cell(text, false, false);
            let flag = only_glyph(&self.scratch);
            // Glyph 0 is the font's box for a missing character. Noto Color Emoji also has a
            // `?` flag for pairs it does not know, as it draws `ZZ`, no region's code.
            self.shape_cell(NO_REGION, false, false);
            let one = flag.is_some_and(|(_, id)| id != 0) && flag != only_glyph(&self.scratch);
            self.flags.insert((first, second), one);
            one
        };
        one.then(|| self.glyph(text, false, false)).flatten()
    }

    /// Test seam: counts the pair as a flag, whatever the font has.
    #[cfg(test)]
    pub(crate) fn pretend_flag(&mut self, first: char, second: char) {
        self.flags.insert((first, second), true);
    }

    /// Shapes `text` into the scratch buffer (runs on cache misses only).
    ///
    /// Emoji use the emoji font. Other text is shaped with the primary family; if any glyph
    /// came from another family, each installed fallback is tried in order and the first that
    /// draws every glyph itself wins (its index is returned). If none does, the primary shaping
    /// (with cosmic-text's own fallback) stands. The configured features go to the primary family.
    fn shape_cell(&mut self, text: &str, bold: bool, italic: bool) -> Option<usize> {
        let attrs = Attrs::new()
            .weight(if bold { Weight::BOLD } else { Weight::NORMAL })
            .style(if italic { Style::Italic } else { Style::Normal });
        let emoji = wants_emoji_font(text);
        let primary = if emoji {
            Family::Name(&self.emoji)
        } else {
            self.family
                .as_deref()
                .map_or(Family::Monospace, Family::Name)
        };
        let own: &[FontFeature] = if emoji { &[] } else { &self.features };
        let shape = |scratch: &mut Buffer,
                     fonts: &mut FontSystem,
                     family: Family<'_>,
                     features: &[FontFeature]| {
            let mut attrs = attrs.clone().family(family);
            // Only the opt-in planner sends multi-cell ASCII runs. Monaspace
            // groups its programming ligatures into ten stylistic sets. Their
            // meanings are specific to that font, including during fallback.
            if text.len() > 1
                && text.is_ascii()
                && fonts.db().family_name(&family) == witty_config::FontSettings::DEFAULT_FAMILY
            {
                for tag in [
                    b"ss01", b"ss02", b"ss03", b"ss04", b"ss05", b"ss06", b"ss07", b"ss08",
                    b"ss09", b"ss10",
                ] {
                    attrs
                        .font_features
                        .enable(cosmic_text::FeatureTag::new(tag));
                }
            }
            // After the sets above, so the user's choice of one wins.
            for f in features {
                let tag = cosmic_text::FeatureTag::new(&f.tag);
                attrs.font_features.set(tag, f.value);
            }
            scratch.set_text(text, &attrs, Shaping::Advanced, None);
            scratch.shape_until_scroll(fonts, false);
        };
        shape(&mut self.scratch, &mut self.fonts, primary, own);
        if emoji || self.usable_fallbacks.is_empty() {
            return None;
        }
        let db = self.fonts.db();
        if self
            .primary
            .as_deref()
            .is_some_and(|p| fallback::all_from(db, &self.scratch, p))
        {
            return None;
        }
        for (i, name) in self.usable_fallbacks.iter().enumerate() {
            #[cfg(test)]
            {
                self.fallback_trials += 1;
            }
            shape(&mut self.scratch, &mut self.fonts, Family::Name(name), &[]);
            if fallback::all_from(self.fonts.db(), &self.scratch, name) {
                return Some(i);
            }
        }
        shape(&mut self.scratch, &mut self.fonts, primary, own);
        None
    }

    fn rasterize(&mut self, text: &str, bold: bool, italic: bool) -> Slot {
        if text.chars().all(|c| c.is_whitespace() || c == '\0') {
            return Slot::Blank;
        }
        self.shape_cell(text, bold, italic);

        let parts = raster::collect_parts(&self.scratch, &mut self.swash, &mut self.fonts);
        let Some(bounds) = raster::bounds(&parts) else {
            return Slot::Blank;
        };
        let (bw, bh) = bounds.size();
        if !glyph_box_ok(bw, bh, self.metrics.w, self.metrics.h) {
            return Slot::Blank;
        }
        let (w, h) = (bw as u32, bh as u32);
        let Some(color) = raster::paint(&parts, bounds, &mut self.tmp) else {
            return Slot::Blank;
        };
        let rect = if let Some(r) = self.sheet.alloc(w, h) {
            r
        } else {
            // Full at the maximum size: evict everything and retry once.
            self.clear();
            let Some(r) = self.sheet.alloc(w, h) else {
                return Slot::Blank;
            };
            r
        };
        self.sheet.write(rect, &self.tmp);
        self.rasterized += 1;
        Slot::Glyph(GlyphInfo {
            src: rect,
            offset: [bounds.x0 as f32, bounds.y0 as f32],
            color,
        })
    }
}

/// A glyph's face and id.
type Shaped = Option<(cosmic_text::fontdb::ID, u16)>;

/// The glyph `scratch` was shaped into, when it is one alone.
fn only_glyph(scratch: &Buffer) -> Shaped {
    let mut glyphs = scratch.layout_runs().flat_map(|r| r.glyphs.iter());
    match (glyphs.next(), glyphs.next()) {
        (Some(g), None) => Some((g.font_id, g.glyph_id)),
        _ => None,
    }
}

impl RunShaper for Atlas {
    /// Shapes each char of `text` alone, then `text` as one run, exactly as
    /// [`glyph`](Atlas::glyph) would (fallbacks included), and compares the glyphs (font and id)
    /// in order. Runs only on the ligature planner's cache misses.
    fn joins(&mut self, text: &str, bold: bool, italic: bool) -> bool {
        let mut own: [Shaped; MAX_LIGATURE_RUN] = [None; MAX_LIGATURE_RUN];
        let mut n = 0;
        let mut utf8 = [0; 4];
        for ch in text.chars() {
            let Some(slot) = own.get_mut(n) else {
                // Longer than any run the planner asks about.
                return false;
            };
            self.shape_cell(ch.encode_utf8(&mut utf8), bold, italic);
            *slot = only_glyph(&self.scratch);
            n += 1;
        }
        self.shape_cell(text, bold, italic);
        let mut i = 0;
        for g in self.scratch.layout_runs().flat_map(|r| r.glyphs.iter()) {
            if i >= n || own[i] != Some((g.font_id, g.glyph_id)) {
                return true;
            }
            i += 1;
        }
        i != n
    }
}

mod fonts;
#[cfg(test)]
mod test_font;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use test_font::{TEST_FAMILY, TEST_FONT_DATA, test_atlas, test_font_db};
