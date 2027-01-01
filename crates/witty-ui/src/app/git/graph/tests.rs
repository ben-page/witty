//! Exercise the graph in a headless egui context with a synthetic board.
use super::*;
use crate::{
    app::test_support::{shapes, text, window},
    test_events,
    test_frame::{HeadlessUi, assert_reopens_at_its_top},
};
use witty_protocol::review::history::Request;
use witty_protocol::{GitRefKind, GitReference, WireText, WireVec};

fn commit(number: u32) -> GitCommit {
    GitCommit {
        oid: WireText::cut(format!("{number:040x}")),
        subject: WireText::cut(format!("Revision {number}")),
        author: WireText::cut("Test"),
        date: WireText::cut("2024-01-02"),
        ..GitCommit::default()
    }
}

struct Screen {
    ctx: egui::Context,
    data: GitSnapshot,
    h: History,
    page: Option<history::Page>,
    selected: Option<String>,
    width: f32,
}

impl Default for Screen {
    fn default() -> Self {
        Self {
            ctx: egui::Context::default(),
            data: GitSnapshot {
                commits: WireVec::cut((1..=128).map(commit).collect()),
                more_commits: true,
                references: [GitReference {
                    kind: GitRefKind::Branch,
                    name: WireText::cut("topic"),
                    oid: Some(commit(6).oid),
                }]
                .into(),
                ..GitSnapshot::default()
            },
            h: History::default(),
            page: None,
            selected: None,
            width: 840.0,
        }
    }
}

impl Screen {
    fn draw(&mut self, events: Vec<egui::Event>) -> (egui::FullOutput, Option<Intent>) {
        let c = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
        self.draw_with(events, c)
    }

    fn draw_with(
        &mut self,
        events: Vec<egui::Event>,
        c: ChromeColors,
    ) -> (egui::FullOutput, Option<Intent>) {
        let input = egui::RawInput {
            screen_rect: Some(window(self.width, 540.0)),
            events,
            ..egui::RawInput::default()
        };
        let mut action = None;
        let mut out = self.ctx.run_ui(input, |ui| {
            action = draw(
                ui,
                &mut self.h,
                Input {
                    data: &self.data,
                    default_branch: super::super::hosting::HostingState::default()
                        .default_branch(&self.data),
                    page: self.page.as_ref(),
                    selected: self.selected.as_deref(),
                    marked: None,
                    pair: None,
                    reveal: self.selected.is_some(),
                    inspector: super::super::review::Inspector::Commit,
                },
                &write::Context {
                    tab: witty_protocol::TabId(1),
                    data: &self.data,
                    c: &c,
                    generation: 1,
                    selected: None,
                    commit: None,
                    patch: None,
                    home: None,
                },
                &mut write::State::default(),
            )
            .and_then(|a| match a {
                Action::Review(i) => Some(i),
                _ => None,
            });
        });
        out.textures_delta.clear();
        (out, action)
    }

    fn click(&mut self, label: &str) -> Option<Intent> {
        let out = self.draw(Vec::new()).0;
        let pos = text(&out, label).1.center();
        self.draw(vec![egui::Event::PointerMoved(pos)]);
        self.draw(vec![test_events::primary(pos, true)]);
        self.draw(vec![test_events::primary(pos, false)]).1
    }
}

#[test]
fn graph_paints_visible_rows_and_reveals_an_offscreen_selection_by_identity() {
    let mut screen = Screen::default();
    let out = screen.draw(Vec::new()).0;
    text(&out, "Revision 1");
    assert!(
        !shapes(&out)
            .iter()
            .any(|s| matches!(s,egui::Shape::Text(t) if t.galley.text()=="Revision 128"))
    );
    screen.selected = Some(commit(128).oid.into_string());
    text(&screen.draw(Vec::new()).0, "Revision 128");
}

#[test]
fn paging_preserves_the_active_branch_and_search() {
    let mut screen = Screen {
        width: 395.0,
        ..Screen::default()
    };
    assert!(matches!(screen.click("Older"),Some(Intent::History(q)) if q.offset==128));
    let mut q = Request::branch(commit(6).oid);
    q.offset = 128;
    q.filter.author = WireText::cut("Test");
    screen.page = Some(history::Page {
        request: q.clone(),
        commits: [commit(333)].into(),
        ..history::Page::default()
    });
    screen.h.received();
    assert!(
        matches!(screen.click("Newer"),Some(Intent::History(r)) if r.offset==0 && r.filter==q.filter && r.at==q.at)
    );
    text(&screen.draw(Vec::new()).0, "From topic   ·   Author Test");
}

