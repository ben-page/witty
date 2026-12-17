//! Kept texts in headless frames, each between [`begin_frame`] and
//! [`end_frame`] as the window's own frame is.

use egui::epaint::{FontsView, TextShape};
use egui::{FontTweak, RawInput, Shape, Ui, pos2, vec2};
use witty_platform::conformance::allocations;

use super::*;
use crate::test_frame::{Drawn, FindsNothing, HeadlessUi, MARKER_GALLEYS, overfill_atlas};

const AT: Pos2 = pos2(100.0, 100.0);
const INK: Color32 = Color32::from_rgb(200, 180, 40);

fn font() -> FontId {
    FontId::proportional(13.0)
}

/// Every character ten points wide.
fn tens(_: char) -> f32 {
    10.0
}

/// A headless window after one empty frame, which loads the fonts.
fn window() -> HeadlessUi {
    let mut ui = HeadlessUi::new(vec2(800.0, 600.0));
    ui.frame(Vec::new(), |_| {});
    ui
}

/// One frame drawing `draw` as the window draws its chrome.
fn frame(ui: &mut HeadlessUi, mut draw: impl FnMut(&mut Ui)) -> Drawn {
    ui.frame(Vec::new(), |ui| {
        begin_frame(ui.ctx());
        draw(ui);
        end_frame(ui.ctx());
    })
}

/// The text shapes `drawn` holds, in paint order.
fn text_shapes(drawn: &Drawn) -> Vec<&TextShape> {
    drawn
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            Shape::Text(t) => Some(t),
            _ => None,
        })
        .collect()
}

/// Where the galley's glyphs are in the font atlas.
fn uvs(galley: &Galley) -> Vec<([u16; 2], [u16; 2])> {
    let glyphs = galley.rows.iter().flat_map(|r| &r.glyphs);
    glyphs.map(|g| (g.uv_rect.min, g.uv_rect.max)).collect()
}

/// `text` as egui lays it out now.
fn fresh(ctx: &Context, text: &str) -> Arc<Galley> {
    ctx.fonts_mut(|f| f.layout_delayed_color(text.to_owned(), font(), f32::INFINITY))
}

