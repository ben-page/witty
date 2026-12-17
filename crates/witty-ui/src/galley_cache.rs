//! The galley cache the activity panel, the consent dialog and the chrome's
//! texts (`kept_text`) share: a text laid out once, kept while a frame draws
//! it, and laid out again when its width, scale, font or color change or egui
//! rebuilds its font atlas. [`measured_once`] keeps a measurement of texts by
//! the same rule.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::hash::Hash;
use std::sync::Arc;

use egui::epaint::text::LayoutJob;
use egui::{Color32, Context, FontId, Galley, Id};
use witty_protocol::TerminalId;

/// What a cached text was laid out with: a change in any of it lays the
/// text out again.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LayoutKey {
    /// The answer laid out (an activity output's `fetch`; 0 for a text that never changes).
    pub(crate) fetch: u64,
    pub(crate) wrap_width: f32,
    pub(crate) ppp: f32,
    pub(crate) font: FontId,
    pub(crate) color: Color32,
}

/// What a laid-out text is cached as.
struct Cached<T> {
    key: LayoutKey,
    value: T,
    /// The frame that last drew it.
    frame: u64,
}

/// egui's font atlas, as a cached galley depends on it: a galley's glyphs
/// point into the atlas, which egui starts over when it is over 80% full, when
/// its text options change and when fonts are installed. Two states are the
/// same atlas when their `marker` is the same galley. Fonts come with a new
/// atlas, so a width measured in this one holds while it does.
///
/// The atlas's fill ratio is not enough to tell: it counts whole rows, so an
/// atlas whose glyphs all fit the first row reads as full as an empty one.
#[derive(Clone)]
pub(crate) struct AtlasState {
    /// The galley egui's own cache holds for an empty job. egui empties that
    /// cache whenever it starts the atlas over, so it then lays out another.
    /// Comparing the pointers is exact: this `Arc` keeps the old galley alive,
    /// so no new one gets its address. egui also drops a galley that a pass
    /// did not ask for; that only costs one new layout of what was cached.
    marker: Arc<Galley>,
}

impl AtlasState {
    /// The atlas `ctx` draws with now. Allocates nothing while egui holds the
    /// marker: an empty job has no text and no sections.
    pub(crate) fn of(ctx: &Context) -> Self {
        Self {
            marker: ctx.fonts_mut(|f| f.layout_job(LayoutJob::default())),
        }
    }
}

/// Whether egui started its font atlas over since `before` (`None`: nothing
/// seen yet).
pub(crate) fn atlas_was_reset(before: Option<&AtlasState>, now: &AtlasState) -> bool {
    before.is_some_and(|b| !Arc::ptr_eq(&b.marker, &now.marker))
}

/// A measurement of texts, with what it was measured for.
#[derive(Clone)]
struct Measured<K, T> {
    key: K,
    atlas: AtlasState,
    value: T,
}

/// What `measure` gives for `key`, kept in `ctx`'s memory under `id` and
/// measured again when `key` changes or egui starts its font atlas over: new
/// fonts come with a new atlas, and can have a character that was measured as
/// the box drawn for a missing one.
pub(crate) fn measured_once<K, T>(ctx: &Context, id: Id, key: K, measure: impl FnOnce() -> T) -> T
where
    K: PartialEq + Clone + Send + Sync + 'static,
    T: Clone + Send + Sync + 'static,
{
    let atlas = AtlasState::of(ctx);
    if let Some(kept) = ctx.data(|d| d.get_temp::<Measured<K, T>>(id))
        && kept.key == key
        && !atlas_was_reset(Some(&kept.atlas), &atlas)
    {
        return kept.value;
    }
    let value = measure();
    let kept = Measured {
        key,
        atlas,
        value: value.clone(),
    };
    ctx.data_mut(|d| d.insert_temp(id, kept));
    value
}

/// Laid-out texts (the chunks of the activity panel's outputs, the consent
/// dialog's addition), laid out once (an `Arc<Galley>`) and kept while a
/// frame draws them: a big text is not copied, hashed or laid out again
/// every frame.
pub(crate) struct LayoutCache<T, K = (TerminalId, u64)> {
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
    pub(crate) fn begin_frame(&mut self, atlas: impl FnOnce() -> AtlasState) {
        self.frame += 1;
        if !self.map.is_empty() && atlas_was_reset(self.atlas.as_ref(), &atlas()) {
            self.map.clear();
        }
    }

    /// Ends a frame: drops what it did not draw (collapsed, gone, or in a
    /// panel no longer shown), and notes the atlas what is left points into,
    /// while something is cached.
    pub(crate) fn end_frame(&mut self, atlas: impl FnOnce() -> AtlasState) {
        let frame = self.frame;
        self.map.retain(|_, c| c.frame == frame);
        self.atlas = (!self.map.is_empty()).then(atlas);
    }