#[test]
fn quick_filter_and_double_click_resolve_the_exact_displayed_commit() {
    let mut screen = Screen::default();
    screen.h.search = "revision 114".into();
    assert!(
        matches!(screen.click("Revision 114"),Some(Intent::Inspect(id)) if id==commit(114).oid)
    );
    assert!(
        matches!(screen.click("Revision 114"),Some(Intent::Tree{at,folder:None}) if at==commit(114).oid)
    );
    screen.h.clear_filter();
    assert_eq!(screen.h.search, "");
    screen.page = Some(history::Page {
        commits: [commit(202)].into(),
        ..history::Page::default()
    });
    screen.h.received();
    assert!(
        matches!(screen.click("Revision 202"),Some(Intent::Inspect(id)) if id==commit(202).oid)
    );
}

#[test]
fn a_ref_pin_is_independent_of_the_filtered_graph_and_selects_the_exact_tip() {
    let mut screen = Screen::default();
    screen.click("Refs");
    screen.click("Pin");
    screen.draw(Vec::new());
    assert!(matches!(screen.click("topic"),Some(Intent::History(q)) if q.at==Some(commit(6).oid)));
    screen.h.clear_filter();
    screen.h.received();
    screen.click("Refs");
    text(&screen.draw(Vec::new()).0, "Unpin");
}

#[test]
fn a_history_search_starts_at_the_first_page_and_preserves_the_chosen_branch() {
    let mut screen = Screen {
        width: 390.0,
        ..Screen::default()
    };
    let mut scope = Request::branch(commit(6).oid);
    scope.offset = 128;
    screen.page = Some(history::Page {
        request: scope,
        commits: [commit(333)].into(),
        ..history::Page::default()
    });
    screen.click("Search history");
    screen.click("Message contains");
    screen.draw(vec![test_events::text("literal [a]")]);
    assert!(
        matches!(screen.click("Search"),Some(Intent::History(q)) if q.offset==0 && q.at==Some(commit(6).oid) && q.filter.message=="literal [a]")
    );
}

#[test]
fn a_wide_graph_keeps_the_subject_readable_in_a_narrow_window() {
    let mut screen = Screen {
        width: 330.0,
        ..Screen::default()
    };
    screen.data.graph = history::Graph {
        lanes: [history::Lane {
            column: 31,
            ..history::Lane::default()
        }]
        .into(),
        width: 32,
        ..history::Graph::default()
    };
    let out = screen.draw(Vec::new()).0;
    assert!(text(&out, "Revision 1").1.right() < screen.width);
}

#[test]
fn a_merge_context_menu_can_compare_against_the_second_parent_on_an_older_page() {
    let mut screen = Screen::default();
    let mut merge = commit(130);
    merge.parents = [commit(131).oid, commit(132).oid].into();
    screen.page = Some(history::Page {
        commits: [merge].into(),
        ..history::Page::default()
    });
    let pos = text(&screen.draw(Vec::new()).0, "Revision 130").1.center();
    screen.draw(vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        screen.draw(vec![test_events::button(
            pos,
            egui::PointerButton::Secondary,
            pressed,
            egui::Modifiers::NONE,
        )]);
    }
    assert!(
        matches!(screen.click("Compare with parent 2"),Some(Intent::Range(r)) if r.to==commit(130).oid && r.from==Some(commit(132).oid) && !r.merge_base)
    );
}

/// The chip containing the label, independent of the row hover/selection fill.
fn chip(out: &egui::FullOutput, label: &str) -> (egui::Rect, egui::Color32, egui::Color32) {
    let rect = crate::app::test_support::button(out, label);
    let fill = shapes(out)
        .into_iter()
        .find_map(|s| match s {
            egui::Shape::Rect(r) if r.rect == rect => Some(r.fill),
            _ => None,
        })
        .expect("chip background");
    let ink = crate::test_frame::ink(
        shapes(out)
            .into_iter()
            .find_map(|s| match s {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t),
                _ => None,
            })
            .unwrap(),
    );
    assert!(crate::chrome::contrast32(ink, fill) >= crate::chrome::MIN_CONTRAST);
    (rect, fill, ink)
}

