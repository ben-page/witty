//! The galley cache the activity panel and the consent dialog share: a long
//! text laid out once, kept while a frame draws it, and laid out again when
//! its width, scale, font or color change or egui rebuilds its font atlas.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::hash::Hash;

use egui::epaint::text::TextOptions;
use egui::{Color32, FontId, Ui};
use jetty_protocol::TerminalId;

/// What a cached text was laid out with: a change in any of it lays the
/// text out again.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct LayoutKey {
    /// The answer laid out (an activity output's `fetch`; 0 for a text that never changes).
    pub(super) fetch: u64,
    pub(super) wrap_width: f32,
    pub(super) ppp: f32,
    pub(super) font: FontId,
    pub(super) color: Color32,
}

/// What a laid-out text is cached as.
struct Cached<T> {
    key: LayoutKey,
    value: T,
    /// The frame that last drew it.
    frame: u64,
}

/// egui's font atlas as a cached galley depends on it: a galley's glyphs
/// point into the atlas, which egui clears (with its own galley cache) when
/// it is over 80% full or when its [`TextOptions`] change (epaint
/// `Fonts::begin_pass`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct AtlasState {
    /// `font_atlas_fill_ratio`: it only grows until the atlas is cleared.
    fill_ratio: f32,
    /// The options egui builds the atlas with (the context's global style's,
    /// not a scoped `Ui`'s, with the window's `max_texture_side`).
    text_options: TextOptions,
}

impl AtlasState {
    /// The atlas `ui`'s context draws with now (read from the context's
    /// global style, which egui builds the atlas from, whatever `ui`'s scope).
    pub(super) fn of(ui: &Ui) -> Self {
        let mut text_options = ui.ctx().global_style().visuals.text_options;
        text_options.max_texture_side = ui.input(|i| i.max_texture_side);
        Self {
            fill_ratio: ui
                .ctx()
                .fonts(|f: &egui::epaint::FontsView<'_>| f.font_atlas_fill_ratio()),
            text_options,
        }
    }
}

/// Whether egui rebuilt its font atlas since `before` (`None`: nothing
/// seen yet): the fill ratio fell, or the text options changed. (Fonts are
/// also rebuilt by `set_fonts`, `add_font`, `add_font_provider` or a new
/// rasterizer: Jetty calls `set_fonts` once, in `ClientApp::new` before the
/// first frame, when nothing is cached yet, and `add_font_provider` once,
/// when the system fonts are ready (`system_fonts`); a rebuilt atlas starts
/// empty, so its ratio falls too.)
pub(super) fn atlas_was_reset(before: Option<AtlasState>, now: AtlasState) -> bool {
    before.is_some_and(|b| now.fill_ratio < b.fill_ratio || now.text_options != b.text_options)
}

/// Laid-out texts (the chunks of the activity panel's outputs, the consent
/// dialog's addition), laid out once (an `Arc<Galley>`) and kept while a
/// frame draws them: a big text is not copied, hashed or laid out again
/// every frame.
pub(super) struct LayoutCache<T, K = (TerminalId, u64)> {
    map: HashMap<K, Cached<T>>,
    frame: u64,
    /// The atlas at the end of the last frame that kept something.
    atlas: Option<AtlasState>,
}

impl<T, K> Default for LayoutCache<T, K> {
    fn default() -> Self {
        Self {
            map: HashMap::new(),
            frame: 0,
            atlas: None,
        }
    }
}

impl<T, K: Hash + Eq> LayoutCache<T, K> {
    /// Starts a frame; `atlas` is read (only while something is cached) to
    /// drop everything if egui rebuilt its font atlas since the last frame.
    pub(super) fn begin_frame(&mut self, atlas: impl FnOnce() -> AtlasState) {
        self.frame += 1;
        if !self.map.is_empty() && atlas_was_reset(self.atlas, atlas()) {
            self.map.clear();
        }
    }

    /// Ends a frame: drops what it did not draw (collapsed, gone, or in a
    /// panel no longer shown), and notes the atlas (after this frame's
    /// layouts, so a later fall means a rebuild) while something is cached.
    pub(super) fn end_frame(&mut self, atlas: impl FnOnce() -> AtlasState) {
        let frame = self.frame;
        self.map.retain(|_, c| c.frame == frame);
        self.atlas = (!self.map.is_empty()).then(atlas);
    }

    /// Entry `id`'s laid-out output: the cached one if `key` is unchanged,
    /// else `layout()`'s.
    pub(super) fn get_or_layout(
        &mut self,
        id: K,
        key: LayoutKey,
        layout: impl FnOnce() -> T,
    ) -> &T {
        let frame = self.frame;
        let c = match self.map.entry(id) {
            Entry::Occupied(o) => {
                let c = o.into_mut();
                if c.key != key {
                    c.value = layout();
                    c.key = key;
                }
                c
            }
            Entry::Vacant(v) => v.insert(Cached {
                key,
                value: layout(),
                frame,
            }),
        };
        c.frame = frame;
        &c.value
    }

    /// How many texts are cached.
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.map.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(fetch: u64, width: f32) -> LayoutKey {
        LayoutKey {
            fetch,
            wrap_width: width,
            ppp: 1.0,
            font: FontId::monospace(13.0),
            color: Color32::WHITE,
        }
    }

