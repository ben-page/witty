//! The settings dialog's look in the chrome's style: the pane is a rounded
//! well inset from the dialog's edge, its rows padded inside it; Save, a
//! switch that is on and the selected segment take the accent; the selected
//! category is a bordered pill; drop-downs and numbers are fields; a scope
//! pill's text reads on the well.

use egui::epaint::RectShape;
use egui::{Color32, Event, FullOutput, Rect, Shape, Stroke};
use witty_config::{Category, SettingValue, Settings, ShortcutOwner, entry};

use super::super::draw::WELL_PAD;
use super::super::row_look::{DOT_GAP, DOT_W};
use super::{big, click, control, dialog_with, pane_left, texts};
use crate::app::dialog_frame::PAD;
use crate::app::test_support::{button, dialog_rect, shapes, text, window};
use crate::app::{ClientApp, Dialog};
use crate::chrome::{EDGE_W, MIN_CONTRAST, contrast32};
use crate::settings_dialog::draft::Draft;
use crate::settings_dialog::shortcuts::{action_groups, owner_name};

/// An app in the chrome's style with `dialog` open, shown for a few passes.
fn styled(dialog: Dialog) -> (ClientApp, FullOutput) {
    let mut app = ClientApp::for_test();
    crate::chrome::apply_style(&app.ctx, &app.chrome);
    assert!(app.open_dialog(dialog));
    let out = app.show_dialog(big(), 8, Vec::new());
    (app, out)
}

/// A dialog showing `category`'s page, with `edit` applied to its draft.
fn page(category: Category, edit: impl FnOnce(&mut Draft)) -> Dialog {
    dialog_with(Settings::default(), |d| {
        d.category = category;
        edit(&mut d.draft);
    })
}

/// The rect shape drawn exactly at `rect`.
fn drawn_at(out: &FullOutput, rect: Rect) -> &RectShape {
    shapes(out)
        .into_iter()
        .find_map(|s| match s {
            Shape::Rect(r) if r.rect == rect => Some(r),
            _ => None,
        })
        .unwrap_or_else(|| panic!("a rect is drawn at {rect:?}"))
}

