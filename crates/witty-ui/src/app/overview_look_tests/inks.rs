//! The Overview's coloured and highlighted text reads on what it is drawn on:
//! status headings and words, notices and the Show menu's chosen filter, on the
//! dark and the light scheme whose colours were worst.

use egui::Event;
use witty_protocol::StatusView;

use super::super::overview_tests::{witty_view, overview_term};
use super::super::test_support::{button, term, text};
use super::*;
use crate::chrome::chrome_colors;

const SCHEMES: [&str; 2] = ["crisp-dark", "solarized-light"];

/// Every status with a marker.
const STATUSES: [StatusView; 6] = [
    StatusView::NeedsYou,
    StatusView::Failed,
    StatusView::Done,
    StatusView::GoneQuiet,
    StatusView::Working,
    StatusView::NewOutput,
];

/// The Overview in the scheme `name`, grouped by `group`: a terminal in each of
/// [`STATUSES`] in one workspace, and a notice.
fn overview_in(name: &str, group: GroupBy) -> ClientApp {
    let mut app = with_overview();
    app.chrome = chrome_colors(&witty_config::scheme(name).expect("a built-in scheme"));
    let mut app = styled(app);
    let mut view = witty_view(&app);
    view.truncated = true;
    let mut n = 0;
    let terminals = STATUSES.map(|s| {
        n += 1;
        overview_term(term(n), s)
    });
    let mut ws = view.workspaces[0].clone();
    let mut tab = ws.tabs[0].clone();
    tab.terminals = terminals.into();
    ws.tabs = [tab].into();
    view.workspaces = [ws].into();
    app.overview_view(view);
    app.overview.as_mut().expect("open").set_group(group);
    app.refresh_overview();
    app.frame(FrameIn::idle().after(0.1));
    app
}

/// How a row is drawn.
#[derive(Clone, Copy, Debug)]
enum Look {
    Rest,
    Hovered,
    /// Selected, with the keys on the list or off it.
    Selected(bool),
}

/// Draws `app` with row `i` in `look` (and no other row hovered or selected).
fn drawn_as(app: &mut ClientApp, i: usize, look: Look) -> FullOutput {
    let rows = app.overview.as_ref().expect("open").rows().len();
    let ov = app.overview.as_mut().expect("open");
    ov.select(if matches!(look, Look::Selected(_)) {
        i
    } else {
        (i + 1) % rows
    });
    assert_eq!(
        ov.selected_row() == ov.rows().get(i),
        matches!(look, Look::Selected(_)),
        "row {i} is selected only for a Selected look: {look:?}"
    );
    let at = match look {
        Look::Selected(false) => KeyboardAt::Toolbar,
        _ => KeyboardAt::List,
    };
    move_keyboard(app, at);
    let pointer = match look {
        Look::Hovered => Event::PointerMoved(row_center(app, i)),
        _ => Event::PointerGone,
    };
    app.frame(FrameIn::new(vec![pointer]).after(0.1))
}

/// Asserts that the text `word` on row `i`, drawn in `look`, reads on the row's
/// fill: the fills under it blended over the sheet's.
#[track_caller]
fn assert_reads(app: &mut ClientApp, i: usize, look: Look, word: &str) {
    let out = drawn_as(app, i, look);
    let row = row_rect(app, i);
    let (galley, at) = shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t) if t.galley.text() == word => {
                Some((t.galley.clone(), t.galley.rect.translate(t.pos.to_vec2())))
            }
            _ => None,
        })
        .find(|(_, r)| row.contains(r.center()))
        .unwrap_or_else(|| panic!("{word:?} is on row {i}"));
    let sheet = frame::layout(AREA, AREA, true).sheet;
    let fill = fills_under(&out, sheet, at.center())
        .into_iter()
        .fold(app.chrome.well, Color32::blend);
    let r = contrast32(galley.job.sections[0].format.color, fill);
    let name = if app.chrome.dark { "dark" } else { "light" };
    assert!(
        r >= MIN_CONTRAST,
        "{name}: {word:?} {look:?} on {fill:?} reads {r:.2}"
    );
}

/// The looks of a row that can be selected.
const LOOKS: [Look; 4] = [
    Look::Rest,
    Look::Hovered,
    Look::Selected(true),
    Look::Selected(false),
];

/// The looks of a row that cannot: a notice, a status heading.
const UNSELECTED: [Look; 2] = [Look::Rest, Look::Hovered];

#[test]
fn a_status_heading_and_word_read() {
    for name in SCHEMES {
        for group in [GroupBy::Status, GroupBy::Workspace] {
            let mut app = overview_in(name, group);
            for status in STATUSES {
                let i = app
                    .overview
                    .as_ref()
                    .expect("open")
                    .rows()
                    .iter()
                    .position(|r| match r {
                        Row::StatusHeader { status: s, .. } => {
                            group == GroupBy::Status && *s == status
                        }
                        Row::Terminal { status: s, .. } => {
                            group == GroupBy::Workspace && *s == status
                        }
                        _ => false,
                    })
                    .unwrap_or_else(|| panic!("{status:?} has a row by {group:?}"));
                let word = crate::status::marker(status).expect("a marker").label;
                let looks = match group {
                    GroupBy::Status => &UNSELECTED[..],
                    GroupBy::Workspace => &LOOKS,
                };
                for &look in looks {
                    assert_reads(&mut app, i, look, word);
                }
            }
        }
    }
}

#[test]
fn a_notice_row_reads() {
    for name in SCHEMES {
        let mut app = overview_in(name, GroupBy::Status);
        let rows = app.overview.as_ref().expect("open").rows();
        let Some(Row::Notice { text, .. }) = rows.first().cloned() else {
            panic!("the first row is the notice: {rows:?}");
        };
        for look in UNSELECTED {
            assert_reads(&mut app, 0, look, &text);
        }
    }
}

#[test]
fn the_show_menus_chosen_filter_reads() {
    for name in SCHEMES {
        let mut app = overview_in(name, GroupBy::Workspace);
        let out = app.frame(FrameIn::idle().after(0.1));
        let at = button(&out, "Show: All").center();
        app.frame(FrameIn::new(vec![Event::PointerMoved(at), primary(at, true)]).after(0.1));
        app.frame(FrameIn::new(vec![primary(at, false)]).after(0.1));
        // Off the menu, and past its fade in.
        let mut out = app.frame(FrameIn::new(vec![Event::PointerGone]).after(0.1));
        for _ in 0..4 {
            out = app.frame(FrameIn::idle().after(0.1));
        }
        let c = app.chrome;
        let chosen = rects(&out)
            .into_iter()
            .find(|r| r.fill == c.highlight && r.rect.width() > 150.0)
            .unwrap_or_else(|| panic!("{name}: the chosen filter's row"))
            .rect;
        let (label, at) = text(&out, "All  6");
        assert!(chosen.contains_rect(at), "{name}: All is chosen");
        let r = contrast32(label.job.sections[0].format.color, c.highlight);
        assert!(r >= MIN_CONTRAST, "{name}: reads {r:.2}");
    }
}
