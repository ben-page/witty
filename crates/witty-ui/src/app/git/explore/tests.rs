//! Headless interactions for tree, changed paths and blame navigation.

use super::*;
use crate::app::test_support::{shapes, text, window};
use crate::test_events::primary;
use egui::{Context, Event, FullOutput, RawInput};
use witty_protocol::review::explore::{
    Anchor, Change, Content, Entry, Files, Format, Line, Origin, Previous, Request, Tree,
};
use witty_protocol::review::{Comparison, NamedPath, Oid, PathKey};
use witty_protocol::{WireText, WireVec};

struct Panel {
    ctx: Context,
    colors: ChromeColors,
    width: f32,
    bare: bool,
}

impl Panel {
    fn new(width: f32) -> Self {
        let ctx = Context::default();
        let colors = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
        crate::chrome::install_fonts(&ctx);
        crate::chrome::apply_style(&ctx, &colors);
        Self {
            ctx,
            colors,
            width,
            bare: false,
        }
    }

    fn frame(&self, p: &Page, events: Vec<Event>) -> (FullOutput, Option<Intent>) {
        let mut result = None;
        let mut out = self.ctx.run_ui(
            RawInput {
                screen_rect: Some(window(self.width, 340.0)),
                events,
                focused: true,
                ..RawInput::default()
            },
            |ui| {
                result = draw(
                    ui,
                    p,
                    &self.colors,
                    self.bare,
                    &mut Lists::default(),
                    1,
                    None,
                );
            },
        );
        out.textures_delta.clear();
        (out, result)
    }

    fn click(&self, p: &Page, label: &str) -> Option<Intent> {
        let (out, _) = self.frame(p, vec![]);
        let center = text(&out, label).1.center();
        self.frame(p, vec![Event::PointerMoved(center)]);
        self.frame(p, vec![primary(center, true)]);
        self.frame(p, vec![primary(center, false)]).1
    }
}

fn path(index: u32, name: &str) -> NamedPath {
    NamedPath {
        key: PathKey { request: 2, index },
        label: WireText::cut(name),
    }
}

fn id(c: &str) -> Oid {
    Oid::cut(c.repeat(40))
}

fn source() -> Content {
    let origin = Origin {
        at: id("b"),
        path: path(2, "then"),
        line: 37,
        author: WireText::cut("Author"),
        summary: WireText::cut("Introduce line"),
        previous: Some(Previous {
            at: id("c"),
            path: path(3, "before"),
        }),
    };
    let mut lines: Vec<_> = (1..=1024)
        .map(|i| Line {
            text: WireText::cut(format!("row {i}")),
            origin: None,
        })
        .collect();
    lines[899].origin = Some(Box::new(origin));
    Content {
        at: id("a"),
        path: path(1, "now"),
        blame: true,
        line: 900,
        expanded: true,
        mode: 0o100_644,
        size: 6000,
        format: Format::Text,
        first: 1,
        total: 1200,
        anchor: Anchor::Requested,
        lines: WireVec::cut(lines),
        incomplete: false,
    }
}

#[test]
fn a_directory_opens_by_handle_and_folder_history_does_not_follow_renames() {
    let panel = Panel::new(300.0);
    let folder = path(1, "src");
    let child = path(2, "src/nested");
    let page = Page::Tree(Tree {
        at: id("a"),
        folder: Some(folder.clone()),
        page: 1,
        more: true,
        entries: [Entry {
            path: child.clone(),
            mode: 0o040_000,
            oid: id("b"),
            size: None,
        }]
        .into(),
        ..Tree::default()
    });
    assert!(matches!(
        panel.click(&page, "nested"),
        Some(Intent::ToggleFolder(key)) if key == child.key
    ));
    assert!(matches!(
        panel.click(&page, "Folder history"),
        Some(Intent::Trace { at, path, follow: false })
            if path == folder && at == id("a")
    ));
    assert!(matches!(
        panel.click(&page, "Previous"),
        Some(Intent::Explore(Request::Tree { page: 0, folder: Some(key), .. }))
            if key == folder.key
    ));
    assert!(matches!(
        panel.click(&page, "Next"),
        Some(Intent::Explore(Request::Tree { page: 2, folder: Some(key), .. }))
            if key == folder.key
    ));
    assert!(matches!(
        panel.click(&page, "Up"),
        Some(Intent::Tree { folder: None, .. })
    ));
}