/// The colour the text `label` is drawn in.
fn text_color(out: &FullOutput, label: &str) -> Color32 {
    shapes(out)
        .into_iter()
        .find_map(|s| match s {
            Shape::Text(t) if t.galley.text() == label => {
                Some(t.override_text_color.unwrap_or_else(|| {
                    let own = t.galley.job.sections[0].format.color;
                    if own == Color32::PLACEHOLDER {
                        t.fallback_color
                    } else {
                        own
                    }
                }))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{label:?} is drawn"))
}

/// The well: the rounded rect filled in `well` behind the page's rows.
fn the_well(app: &ClientApp, out: &FullOutput) -> RectShape {
    let well = app.chrome.well;
    shapes(out)
        .into_iter()
        .find_map(|s| match s {
            Shape::Rect(r) if r.fill == well && r.rect.width() > 200.0 => Some(r.clone()),
            _ => None,
        })
        .expect("the pane is drawn on a well")
}

#[test]
fn the_settings_pane_sits_in_the_well() {
    let (app, out) = styled(page(Category::Appearance, |_| {}));
    let d = dialog_rect(&app);
    let well = the_well(&app, &out);
    let first = "Colour scheme";
    let (_, label) = text(&out, first);
    let ctl = control(&out, first);
    assert!(well.rect.contains_rect(label), "{well:?} {label:?}");
    assert!(well.rect.contains_rect(ctl), "{well:?} {ctl:?}");
    assert!(well.corner_radius.nw > 0, "rounded: {well:?}");
    // The sidebar stays on the dialog fill.
    assert!(well.rect.left() >= pane_left(&app) - 0.5, "{well:?}");
    // Inset from the dialog's edges, above the buttons.
    assert!(well.rect.top() - d.top() >= PAD - 0.5, "{well:?} in {d:?}");
    assert!(
        d.right() - well.rect.right() >= PAD - 0.5,
        "{well:?} in {d:?}"
    );
    let save = button(&out, "Save");
    assert!(well.rect.bottom() < save.top(), "{well:?} {save:?}");
}

#[test]
fn a_page_that_fits_keeps_its_rows_clear_of_the_well_s_edge() {
    // The Workspaces page fits: no bar, and nothing in the well comes
    // nearer its edge than the padding.
    let (app, out) = styled(page(Category::Workspaces, |_| {}));
    let well = the_well(&app, &out).rect;
    let track = app.chrome.scroll_track;
    let inner = well.shrink(f32::from(WELL_PAD) - 0.5);
    let mut seen = 0;
    for s in shapes(&out) {
        let r = match s {
            Shape::Rect(r) if r.fill == track => panic!("the page fits: no bar {r:?}"),
            Shape::Rect(r) if r.rect != well => r.rect,
            Shape::Text(t) => t.galley.rect.translate(t.pos.to_vec2()),
            _ => continue,
        };
        // What is drawn on the well, not the window and dialog under it.
        if well.intersects(r) && !r.contains_rect(well) {
            assert!(inner.contains_rect(r), "{r:?} inside {inner:?}");
            seen += 1;
        }
    }
    assert!(seen > 4, "the page's rows are drawn: {seen}");
    let ctl = control(&out, "A workspace per repository");
    let gap = well.right() - ctl.right();
    assert!(
        (gap - f32::from(WELL_PAD)).abs() < 0.5,
        "a control's right edge sits the padding from the well's: {gap}"
    );
}

#[test]
fn save_is_the_accent_and_cancel_is_not() {
    let (app, out) = styled(page(Category::Appearance, |_| {}));
    let c = app.chrome;
    let save = drawn_at(&out, button(&out, "Save"));
    assert_eq!(save.fill, c.accent, "Save");
    assert_eq!(text_color(&out, "Save"), c.accent_text);
    for neutral in ["Cancel", "Open config.toml"] {
        let b = drawn_at(&out, button(&out, neutral));
        assert_ne!(b.fill, c.accent, "{neutral}");
        assert_eq!(b.fill, c.button, "{neutral}");
    }
}

#[test]
fn a_switch_that_is_on_is_the_accent() {
    let key = entry("workspaces.auto_per_repo").expect("entry");
    let label = "A workspace per repository";
    for on in [true, false] {
        let (app, out) = styled(page(Category::Workspaces, |d| {
            d.set(key, SettingValue::Bool(on));
        }));
        let track = drawn_at(&out, control(&out, label));
        if on {
            assert_eq!(track.fill, app.chrome.accent, "on");
        } else {
            assert_ne!(track.fill, app.chrome.accent, "off");
        }
    }
}

#[test]
fn the_selected_segment_is_the_accent_in_a_bordered_trough() {
    let (app, out) = styled(page(Category::Workspaces, |_| {}));
    let c = app.chrome;
    // The default, Freeform, is selected.
    let at = button(&out, "Freeform");
    let selected = drawn_at(&out, at);
    assert_eq!(selected.fill, c.accent);
    assert_eq!(text_color(&out, "Freeform"), c.accent_text);
    assert_ne!(text_color(&out, "Single window"), c.accent_text);
    // The trough: the smallest rect around the selected segment.
    let trough = shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Rect(r) if r.rect.contains_rect(at) && r.rect != at => Some(r),
            _ => None,
        })
        .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
        .expect("the segments sit in a trough");
    assert_eq!(trough.fill, c.field);
    assert_eq!(trough.stroke, Stroke::new(EDGE_W, c.field_edge));
}

#[test]
fn the_selected_category_has_a_border() {
    let (app, out) = styled(page(Category::Appearance, |_| {}));
    let c = app.chrome;
    let pane = pane_left(&app);
    let pills: Vec<&RectShape> = shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            // The pills, not the Open config.toml button under them.
            Shape::Rect(r)
                if r.rect.right() < pane && r.fill == c.button && r.rect.width() > 150.0 =>
            {
                Some(r)
            }
            _ => None,
        })
        .collect();
    assert_eq!(pills.len(), 1, "one selected pill: {pills:?}");
    let name = shapes(&out)
        .into_iter()
        .find_map(|s| match s {
            Shape::Text(t) if t.galley.text() == "Appearance" && t.pos.x < pane => {
                Some(t.galley.rect.translate(t.pos.to_vec2()))
            }
            _ => None,
        })
        .expect("the sidebar names Appearance");
    assert!(pills[0].rect.contains_rect(name), "{pills:?} {name:?}");
    assert_eq!(pills[0].stroke, Stroke::new(EDGE_W, c.button_edge));
}