    #[test]
    fn output_layout_is_cached_until_its_inputs_change() {
        let mut cache: LayoutCache<u32> = LayoutCache::default();
        let mut layouts = 0;
        let mut get = |cache: &mut LayoutCache<u32>, id: u64, k: LayoutKey| {
            *cache.get_or_layout((TerminalId::from(1), id), k, || {
                layouts += 1;
                layouts
            })
        };
        cache.begin_frame(|| atlas(0.1));
        assert_eq!(get(&mut cache, 7, key(1, 300.0)), 1);
        assert_eq!(get(&mut cache, 7, key(1, 300.0)), 1, "same inputs: reused");
        assert_eq!(get(&mut cache, 7, key(2, 300.0)), 2, "a new fetch");
        assert_eq!(get(&mut cache, 7, key(2, 280.0)), 3, "a new wrap width");
        let mut k = key(2, 280.0);
        k.ppp = 2.0;
        assert_eq!(get(&mut cache, 7, k.clone()), 4, "a new scale");
        k.font = FontId::monospace(15.0);
        assert_eq!(get(&mut cache, 7, k.clone()), 5, "a new font");
        k.color = Color32::BLACK;
        assert_eq!(get(&mut cache, 7, k.clone()), 6, "a new text color");
        assert_eq!(get(&mut cache, 8, key(1, 300.0)), 7, "another entry");
        cache.end_frame(|| atlas(0.1));
        assert_eq!(cache.len(), 2);

        // Only what a frame drew survives it.
        cache.begin_frame(|| atlas(0.1));
        assert_eq!(get(&mut cache, 7, k), 6);
        cache.end_frame(|| atlas(0.1));
        assert_eq!(cache.len(), 1);
        cache.begin_frame(|| atlas(0.1));
        cache.end_frame(|| atlas(0.1));
        assert_eq!(cache.len(), 0);
    }

    fn atlas(fill_ratio: f32) -> AtlasState {
        AtlasState {
            fill_ratio,
            text_options: TextOptions::default(),
        }
    }

    #[test]
    fn a_reset_font_atlas_is_noticed() {
        let at = |r| Some(atlas(r));
        assert!(!atlas_was_reset(None, atlas(0.0)), "nothing seen yet");
        assert!(!atlas_was_reset(at(0.4), atlas(0.4)), "unchanged");
        assert!(!atlas_was_reset(at(0.4), atlas(0.5)), "glyphs added");
        assert!(atlas_was_reset(at(0.85), atlas(0.1)), "cleared when full");
        assert!(atlas_was_reset(at(0.4), atlas(0.39)), "any fall");
        // New text options rebuild the atlas whatever its fill.
        let mut other = atlas(0.4);
        other.text_options.font_hinting = !other.text_options.font_hinting;
        assert!(atlas_was_reset(at(0.4), other));
        let mut bigger = atlas(0.4);
        bigger.text_options.max_texture_side += 1;
        assert!(atlas_was_reset(at(0.4), bigger));
    }

    #[test]
    fn an_atlas_state_ignores_a_scoped_style() {
        let ctx = egui::Context::default();
        let mut states = None;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let outer = AtlasState::of(ui);
            let inner = ui
                .scope(|ui| {
                    let hinting = &mut ui.style_mut().visuals.text_options.font_hinting;
                    *hinting = !*hinting;
                    AtlasState::of(ui)
                })
                .inner;
            states = Some((outer, inner));
        });
        out.textures_delta.clear();
        let (outer, inner) = states.expect("the pass ran");
        assert_eq!(inner.text_options, outer.text_options);
    }

    #[test]
    fn a_reset_font_atlas_empties_the_layout_cache() {
        let mut cache: LayoutCache<u32> = LayoutCache::default();
        let mut layouts = 0;
        let mut get = |cache: &mut LayoutCache<u32>| {
            *cache.get_or_layout((TerminalId::from(1), 1), key(1, 300.0), || {
                layouts += 1;
                layouts
            })
        };
        cache.begin_frame(|| atlas(0.1));
        assert_eq!(get(&mut cache), 1);
        cache.end_frame(|| atlas(0.5));
        // Equal or rising: kept.
        cache.begin_frame(|| atlas(0.5));
        assert_eq!(cache.len(), 1);
        assert_eq!(get(&mut cache), 1);
        cache.end_frame(|| atlas(0.7));
        cache.begin_frame(|| atlas(0.75));
        assert_eq!(get(&mut cache), 1);
        cache.end_frame(|| atlas(0.82));
        // egui cleared its atlas: the old galley points into it.
        cache.begin_frame(|| atlas(0.05));
        assert_eq!(cache.len(), 0);
        assert_eq!(get(&mut cache), 2, "laid out again");
        cache.end_frame(|| atlas(0.06));
        // With nothing cached, the atlas is not even read.
        cache.begin_frame(|| atlas(0.06));
        cache.end_frame(|| atlas(0.06));
        cache.begin_frame(|| panic!("read with nothing cached"));
        cache.end_frame(|| panic!("read with nothing cached"));
    }
}