#[test]
fn a_kept_text_is_laid_out_once() {
    let mut ui = window();
    let mut last: Option<[Arc<Galley>; 3]> = None;
    for n in 0..3 {
        let settled = n == 2;
        let mut now = None;
        frame(&mut ui, |ui| {
            let (ctx, font) = (ui.ctx(), font());
            let (whole, a) = allocations(|| text(ctx, "a title", &font));
            let (count, b) = allocations(|| {
                keyed(ctx, 7_u32, &font, || {
                    assert_eq!(n, 0, "a kept text is built again");
                    format!("{} waiting", 7)
                })
            });
            let (short, c) = allocations(|| cut(ctx, "a long title", &font, 60.0, tens));
            let painter = ui.painter();
            let ((), d) = allocations(|| {
                paint(painter, AT, Align2::LEFT_TOP, "a title", &font, INK);
            });
            if settled {
                assert_eq!([a, b, c, d], [0; 4], "text, keyed, cut and paint allocate");
            }
            assert_eq!(count.text(), "7 waiting");
            assert_eq!(short.galley.text(), "a lon…");
            now = Some([whole, count, short.galley]);
        });
        let now = now.expect("the frame drew");
        if let Some(last) = &last {
            for (was, is) in last.iter().zip(&now) {
                assert!(Arc::ptr_eq(was, is), "{:?} is laid out again", is.text());
            }
        }
        last = Some(now);
    }
    let left = ui.ctx.fonts(|f: &FontsView<'_>| f.num_galleys_in_cache());
    assert_eq!(left, MARKER_GALLEYS, "texts still laid out through egui");
}

#[test]
fn a_settled_frame_begins_and_ends_without_allocating() {
    let mut ui = window();
    for n in 0..3 {
        ui.frame(Vec::new(), |ui| {
            let ((), begin) = allocations(|| begin_frame(ui.ctx()));
            text(ui.ctx(), "a title", &font());
            let ((), end) = allocations(|| end_frame(ui.ctx()));
            if n == 2 {
                assert_eq!((begin, end), (0, 0));
            }
        });
    }
}

#[test]
fn paint_places_a_text_as_egui_does() {
    const ALIGNS: [egui::Align; 3] = [egui::Align::Min, egui::Align::Center, egui::Align::Max];
    let mut ui = window();
    for text in ["", "×", "tab\u{301}", "中文 👩\u{200D}👩\u{200D}👧", "a\nb"] {
        for font in [font(), crate::chrome::medium(17.5)] {
            for align in ALIGNS.iter().flat_map(|x| ALIGNS.map(|y| Align2([*x, y]))) {
                let at = pos2(100.3, 100.7);
                let mut rects = None;
                let drawn = frame(&mut ui, |ui| {
                    let p = ui.painter();
                    let theirs = p.text(at, align, text, font.clone(), INK);
                    rects = Some((theirs, paint(p, at, align, text, &font, INK)));
                });
                let (theirs, ours) = rects.expect("the frame drew");
                let what = format!("{text:?} {align:?} {font:?}");
                assert_eq!(ours, theirs, "{what}");
                let shapes = text_shapes(&drawn);
                let [theirs, ours] = shapes[..] else {
                    panic!("{what}: {} texts drawn", shapes.len())
                };
                assert_eq!(ours.pos, theirs.pos, "{what}");
                assert_eq!(ours.galley.size(), theirs.galley.size(), "{what}");
                let places = |t: &TextShape| -> Vec<_> {
                    let rows = t.galley.rows.iter();
                    rows.flat_map(|r| r.glyphs.iter().map(|g| (r.pos, g.pos, g.uv_rect)))
                        .collect()
                };
                assert_eq!(places(ours), places(theirs), "{what}");
            }
        }
    }
}

#[test]
fn an_ink_is_not_a_new_layout() {
    let mut ui = window();
    let other = Color32::from_rgb(10, 20, 30);
    let drawn = frame(&mut ui, |ui| {
        for ink in [INK, other] {
            paint(ui.painter(), AT, Align2::LEFT_TOP, "main", &font(), ink);
        }
    });
    let shapes = text_shapes(&drawn);
    let [a, b] = shapes[..] else {
        panic!("{} texts drawn", shapes.len())
    };
    assert!(Arc::ptr_eq(&a.galley, &b.galley), "one layout for two inks");
    let painted = |t: &TextShape| {
        assert_eq!(t.override_text_color, None);
        let own = t.galley.job.sections[0].format.color;
        assert_eq!(own, Color32::PLACEHOLDER, "the layout names no ink");
        t.fallback_color
    };
    assert_eq!((painted(a), painted(b)), (INK, other));
}

#[test]
fn a_font_size_family_room_or_scale_is_a_new_layout() {
    let mut ui = window();
    let mut first = None;
    frame(&mut ui, |ui| {
        let ctx = ui.ctx();
        let base = cut(ctx, "a long title", &font(), 60.0, tens).galley;
        let bigger = cut(ctx, "a long title", &FontId::proportional(15.0), 60.0, tens).galley;
        let medium = cut(
            ctx,
            "a long title",
            &crate::chrome::medium(13.0),
            60.0,
            tens,
        )
        .galley;
        let wider = cut(ctx, "a long title", &font(), 70.0, tens).galley;
        assert!(bigger.size().y > base.size().y, "a size");
        assert_ne!(medium.job.sections[0].format.font_id, font(), "a family");
        assert_eq!((base.text(), wider.text()), ("a lon…", "a long…"), "a room");
        assert_eq!(len(ctx), 4);
        first = Some(base);
    });
    ui.ctx.set_pixels_per_point(2.0);
    // Outside a begin and end pair, so only the key can tell the two apart.
    ui.frame(Vec::new(), |ui| {
        let again = cut(ui.ctx(), "a long title", &font(), 60.0, tens).galley;
        let first = first.as_ref().expect("the first frame drew");
        assert!(!Arc::ptr_eq(first, &again), "a scale");
        assert_eq!(uvs(&again), uvs(&fresh(ui.ctx(), "a lon…")));
    });
    assert_eq!(len(&ui.ctx), 5);
}

#[test]
fn a_keyed_text_is_not_the_plain_text_of_its_key() {
    let mut ui = window();
    frame(&mut ui, |ui| {
        let plain = text(ui.ctx(), "7", &font());
        let built = keyed(ui.ctx(), "7", &font(), || "seven".to_owned());
        assert_eq!((plain.text(), built.text()), ("7", "seven"));
    });
}

/// Keeps a text for two frames in `ui`, then rebuilds the atlas with
/// `rebuild` (before the next frame) or `in_pass` (in it, before
/// [`begin_frame`]). Another text takes the first places in the new
/// atlas, so a text kept from the old one shows other glyphs.
fn rebuilt(ui: &mut HeadlessUi, rebuild: impl FnOnce(&Context), in_pass: impl Fn(&Context)) {
    const KEPT: &str = "File Edit View";
    let mut old = None;
    for _ in 0..2 {
        frame(ui, |ui| old = Some(text(ui.ctx(), KEPT, &font())));
    }
    rebuild(&ui.ctx);
    ui.frame(Vec::new(), |ui| {
        let ctx = ui.ctx();
        in_pass(ctx);
        begin_frame(ctx);
        fresh(ctx, "zebra");
        let kept = text(ctx, KEPT, &font());
        let old = old.as_ref().expect("a text was kept");
        assert_ne!(uvs(old), uvs(&fresh(ctx, KEPT)), "the atlas was rebuilt");
        assert!(!Arc::ptr_eq(old, &kept), "kept from the old atlas");
        assert_eq!(uvs(&kept), uvs(&fresh(ctx, KEPT)));
        end_frame(ctx);
    });
}

#[test]
fn a_rebuilt_atlas_drops_every_kept_text_new_text_options() {
    let flip = |ctx: &Context| {
        ctx.global_style_mut(|s| {
            let hinting = &mut s.visuals.text_options.font_hinting;
            *hinting = !*hinting;
        });
    };
    rebuilt(&mut window(), flip, |_| {});
}

#[test]
fn a_rebuilt_atlas_drops_every_kept_text_new_fonts() {
    let mut fonts = crate::chrome::fonts();
    let inter = fonts
        .font_data
        .get_mut("inter-regular")
        .expect("the chrome's font");
    Arc::make_mut(inter).tweak = FontTweak {
        y_offset: 1.0,
        ..Default::default()
    };
    rebuilt(&mut window(), |ctx| ctx.set_fonts(fonts), |_| {});
}

/// The system's fonts arriving in a frame: egui clears its atlas at once.
#[test]
fn a_rebuilt_atlas_drops_every_kept_text_a_provider_in_the_pass() {
    let add = |ctx: &Context| ctx.add_font_provider(Arc::new(FindsNothing));
    rebuilt(&mut window(), |_| {}, add);
}

#[test]
fn a_rebuilt_atlas_drops_every_kept_text_overfilled() {
    let mut ui = window();
    // The smallest atlas egui makes; later frames keep it.
    let input = RawInput {
        max_texture_side: Some(1024),
        ..Default::default()
    };
    ui.ctx.run_ui(input, |_| {}).textures_delta.clear();
    rebuilt(&mut ui, overfill_atlas, |_| {});
}

#[test]
fn only_what_the_last_frame_drew_is_kept() {
    let mut ui = window();
    for n in 0..1000 {
        frame(&mut ui, |ui| {
            text(ui.ctx(), &format!("title {n}"), &font());
        });
    }
    assert_eq!(len(&ui.ctx), 1);
}

#[test]
fn a_cut_text_says_so() {
    let mut ui = window();
    frame(&mut ui, |ui| {
        for (text, room, shown, is_cut) in [
            ("abcdef", 60.0, "abcdef", false),
            ("abcdefg", 60.0, "abcde…", true),
            ("abc", 0.0, "", true),
            ("", 0.0, "", false),
            ("", 60.0, "", false),
            ("and…", 40.0, "and…", false),
        ] {
            let got = cut(ui.ctx(), text, &font(), room, tens);
            let got = (got.galley.text(), got.width, got.cut);
            #[allow(clippy::cast_precision_loss)] // test: a few characters
            let width = 10.0 * shown.chars().count() as f32;
            assert_eq!(got, (shown, width, is_cut), "{text:?} in {room}");
        }
    });
}

/// Component tests draw without the window's frame: nothing is dropped then.
#[test]
fn a_text_drawn_outside_a_frame_is_kept() {
    let mut ui = window();
    let mut first: Option<Arc<Galley>> = None;
    for _ in 0..3 {
        ui.frame(Vec::new(), |ui| {
            let got = text(ui.ctx(), "a title", &font());
            assert!(first.as_ref().is_none_or(|was| Arc::ptr_eq(was, &got)));
            first = Some(got);
        });
    }
    assert_eq!(len(&ui.ctx), 1);
}