#[test]
fn drop_downs_and_numbers_are_fields() {
    let (app, out) = styled(page(Category::Appearance, |_| {}));
    let c = app.chrome;
    let edge = Stroke::new(EDGE_W, c.field_edge);
    for label in ["Colour scheme", "Font size"] {
        let r = drawn_at(&out, control(&out, label));
        assert_eq!((r.fill, r.stroke), (c.field, edge), "{label}");
    }
}

#[test]
fn the_longest_tab_slider_s_number_is_a_field() {
    let (app, out) = styled(page(Category::TabsAndWindows, |_| {}));
    let c = app.chrome;
    let r = drawn_at(&out, control(&out, "Longest tab"));
    assert_eq!(
        (r.fill, r.stroke),
        (c.field, Stroke::new(EDGE_W, c.field_edge))
    );
}

#[test]
fn a_slider_s_number_selects_its_text_in_strong() {
    // Its selection is `active`, the rail's fill, on which `highlight_text`
    // does not read on every scheme; `strong` is guarded there.
    let (mut app, out) = styled(page(Category::TabsAndWindows, |_| {}));
    let c = app.chrome;
    let number = control(&out, "Longest tab");
    // A click types into it, with all of it selected.
    click(&mut app, big(), number.center());
    let out = app.show_dialog(big(), 1, Vec::new());
    let inks: Vec<Color32> = shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t) if number.contains(t.visual_bounding_rect().center()) => Some(t),
            _ => None,
        })
        .flat_map(|t| &t.galley.rows)
        .flat_map(|r| r.visuals.mesh.vertices.iter().map(|v| v.color))
        .collect();
    assert!(inks.contains(&c.active), "the text is selected: {inks:?}");
    let text: Vec<_> = inks.into_iter().filter(|i| *i != c.active).collect();
    assert_ne!(text, []);
    assert!(text.iter().all(|i| *i == c.strong), "{text:?}");
}

#[test]
fn a_number_is_a_field_under_the_pointer_and_typed_into() {
    let (mut app, out) = styled(page(Category::Appearance, |_| {}));
    let c = app.chrome;
    let at = control(&out, "Font size");
    // The number's frame: the field-filled rect on its line.
    let frame = |out: &FullOutput| {
        shapes(out)
            .into_iter()
            .find_map(|s| match s {
                Shape::Rect(r)
                    if r.rect.intersects(at)
                        && r.rect.height() < 2.0 * at.height()
                        && r.fill == c.field =>
                {
                    Some(r.stroke)
                }
                _ => None,
            })
            .expect("the number is drawn in the field fill")
    };
    let hovered = app.show_dialog(big(), 2, vec![Event::PointerMoved(at.center())]);
    assert_eq!(
        frame(&hovered),
        Stroke::new(EDGE_W, c.field_edge),
        "hovered"
    );
    // Typing, the pointer moved off it: egui's focus outline, as on every
    // text field.
    click(&mut app, big(), at.center());
    let away = vec![
        Event::PointerMoved(egui::pos2(5.0, 5.0)),
        Event::Text("2".to_owned()),
    ];
    let typing = app.show_dialog(big(), 1, away);
    let focus = app.ctx.global_style().visuals.selection.stroke;
    assert_eq!(frame(&typing), focus, "typed into");
}