    /// Entry `id`'s laid-out output: the cached one if `key` is unchanged,
    /// else `layout()`'s.
    pub(crate) fn get_or_layout(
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
    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use witty_platform::conformance::allocations;

    use super::*;
    use crate::test_frame::{FindsNothing, overfill_atlas};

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
        let ctx = Context::default();
        let atlas = || AtlasState::of(&ctx);
        let mut cache: LayoutCache<u32> = LayoutCache::default();
        let mut layouts = 0;
        let mut get = |cache: &mut LayoutCache<u32>, id: u64, k: LayoutKey| {
            *cache.get_or_layout((TerminalId::from(1), id), k, || {
                layouts += 1;
                layouts
            })
        };
        cache.begin_frame(atlas);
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
        cache.end_frame(atlas);
        assert_eq!(cache.len(), 2);

        // Only what a frame drew survives it.
        cache.begin_frame(atlas);
        assert_eq!(get(&mut cache, 7, k), 6);
        cache.end_frame(atlas);
        assert_eq!(cache.len(), 1);
        cache.begin_frame(atlas);
        cache.end_frame(atlas);
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn a_reset_font_atlas_is_noticed() {
        let ctx = Context::default();
        let last: RefCell<Option<AtlasState>> = RefCell::default();
        // One pass drawing `draw`: whether the atlas was reset since the last.
        let pass = |draw: &dyn Fn(&Context)| {
            let mut reset = false;
            let input = egui::RawInput {
                max_texture_side: Some(1024),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                reset = atlas_was_reset(last.borrow().as_ref(), &AtlasState::of(ui.ctx()));
                draw(ui.ctx());
                last.replace(Some(AtlasState::of(ui.ctx())));
            });
            out.textures_delta.clear();
            reset
        };
        let a_few = |ctx: &Context| {
            let text = "zebra".to_owned();
            ctx.fonts_mut(|f| f.layout_no_wrap(text, FontId::default(), Color32::WHITE));
        };
        assert!(!pass(&|_| {}), "nothing seen yet");
        assert!(!pass(&|_| {}), "unchanged");
        assert!(!pass(&a_few), "unchanged");
        assert!(!pass(&a_few), "glyphs added");
        let options = || {
            ctx.global_style_mut(|s| {
                let hinting = &mut s.visuals.text_options.font_hinting;
                *hinting = !*hinting;
            });
        };
        let changes: [(&str, &dyn Fn()); 4] = [
            ("new text options", &options),
            ("new fonts", &|| ctx.set_fonts(crate::chrome::fonts())),
            ("a font provider", &|| {
                ctx.add_font_provider(Arc::new(FindsNothing));
            }),
            ("overfilled", &|| {
                assert!(!pass(&overfill_atlas), "not before the next pass");
            }),
        ];
        for (what, change) in changes {
            change();
            assert!(pass(&a_few), "{what}");
            assert!(!pass(&a_few), "{what}: once");
        }
    }

    #[test]
    fn a_measurement_is_kept_until_its_key_or_the_fonts_change() {
        let ctx = Context::default();
        // Made here: a debug build of egui keeps ids' names behind a lock that
        // a wait for may allocate.
        let id = Id::unique("measured");
        let count = Cell::new(0);
        // One pass measuring for `key`: the count it measured as, and what
        // asking again allocated.
        let pass = |key: u64| {
            let mut got = (0, 0);
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let ask = || {
                    measured_once(ui.ctx(), id, key, || {
                        count.set(count.get() + 1);
                        count.get()
                    })
                };
                ask();
                got = allocations(ask);
            });
            out.textures_delta.clear();
            got
        };
        assert_eq!(pass(1), (1, 0));
        assert_eq!(pass(1), (1, 0), "kept");
        assert_eq!(pass(2), (2, 0), "a new key");
        ctx.add_font_provider(Arc::new(FindsNothing));
        assert_eq!(pass(2), (3, 0), "new fonts");
        assert_eq!(pass(2), (3, 0), "once");
    }

    #[test]
    fn a_reset_font_atlas_empties_the_layout_cache() {
        // Each context has an atlas of its own.
        let (before, after) = (Context::default(), Context::default());
        let old = || AtlasState::of(&before);
        let new = || AtlasState::of(&after);
        let mut cache: LayoutCache<u32> = LayoutCache::default();
        let mut layouts = 0;
        let mut get = |cache: &mut LayoutCache<u32>| {
            *cache.get_or_layout((TerminalId::from(1), 1), key(1, 300.0), || {
                layouts += 1;
                layouts
            })
        };
        cache.begin_frame(old);
        assert_eq!(get(&mut cache), 1);
        cache.end_frame(old);
        // The same atlas: kept.
        cache.begin_frame(old);
        assert_eq!(cache.len(), 1);
        assert_eq!(get(&mut cache), 1);
        cache.end_frame(old);
        // egui cleared its atlas: the old galley points into it.
        cache.begin_frame(new);
        assert_eq!(cache.len(), 0);
        assert_eq!(get(&mut cache), 2, "laid out again");
        cache.end_frame(new);
        // With nothing cached, the atlas is not even read.
        cache.begin_frame(new);
        cache.end_frame(new);
        cache.begin_frame(|| panic!("read with nothing cached"));
        cache.end_frame(|| panic!("read with nothing cached"));
    }
}