#[test]
fn a_rename_opens_a_path_restricted_patch_with_both_handles() {
    let panel = Panel::new(770.0);
    let range = Comparison {
        from: Some(id("a")),
        to: id("b"),
        merge_base: true,
    };
    let page = Page::Files(Files {
        range: range.clone(),
        base: Some(id("c")),
        page: 0,
        more: true,
        changes: [Change {
            status: b'R',
            before: 0o100_644,
            after: 0o100_755,
            path: path(1, "new"),
            original: Some(path(2, "old")),
        }]
        .into(),
        incomplete: false,
    });
    assert!(matches!(
        panel.click(&page, "Next"),
        Some(Intent::Explore(Request::Files { range: r, page: 1 }))
            if r == range
    ));
    assert!(matches!(
        panel.click(&page, "old to new"),
        Some(Intent::Patch { path: p, original: Some(o), range: r })
            if p == path(1, "new") && o == path(2, "old") && r == range
    ));
}

#[test]
fn parent_blame_reveals_the_original_line_and_path_without_drawing_all_rows() {
    for width in [310.0, 810.0] {
        let panel = Panel::new(width);
        let page = Page::Content(source());
        let (out, _) = panel.frame(&page, vec![]);
        text(&out, "row 900");
        assert!(shapes(&out).len() < 300);
        assert!(matches!(
            panel.click(&page, "Parent"),
            Some(Intent::Explore(Request::Parent {
                at, path: p, source, source_path, line: 37, expanded: true
            })) if at == id("c") && p == path(3, "before").key
                && source == id("b") && source_path == path(2, "then").key
        ));
        assert!(matches!(
            panel.click(&page, "Commit"),
            Some(Intent::Inspect(at))
                if at == id("b")
        ));
        assert!(matches!(
            panel.click(&page, "Next"),
            Some(Intent::Explore(Request::Content { line: 1025, path: p, .. }))
                if p == path(1, "now").key
        ));
    }
}

#[test]
fn the_editor_uses_the_selected_file_and_line_even_when_the_origin_differs() {
    let panel = Panel::new(810.0);
    let page = Page::Content(source());
    assert!(matches!(
        panel.click(&page, "Edit working file"),
        Some(Intent::Editor { path: p, line: Some(900) })
            if p == path(1, "now").key
    ));
    panel.click(&page, "901");
    assert!(matches!(
        panel.click(&page, "Edit working file"),
        Some(Intent::Editor { path: p, line: Some(901) })
            if p == path(1, "now").key
    ));
}

#[test]
fn a_bare_image_has_a_description_and_no_editor() {
    let mut panel = Panel::new(315.0);
    panel.bare = true;
    let page = Page::Content(Content {
        lines: WireVec::default(),
        format: Format::Image,
        ..source()
    });
    let (out, _) = panel.frame(&page, vec![]);
    text(&out, "Image preview unavailable");
    assert!(
        !shapes(&out)
            .iter()
            .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == "Edit working file"))
    );
}

fn type_line(panel: &Panel, page: &Page, line: &str) -> Option<Intent> {
    use crate::test_events::{click_at, press_with, tap};
    let (out, _) = panel.frame(page, vec![]);
    let point = text(&out, "Line").1.right_center() + egui::vec2(24.0, 0.0);
    panel.frame(page, click_at(point));
    panel.frame(
        page,
        vec![
            press_with(egui::Key::A, egui::Modifiers::COMMAND),
            Event::Text(line.into()),
        ],
    );
    panel.frame(page, tap(egui::Key::Enter)).1
}

#[test]
fn a_jump_scrolls_locally_and_requests_a_different_page_only_when_needed() {
    let panel = Panel::new(800.0);
    let page = Page::Content(source());
    assert!(type_line(&panel, &page, "53").is_none());
    let (out, _) = panel.frame(&page, vec![]);
    text(&out, "row 53");
    assert!(type_line(&panel, &page, "1201").is_none());
    assert!(matches!(
        type_line(&panel, &page, "1100"),
        Some(Intent::Explore(Request::Content {
            at, path: p, line: 1100, blame: true, expanded: true
        })) if at == id("a") && p == path(1, "now").key
    ));
}