#[test]
fn an_overflowing_page_keeps_its_bar_inside_the_well() {
    // A window too short for the page: the bar shows inside the well's
    // padding, one clearance from the rows.
    let mut app = ClientApp::for_test();
    crate::chrome::apply_style(&app.ctx, &app.chrome);
    let room = app.ctx.global_style().spacing.scroll.allocated_width();
    assert!(app.open_dialog(page(Category::Appearance, |_| {})));
    let out = app.show_dialog(window(1600.0, 400.0), 8, Vec::new());
    let well = the_well(&app, &out).rect;
    // The pane's bar is the rightmost: the sidebar's own bar, when its
    // pills overflow too, sits left of the well.
    let track = shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Rect(r) if r.fill == app.chrome.scroll_track => Some(r.rect),
            _ => None,
        })
        .max_by(|a, b| a.right().total_cmp(&b.right()))
        .expect("the pane overflows and shows its bar");
    assert!(well.contains_rect(track), "{track:?} in {well:?}");
    let pad = well.right() - track.right();
    assert!((pad - f32::from(WELL_PAD)).abs() < 0.5, "{pad}");
    let ctl = control(&out, "Colour scheme");
    let clear = track.right() - ctl.right();
    assert!(ctl.right() <= track.left(), "{ctl:?} clear of {track:?}");
    assert!(
        (clear - room).abs() < 0.5,
        "exactly one clearance of {room}: {clear}"
    );
}

#[test]
fn a_scope_pill_reads_on_the_well_on_every_scheme() {
    // The pill's amber text on its faint amber fill, a step from the well.
    for name in witty_config::SCHEME_NAMES {
        let mut app = ClientApp::for_test();
        let mut settings = app.settings.get().clone();
        settings.colors = witty_config::scheme(name).expect("bundled");
        app.on_settings_loaded(settings.clone(), &[]);
        assert!(app.open_dialog(dialog_with(settings, |d| {
            d.category = Category::Terminal;
        })));
        let out = app.show_dialog(big(), 8, Vec::new());
        let (_, at) = text(&out, "new terminals");
        let fill = shapes(&out)
            .into_iter()
            .filter_map(|s| match s {
                Shape::Rect(r) if r.rect.contains_rect(at) => Some(r),
                _ => None,
            })
            .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
            .expect("the pill has a fill")
            .fill;
        // An opaque fill: the well does not show through it.
        assert_eq!(fill.a(), 255, "{name}: {fill:?}");
        let r = contrast32(text_color(&out, "new terminals"), fill);
        assert!(r >= MIN_CONTRAST, "{name}: {r:.2}");
    }
}

#[test]
fn every_page_puts_the_dot_and_the_label_in_one_place() {
    let settings = Settings::default();
    let first = action_groups()[0].actions[0];
    let action = owner_name(ShortcutOwner::Action(first), &settings);
    // Each page: its title, a row's label, and what the page shows.
    let pages = [
        ("Appearance", "Font size", Category::Appearance, false),
        ("Shortcuts", action.as_str(), Category::Shortcuts, false),
        ("‹ Profiles", "Name", Category::Profiles, true),
    ];
    let mut kept_before: Option<f32> = None;
    for (title, label, category, profile) in pages {
        let mut app = ClientApp::for_test();
        assert!(app.open_dialog(dialog_with(settings.clone(), |d| {
            d.category = category;
            if profile {
                d.profile_page = d.draft.profiles().id_at(0);
            }
        })));
        let out = app.show_dialog(big(), 8, Vec::new());
        // The sidebar names the category too: only the pane's text counts.
        let left = pane_left(&app);
        let at = |t: &str| {
            texts(&out)
                .into_iter()
                .find_map(|(s, r)| (s == t && r.left() >= left).then_some(r.left()))
                .unwrap_or_else(|| panic!("{t:?} is drawn in the pane"))
        };
        // The title is in line with the labels, after the dot's column and
        // its gap, at the same place on every page.
        let gap = at(label) - at(title);
        assert!(
            gap.abs() < 0.5,
            "{title}: the label is {gap} from the title"
        );
        let kept = at(label) - left;
        assert!(kept >= DOT_W + DOT_GAP, "{title}: room for the dot: {kept}");
        let want = *kept_before.get_or_insert(kept);
        assert!((kept - want).abs() < 0.5, "{title}: {kept}, not {want}");
    }
}
