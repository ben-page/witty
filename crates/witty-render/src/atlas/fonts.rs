//! The atlas's font state: choosing the primary family, the fallback list and the emoji font,
//! and measuring the cell. Child of `atlas.rs`, whose private fields it reads and writes.

#[cfg(test)]
use super::truncate_cell_text;
use super::{
    Atlas, CellMetrics, DEFAULT_MONOSPACE_FAMILY, FONT_DB_LOCALE, INITIAL_SIZE, MAX_SIZE, Sheet,
};
use crate::fallback;
use crate::families::FontFamilies;
use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, Wrap, fontdb};
use std::collections::HashMap;
use witty_config::FontSettings;

impl Atlas {
    /// Creates a window atlas with the bundled terminal faces and the system's fonts.
    /// The desktop is queried only if the default faces could not be registered.
    #[must_use]
    pub(crate) fn new(
        font: &FontSettings,
        emoji: &str,
        scale: f32,
        system_monospace: impl FnOnce() -> Vec<String>,
    ) -> Self {
        // cosmic-text's own loader: the system's fonts and the system's locale (which picks its
        // per-script fallbacks). Building the second `FontSystem` below only filters faces
        // already in memory.
        let (locale, db) = FontSystem::new().into_locale_and_db();
        Self::window_with_db(locale, db, font, emoji, scale, system_monospace)
    }

    fn window_with_db(
        locale: String,
        mut db: fontdb::Database,
        font: &FontSettings,
        emoji: &str,
        scale: f32,
        system_monospace: impl FnOnce() -> Vec<String>,
    ) -> Self {
        for bytes in [
            include_bytes!("../../../../assets/fonts/MonaspaceNeonNF-Regular.otf").as_slice(),
            include_bytes!("../../../../assets/fonts/MonaspaceNeonNF-Bold.otf").as_slice(),
            include_bytes!("../../../../assets/fonts/MonaspaceNeonNF-Italic.otf").as_slice(),
            include_bytes!("../../../../assets/fonts/MonaspaceNeonNF-BoldItalic.otf").as_slice(),
        ] {
            db.load_font_source(fontdb::Source::Binary(std::sync::Arc::new(bytes)));
        }
        Self::with_locale_and_db(locale, db, font, emoji, scale, system_monospace)
    }

    /// Creates an atlas that draws with the faces in `db` alone (no system font is read) for
    /// `font` at `scale` using `emoji` for emoji. An unset `font.family` asks for
    /// [`DEFAULT_MONOSPACE_FAMILY`] if the bundled family is absent. cosmic-text's
    /// per-script fallbacks use the locale `en-US`, so the result does not depend on the
    /// machine's.
    #[must_use]
    pub(crate) fn with_font_db(
        db: fontdb::Database,
        font: &FontSettings,
        emoji: &str,
        scale: f32,
    ) -> Self {
        Self::with_locale_and_db(FONT_DB_LOCALE.to_owned(), db, font, emoji, scale, Vec::new)
    }

    fn with_locale_and_db(
        locale: String,
        mut db: fontdb::Database,
        font: &FontSettings,
        emoji: &str,
        scale: f32,
        system_monospace: impl FnOnce() -> Vec<String>,
    ) -> Self {
        let monospace = Self::monospace_family(&db, system_monospace);
        db.set_monospace_family(monospace);
        let mut fonts = FontSystem::new_with_locale_and_db(locale, db);
        let px = (font.size_px * scale).max(1.0);
        let mut scratch = Buffer::new(&mut fonts, Metrics::new(px, (px * 1.3).ceil()));
        // A ligature run (up to `MAX_LIGATURE_RUN` cells) is wider than the scratch buffer and
        // must stay on one line; a single cell never reaches the edge either way.
        scratch.set_wrap(Wrap::None);
        let mut a = Self {
            fonts,
            swash: SwashCache::new(),
            scratch,
            family: font.family.clone(),
            primary: None,
            fallbacks: font.fallbacks.clone(),
            features: font.font_features().collect(),
            usable_fallbacks: Vec::new(),
            emoji: emoji.to_owned(),
            px,
            metrics: CellMetrics {
                w: 1.0,
                h: 1.0,
                line_th: 1.0,
                underline_y: 0.0,
                strike_y: 0.0,
            },
            cache: HashMap::new(),
            flags: HashMap::new(),
            sheet: Sheet::with_limits(INITIAL_SIZE, MAX_SIZE),
            epoch: 0,
            tmp: Vec::new(),
            rasterized: 0,
            #[cfg(test)]
            fallback_trials: 0,
        };
        a.resolve_fallbacks();
        a.measure();
        a
    }