#[test]
fn history_chips_match_each_lane_and_invert_tags() {
    for scheme in ["crisp-dark", "crisp-light"] {
        let c = crate::chrome::chrome_colors(&witty_config::scheme(scheme).unwrap());
        let mut screen = Screen::default();
        let mut first = commit(1);
        first.refs = WireText::cut("HEAD, main, origin/main, tag: v1");
        let mut second = commit(2);
        second.refs = WireText::cut("fix,one, tag: v2");
        let mut third = commit(3);
        third.refs = WireText::cut("tag: v3");
        screen.data.commits = [first, second, third].into();
        screen.data.graph = history::Graph {
            lanes: [0, 2, 1]
                .map(|color| history::Lane {
                    color,
                    outgoing: [(0, 0, color)].into(),
                    ..Default::default()
                })
                .into(),
            width: 1,
            ..Default::default()
        };
        let out = screen.draw_with(Vec::new(), c).0;
        let line = |subject| {
            let y = text(&out, subject).1.center().y;
            shapes(&out)
                .into_iter()
                .find_map(|s| match s {
                    egui::Shape::LineSegment { points, stroke }
                        if (points[0].y - y).abs() < 1. && points[1].y > y =>
                    {
                        Some(stroke.color)
                    }
                    _ => None,
                })
                .expect("graph line")
        };
        let mut right = 0.;
        for label in ["HEAD", "main", "origin/main", "v1"] {
            let (rect, fill, _) = chip(&out, label);
            assert!(rect.left() > right);
            right = rect.right();
            assert_eq!(
                fill,
                if label == "v1" {
                    c.accent_text
                } else {
                    line("Revision 1")
                }
            );
        }
        assert!(right < text(&out, "Revision 1").1.left());
        assert_ne!(line("Revision 1"), line("Revision 2"));
        assert_eq!(chip(&out, "fix,one").1, line("Revision 2"));
        for (tag, subject) in [
            ("v1", "Revision 1"),
            ("v2", "Revision 2"),
            ("v3", "Revision 3"),
        ] {
            assert_eq!(chip(&out, tag).2, line(subject));
        }
        screen.h.search = "fix,".into();
        let filtered = screen.draw_with(Vec::new(), c).0;
        assert_eq!(chip(&filtered, "fix,one").1, line("Revision 2"));
    }
}

#[test]
fn history_chips_leave_room_for_the_subject_and_count_overflow() {
    let mut screen = Screen {
        width: 360.,
        ..Screen::default()
    };
    let mut first = commit(1);
    first.refs = WireText::cut("main, origin/a-very-long-topic-branch-name, tag: v1, tag: v2");
    screen.data.commits = [first].into();
    let out = screen.draw(Vec::new()).0;
    let (main, ..) = chip(&out, "main");
    let (more, ..) = chip(&out, "+3");
    assert!(main.right() < more.left());
    assert!(more.right() < text(&out, "Revision 1").1.left());
    assert!(text(&out, "Revision 1").1.right() < text(&out, "00000000").1.left());
}

#[test]
fn history_hover_separates_commit_fields_and_expands_every_chip() {
    let mut screen = Screen {
        width: 360.,
        ..Screen::default()
    };
    let mut first = commit(1);
    first.refs = WireText::cut("main, origin/a-very-long-topic-branch-name, tag: v1, tag: v2,rc");
    screen.data.commits = [first].into();
    let mut out = screen.draw(Vec::new()).0;
    for target in ["Revision 1", "+3"] {
        let pos = text(&out, target).1.center();
        screen.draw(vec![egui::Event::PointerMoved(pos)]);
        for _ in 0..60 {
            out = screen.draw(Vec::new()).0;
        }
        for field in [
            "Author",
            "Date",
            "Commit",
            "Test",
            "2024-01-02",
            &format!("{:040x}", 1),
        ] {
            text(&out, field);
        }
        for name in ["origin/a-very-long-topic-branch-name", "v1", "v2,rc"] {
            chip(&out, name);
        }
        let count = shapes(&out)
            .iter()
            .filter(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == "main"))
            .count();
        assert_eq!(count, 2, "include the already visible chip too");
    }
}

#[test]
fn history_tags_have_a_lane_colored_border() {
    let mut screen = Screen::default();
    screen.data.commits[0].refs = WireText::cut("tag: v1");
    let out = screen.draw(Vec::new()).0;
    let (rect, _, ink) = chip(&out, "v1");
    assert!(shapes(&out).iter().any(|s| matches!(s, egui::Shape::Rect(r)
        if r.rect == rect && r.stroke == egui::Stroke::new(1., ink))));
}