#[test]
fn returning_from_a_parent_restores_the_line_but_uses_the_fresh_path_handle() {
    let panel = Panel::new(780.0);
    let page = Page::Content(source());
    panel.click(&page, "901");
    let parent = Page::Content(Content {
        at: id("b"),
        path: path(2, "then"),
        line: 37,
        anchor: Anchor::Nearest,
        ..source()
    });
    let (out, _) = panel.frame(&parent, vec![]);
    text(&out, "row 37");
    text(&out, "Nearest parent line");
    let restored = Page::Content(Content {
        path: path(10, "now"),
        ..source()
    });
    let (out, _) = panel.frame(&restored, vec![]);
    text(&out, "row 901");
    assert!(matches!(
        panel.click(&restored, "Edit working file"),
        Some(Intent::Editor { path: p, line: Some(901) })
            if p == path(10, "now").key
    ));
}

#[test]
fn the_origin_menu_traces_the_name_in_the_attributed_revision() {
    let panel = Panel::new(740.0);
    let page = Page::Content(source());
    panel.click(&page, "Origin");
    assert!(matches!(
        panel.click(&page, "History at origin"),
        Some(Intent::Trace { at, path: p, follow: true })
            if at == id("b") && p == path(2, "then")
    ));
}

#[test]
fn expanding_a_short_preview_keeps_a_parent_anchor_beyond_its_last_row() {
    let panel = Panel::new(780.0);
    let limited = Page::Content(Content {
        line: 5000,
        total: 1024,
        size: 800_000,
        anchor: Anchor::Limited,
        expanded: false,
        incomplete: true,
        ..source()
    });
    assert!(matches!(
        panel.click(&limited, "Show more"),
        Some(Intent::Explore(Request::Content {
            line: 5000,
            expanded: true,
            blame: true,
            ..
        }))
    ));
}

#[test]
fn selecting_the_source_text_moves_the_editor_and_blame_target() {
    let panel = Panel::new(810.0);
    let mut file = source();
    file.blame = false;
    let page = Page::Content(file);
    panel.click(&page, "row 901");
    assert!(matches!(
        panel.click(&page, "Blame"),
        Some(Intent::Explore(Request::Content {
            line: 901,
            blame: true,
            ..
        }))
    ));
}

#[test]
fn sort_buttons_stay_at_the_bottom_left_while_a_narrow_tree_scrolls() {
    let panel = Panel::new(180.);
    let page = Page::Tree(Tree {
        at: id("a"),
        entries: WireVec::cut(
            (0..60)
                .map(|i| Entry {
                    path: path(i, &format!("row-{i:02}")),
                    mode: 0o100_644,
                    oid: id("b"),
                    size: None,
                })
                .collect(),
        ),
        ..Tree::default()
    });
    let buttons = || {
        ["Ignore case", "Folders first", "Reverse order"].map(|label| {
            panel
                .ctx
                .read_response(egui::Id::unique(("tree-sort", label)))
                .expect(label)
                .rect
        })
    };
    panel.frame(&page, vec![]);
    let (out, _) = panel.frame(&page, vec![]);
    let initial = buttons();
    assert!(
        initial[0].left() < 12. && initial[0].bottom() >= 328.,
        "{initial:?}"
    );
    assert!(
        initial
            .windows(2)
            .all(|r| r[0].right() < r[1].left() && (r[0].top() - r[1].top()).abs() < 0.5)
    );
    let scroll = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0., -2000.),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    };
    panel.frame(
        &page,
        vec![Event::PointerMoved(text(&out, "row-02").1.center()), scroll],
    );
    for _ in 0..20 {
        panel.frame(&page, vec![]);
    }
    let (out, _) = panel.frame(&page, vec![]);
    assert_eq!(buttons(), initial);
    assert!(text(&out, "row-59").1.bottom() <= initial[0].top());
}