    /// Keep the choice for live resets. Without the bundled family, try each desktop
    /// name in order, skipping names that fontdb could not load.
    fn monospace_family(
        db: &fontdb::Database,
        system_monospace: impl FnOnce() -> Vec<String>,
    ) -> String {
        if fallback::is_installed(db, FontSettings::DEFAULT_FAMILY) {
            return FontSettings::DEFAULT_FAMILY.to_owned();
        }
        system_monospace()
            .into_iter()
            .find(|name| fallback::is_installed(db, name))
            .unwrap_or_else(|| DEFAULT_MONOSPACE_FAMILY.to_owned())
    }

    /// Switches font/scale, the features and the fallback list: drops cached glyphs, re-measures, bumps the
    /// epoch.
    pub(crate) fn set_font(&mut self, font: &FontSettings, scale: f32) {
        self.family.clone_from(&font.family);
        self.px = (font.size_px * scale).max(1.0);
        if self.fallbacks != font.fallbacks {
            self.fallbacks.clone_from(&font.fallbacks);
            self.resolve_fallbacks();
        }
        self.features = font.font_features().collect();
        self.clear();
        self.measure();
    }

    /// Switches the fallback families (tried in order for text the primary family cannot
    /// draw): a different list drops cached glyphs and bumps the epoch; the same list changes
    /// nothing. Families that are not installed are skipped, with a warning naming each.
    #[cfg(test)]
    fn set_fallbacks(&mut self, families: &[String]) {
        if self.fallbacks != families {
            self.fallbacks = families.to_vec();
            self.resolve_fallbacks();
            self.clear();
        }
    }

    /// Recomputes `usable_fallbacks`; runs once per list change, so each warning is logged
    /// once per change. Names are compared exactly (case included), as fontdb does.
    fn resolve_fallbacks(&mut self) {
        let db = self.fonts.db();
        self.usable_fallbacks.clear();
        for name in &self.fallbacks {
            if fallback::is_installed(db, name) {
                self.usable_fallbacks.push(name.clone());
            } else {
                tracing::warn!(
                    "font fallback {name:?} is not installed (family names are case-sensitive); \
                     skipped"
                );
            }
        }
    }

    /// Switches the emoji font: a different name drops cached glyphs and bumps the epoch; the
    /// same name changes nothing.
    pub(crate) fn set_emoji_font(&mut self, emoji: &str) {
        if self.emoji != emoji {
            emoji.clone_into(&mut self.emoji);
            self.clear();
        }
    }

    /// The fallback family a cache miss for regular `text` is shaped with; `None` when the
    /// primary shaping stands (the primary family, or cosmic-text's own fallback).
    #[cfg(test)]
    fn family_used(&mut self, text: &str) -> Option<String> {
        self.family_used_styled(text, false, false)
    }

    #[cfg(test)]
    fn family_used_styled(&mut self, text: &str, bold: bool, italic: bool) -> Option<String> {
        let i = self.shape_cell(truncate_cell_text(text), bold, italic)?;
        Some(self.usable_fallbacks[i].clone())
    }

    /// The installed font families, read from the font database already in memory (no file
    /// I/O): each face's first family name.
    #[must_use]
    pub(crate) fn font_families(&self) -> FontFamilies {
        FontFamilies::from_db(self.fonts.db())
    }

    pub(crate) fn ui_font(&self, family: &str) -> Option<crate::UiFontFaces> {
        crate::UiFontFaces::find(self.fonts.db(), family)
    }

    fn measure(&mut self) {
        let line = (self.px * 1.3).ceil();
        self.scratch.set_metrics(Metrics::new(self.px, line));
        self.scratch.set_size(None, Some(line * 2.0));
        let family = self
            .family
            .as_deref()
            .map_or(Family::Monospace, Family::Name);
        self.scratch
            .set_text("M", &Attrs::new().family(family), Shaping::Advanced, None);
        self.scratch.shape_until_scroll(&mut self.fonts, false);
        let db = self.fonts.db();
        self.primary = fallback::resolve_primary(db, db.family_name(&family), &self.scratch);
        let (mut w, mut baseline) = ((self.px * 0.6).ceil(), self.px);
        if let Some(run) = self.scratch.layout_runs().next() {
            baseline = run.line_y;
            if let Some(g) = run.glyphs.first() {
                w = g.w.ceil().max(1.0);
            }
        }
        let th = (self.px / 14.0).round().max(1.0);
        self.metrics = CellMetrics {
            w,
            h: line,
            line_th: th,
            underline_y: (baseline + (line - baseline) * 0.5).round().min(line - th),
            strike_y: (baseline - self.px * 0.3).round().max(0.0),
        };
    }
}

#[cfg(test)]
mod tests;
