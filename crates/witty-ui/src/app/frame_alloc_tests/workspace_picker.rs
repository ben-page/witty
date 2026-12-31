//! The workspace picker at the tab bar's start: its name, measured and cut, and its arrow.

use egui::{FullOutput, Rect, Shape};
use witty_config::WindowMode;
use witty_protocol::{WireName, WorkspaceId, WorkspaceSummary};

use super::{chrome_app, frame_cost, long_name, step};
use crate::app::ClientApp;
use crate::app::test_support::shapes;

/// A settled window in window mode `mode` whose workspace is named `name`.
fn window(mode: WindowMode, name: &str) -> ClientApp {
    chrome_app(2, name, |app| {
        app.settings.get_mut().workspaces.window_mode = mode;
    })
}

#[test]
fn the_picker_costs_no_allocation() {
    crate::test_frame::isolated(|| {
        let hidden = frame_cost(&mut chrome_app(2, "api", |app| {
            app.settings.get_mut().workspaces.hide_single_switcher = true;
        }));
        let long = long_name();
        let costs = [
            (WindowMode::Window, "api"),
            (WindowMode::Single, "api"),
            (WindowMode::Single, &long),
            (WindowMode::Switcher, "api"),
            (WindowMode::Switcher, &long),
        ]
        .map(|(mode, name)| (mode, name.len(), frame_cost(&mut window(mode, name))));
        for (mode, len, cost) in costs {
            assert_eq!(cost, hidden, "{mode:?}, {len} characters: {costs:?}");
        }
    });
}

/// What the picker shows: where it is, and each of its texts (the name, the arrow), where it is
/// and the scale it is laid out at.
#[derive(Debug, PartialEq)]
struct Picker {
    rect: Rect,
    texts: Vec<(String, Rect, f32)>,
}

fn picker(app: &ClientApp, out: &FullOutput) -> Picker {
    let all = shapes(out);
    let rect = all.iter().find_map(|s| match s {
        Shape::Rect(r) if r.fill == app.chrome.picker => Some(r.rect),
        _ => None,
    });
    let rect = rect.expect("the picker is drawn");
    let text = |s: &&Shape| match s {
        Shape::Text(t) if rect.contains(t.pos) => {
            let at = t.galley.rect.translate(t.pos.to_vec2());
            Some((t.galley.text().to_owned(), at, t.galley.pixels_per_point))
        }
        _ => None,
    };
    let texts: Vec<_> = all.iter().filter_map(text).collect();
    assert_eq!(texts.len(), 2, "the name, the arrow: {texts:?}");
    Picker { rect, texts }
}

/// Shows workspace `id`, named `name`, in `app`'s window, as the server's list and view name it.
fn show(app: &mut ClientApp, id: u64, name: &str) {
    let mut ws = app.mirror.workspace().cloned().expect("a workspace");
    ws.id = WorkspaceId::from(id);
    ws.name = WireName::cut(name);
    let listed = WorkspaceSummary {
        id: ws.id,
        name: ws.name.clone(),
        shown: true,
        ..WorkspaceSummary::default()
    };
    app.set_workspaces(vec![listed]);
    app.show(ws);
}

/// What the next frame of `app` shows of its picker.
fn next_picker(app: &mut ClientApp) -> Picker {
    let out = step(app, Vec::new());
    picker(app, &out)
}

/// Zooms the interface by `scale` from the next frame, and in the settings, which each frame follows.
fn zoom(app: &mut ClientApp, scale: f32) {
    app.settings.get_mut().ui_font_size_px = witty_config::DEFAULT_UI_FONT_SIZE * scale;
    app.ctx.set_zoom_factor(scale);
}

#[test]
fn the_picker_follows_its_name_and_font() {
    let long = long_name();
    for (what, id, name, scale) in [
        ("a rename", 1, "a longer name", 1.0),
        ("a rename past the cap", 1, &long, 1.0),
        ("another workspace", 2, "docs", 1.0),
        ("a zoom", 1, "api", 1.5),
    ] {
        let mut app = window(WindowMode::Switcher, "api");
        show(&mut app, 1, "api");
        let before = next_picker(&mut app);
        show(&mut app, id, name);
        zoom(&mut app, scale);
        let changed = next_picker(&mut app);
        assert_ne!(changed, before, "{what} shows in its first frame");
        let mut started = chrome_app(2, name, |app| {
            app.settings.get_mut().workspaces.window_mode = WindowMode::Switcher;
            zoom(app, scale);
        });
        assert_eq!(changed, next_picker(&mut started), "{what}");
    }
}
