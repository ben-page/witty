//! The chrome's texts, each laid out once and its galley kept for as long as
//! every frame draws it.
//!
//! # Why not egui's own cache
//! `Painter::text` finds a text it drew in the last pass in egui's galley
//! cache, which saves the layout. It does not save the question: every call
//! copies the text into a `String` and puts it in a `LayoutJob`, two
//! allocations, only to hash them. Here a text is hashed where it lies, so a
//! kept text allocates nothing.
//!
//! # The ink is not in the key
//! The ink is in egui's key, so one text in two inks is two layouts there.
//! Here a text is laid out in `Color32::PLACEHOLDER`, which the painter
//! replaces with the ink it is painted in: a hover changes no layout.
//!
//! # What is kept
//! What the last frame drew, and no more: [`end_frame`] drops the rest. A
//! text drawn outside a [`begin_frame`] and [`end_frame`] pair (a component's
//! test) is laid out and kept the same way; nothing is dropped then.
//!
//! # Why a kept galley never outlives its atlas
//! A galley holds its glyphs' places in egui's font atlas, so it must go when
//! egui rebuilds the atlas. egui does that as a pass begins, or when fonts
//! are added in a pass that has laid out no text yet, and empties its own
//! galley cache each time. [`AtlasState`] holds a galley of that cache, so it
//! differs after every rebuild. The order in a frame does the rest:
//!
//! - [`begin_frame`] comes after anything that can install fonts in this
//!   pass, and before the first kept text: the atlas it looks at is the one
//!   the whole pass draws with.
//! - [`end_frame`] comes after the last kept text: what the frame drew is
//!   kept, and the atlas it notes is the one those galleys point into.
//!
//! The window's frame runs once in each pass, so a frame of two passes is two
//! such pairs.
//!
//! An atlas that fills up within a pass is not rebuilt until the next one
//! begins. Until then it writes new glyphs over old ones, so a text laid out
//! before may show another's glyphs: a kept one, and egui's own as well.
//!
//! # Locks
//! The store has its own lock, held while a text is laid out, which locks the
//! context. Nothing locks them the other way round: the context is locked
//! only to fetch the store, and let go before the store is locked.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use egui::mutex::Mutex;
use egui::{Align2, Color32, Context, FontId, Galley, Id, Painter, Pos2, Rect};

use crate::galley_cache::{AtlasState, LayoutCache, LayoutKey};

#[cfg(test)]
mod tests;

/// A text cut to a room: its galley, its width as the cut counts it, and
/// whether anything was cut.
#[derive(Clone)]
pub(crate) struct CutText {
    /// What is shown, laid out.
    pub galley: Arc<Galley>,
    /// The sum of the shown characters' widths, as the cut measured them.
    pub width: f32,
    /// Whether some of the whole text is left out.
    pub cut: bool,
}

/// The kept texts, by a 64-bit hash of everything that makes one. The text
/// itself is not compared: of two with one hash, in one font, room and scale,
/// both would show the first one's text while both are drawn. egui's own
/// galley cache makes the same trade.
type Store = Arc<Mutex<LayoutCache<CutText, u64>>>;

/// The context's store. The context is locked only to clone the `Arc`.
fn store(ctx: &Context) -> Store {
    ctx.data_mut(|d| Arc::clone(d.get_temp_mut_or_default::<Store>(Id::NULL)))
}

/// Starts a frame: drops every kept text if egui rebuilt its font atlas
/// since [`end_frame`] (see the module doc).
pub(crate) fn begin_frame(ctx: &Context) {
    store(ctx).lock().begin_frame(|| AtlasState::of(ctx));
}

/// Ends a frame: drops what it did not draw, and notes the atlas (see the
/// module doc).
pub(crate) fn end_frame(ctx: &Context) {
    store(ctx).lock().end_frame(|| AtlasState::of(ctx));
}

/// What a kept text is made from; a part of its hash, so two kinds do
/// not share an entry.
#[derive(Hash)]
enum Kind {
    /// The text itself, whole.
    Whole,
    /// A caller's key for a text it builds.
    Keyed,
    /// The text, cut to a room.
    Cut,
    /// A caller's key for a text it builds, cut to a room.
    KeyedCut,
    /// A caller's key for a text it builds, wrapped at a room.
    Wrapped,
}