#[test]
fn history_default_branch_stands_out_before_overflow_and_keeps_its_lane_color() {
    let mut screen = Screen::default();
    screen.data.commits[0].refs = WireText::cut("main, trunk, origin/trunk, tag: trunk-v1");
    let plain = screen.draw(Vec::new()).0;
    screen.data.remote_heads = [(WireText::cut("origin"), WireText::cut("trunk"))].into();
    let marked = screen.draw(Vec::new()).0;
    for name in ["trunk", "origin/trunk"] {
        let (rect, fill, _) = chip(&marked, name);
        assert_eq!(fill, chip(&plain, name).1);
        assert!(
            rect.width() > chip(&plain, name).0.width(),
            "default icon on {name}"
        );
    }
    assert_eq!(
        chip(&marked, "main").0.width(),
        chip(&plain, "main").0.width()
    );
    screen.width = 360.;
    let narrow = screen.draw(Vec::new()).0;
    assert!(chip(&narrow, "trunk").0.right() < chip(&narrow, "+3").0.left());
}

#[test]
fn the_refs_and_the_search_form_reopen_at_their_top() {
    let c = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
    let mut data = GitSnapshot::default();
    data.references = WireVec::cut(
        (0..60)
            .map(|i| GitReference {
                kind: GitRefKind::Branch,
                name: WireText::cut(format!("branch {i}")),
                oid: Some(commit(i).oid),
            })
            .collect(),
    );
    let first_hint = "Literal text · commit dates in UTC";
    for (opener, first) in [("Refs", "branch 0"), ("Search history", first_hint)] {
        let mut history = History::default();
        let mut h = HeadlessUi::new(egui::vec2(840., 240.));
        let opener = (opener, egui::PointerButton::Primary);
        assert_reopens_at_its_top(&mut h, opener, first, |ui| {
            let input = Input {
                data: &data,
                default_branch: None,
                page: None,
                selected: None,
                marked: None,
                pair: None,
                reveal: false,
                inspector: super::super::review::Inspector::Commit,
            };
            controls::draw(ui, &mut history, input, &c);
        });
    }
}

/// Types `text` over what the field hinting `hint` holds.
fn retype(screen: &mut Screen, field: egui::Pos2, text: &str) {
    for event in test_events::click_at(field) {
        screen.draw(vec![event]);
    }
    screen.draw(vec![test_events::press_with(
        egui::Key::A,
        egui::Modifiers::COMMAND,
    )]);
    screen.draw(vec![test_events::press(egui::Key::Backspace)]);
    if !text.is_empty() {
        screen.draw(vec![test_events::text(text)]);
    }
}

#[test]
fn the_list_of_refs_grows_back_when_its_filter_is_cleared() {
    let mut screen = Screen::default();
    screen.data.references = WireVec::cut(
        (0..60)
            .map(|i| GitReference {
                kind: GitRefKind::Branch,
                name: WireText::cut(format!("branch {i}")),
                oid: Some(commit(i).oid),
            })
            .collect(),
    );
    let rows = |screen: &mut Screen| {
        let out = (0..10).map(|_| screen.draw(Vec::new()).0).last().unwrap();
        let row = |s: &egui::Shape| matches!(s, egui::Shape::Text(t) if t.galley.text().starts_with("branch "));
        shapes(&out).into_iter().filter(|s| row(s)).count()
    };
    screen.click("Refs");
    let all = rows(&mut screen);
    assert!(all > 5, "{all}");
    let hint = "Find a branch, tag or stash";
    let field = text(&screen.draw(Vec::new()).0, hint).1.center();
    retype(&mut screen, field, "branch 59");
    assert_eq!(rows(&mut screen), 2, "the row and the filter");
    retype(&mut screen, field, "");
    assert_eq!(rows(&mut screen), all);
}

#[test]
fn the_search_form_grows_with_its_message() {
    let mut screen = Screen::default();
    screen.click("Search history");
    let field = text(&screen.draw(Vec::new()).0, "From YYYY-MM-DD")
        .1
        .center();
    retype(&mut screen, field, "x");
    let out = (0..10).map(|_| screen.draw(Vec::new()).0).last().unwrap();
    text(&out, "Use dates from 1970 in YYYY-MM-DD format.");
    let (_, cancel) = text(&out, "Cancel");
    let clip = out.shapes.iter().find_map(|cs| match &cs.shape {
        egui::Shape::Text(t) if t.galley.text() == "Cancel" => Some(cs.clip_rect),
        _ => None,
    });
    assert!(clip.unwrap().contains_rect(cancel), "{clip:?} {cancel:?}");
}