/// The kept text of `kind` and `key` in `font`, cut to or wrapped at `room`
/// (infinite: neither): the store's, or `make`'s, whose text, width and cut are laid out and
/// kept.
fn kept(
    ctx: &Context,
    kind: Kind,
    key: impl Hash,
    font: &FontId,
    room: f32,
    make: impl FnOnce() -> (String, Option<f32>, bool),
) -> CutText {
    let ppp = ctx.pixels_per_point();
    let wrap = if matches!(kind, Kind::Wrapped) {
        room
    } else {
        f32::INFINITY
    };
    let mut id = DefaultHasher::new();
    (kind, key, font, room.to_bits(), ppp.to_bits()).hash(&mut id);
    let layout_key = LayoutKey {
        fetch: 0,
        wrap_width: room,
        ppp,
        font: font.clone(),
        color: Color32::PLACEHOLDER,
    };
    store(ctx)
        .lock()
        .get_or_layout(id.finish(), layout_key, || {
            let (text, width, cut) = make();
            let galley = ctx.fonts_mut(|f| f.layout_delayed_color(text, font.clone(), wrap));
            CutText {
                width: width.unwrap_or(galley.size().x),
                galley,
                cut,
            }
        })
        .clone()
}

/// `text` in `font`, whole: laid out once, then kept.
pub(crate) fn text(ctx: &Context, text: &str, font: &FontId) -> Arc<Galley> {
    let make = || (text.to_owned(), None, false);
    kept(ctx, Kind::Whole, text, font, f32::INFINITY, make).galley
}

/// For a text that must be built (a count): `make` runs only when it is not
/// kept. `key` names the text: equal keys in one font show one text. `make`
/// must not call this module: the store is locked.
pub(crate) fn keyed(
    ctx: &Context,
    key: impl Hash,
    font: &FontId,
    make: impl FnOnce() -> String,
) -> Arc<Galley> {
    let make = || (make(), None, false);
    kept(ctx, Kind::Keyed, key, font, f32::INFINITY, make).galley
}

/// `text` in `font` cut to `room` points, each character `glyph` wide
/// ([`crate::elide::elide_into`]). `glyph` is `font`'s widths, so it is no
/// part of the key; it must not call this module: the store is locked.
pub(crate) fn cut(
    ctx: &Context,
    text: &str,
    font: &FontId,
    room: f32,
    glyph: impl Fn(char) -> f32,
) -> CutText {
    let make = || cut_to(text, room, &glyph);
    kept(ctx, Kind::Cut, text, font, room, make)
}

/// [`cut`] for a text that must be built, `key` and `make` as [`keyed`]'s.
pub(crate) fn keyed_cut(
    ctx: &Context,
    key: impl Hash,
    font: &FontId,
    room: f32,
    glyph: impl Fn(char) -> f32,
    make: impl FnOnce() -> String,
) -> CutText {
    let make = || cut_to(&make(), room, &glyph);
    kept(ctx, Kind::KeyedCut, key, font, room, make)
}

/// `text` cut to `room`, for [`kept`]: what is shown, its width and whether
/// anything was cut.
fn cut_to(text: &str, room: f32, glyph: &impl Fn(char) -> f32) -> (String, Option<f32>, bool) {
    let mut shown = String::new();
    let cut = crate::elide::elide_into(text, room, glyph, &mut shown);
    let width = shown.chars().map(glyph).sum();
    (shown, Some(width), cut)
}

/// [`keyed`], wrapped at `width` points.
pub(crate) fn wrapped(
    ctx: &Context,
    key: impl Hash,
    font: &FontId,
    width: f32,
    make: impl FnOnce() -> String,
) -> Arc<Galley> {
    let make = || (make(), None, false);
    kept(ctx, Kind::Wrapped, key, font, width, make).galley
}

/// `Painter::text` for a kept text: the same rect, the same result.
pub(crate) fn paint(
    p: &Painter,
    pos: Pos2,
    align: Align2,
    text: &str,
    font: &FontId,
    ink: Color32,
) -> Rect {
    paint_galley(p, pos, align, self::text(p.ctx(), text, font), ink)
}

/// Paints a kept `galley` in `ink` with its `align` point at `pos`, as
/// `Painter::text` places a text; returns where.
pub(crate) fn paint_galley(
    p: &Painter,
    pos: Pos2,
    align: Align2,
    galley: Arc<Galley>,
    ink: Color32,
) -> Rect {
    let rect = align.anchor_size(pos, galley.size());
    p.galley(rect.min, galley, ink);
    rect
}

/// How many texts are kept.
#[cfg(test)]
pub(crate) fn len(ctx: &Context) -> usize {
    store(ctx).lock().len()
}
