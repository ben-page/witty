//! Resolver state, selection order and headless desktop and narrow layouts.

use super::blocks::Choice;
use super::*;
use crate::app::test_support::{shapes, window};
use witty_protocol::review::Oid;
use witty_protocol::write::integration::{Body, Draft, Mode, Ongoing, Source};
use witty_protocol::{GitSnapshot, TabId, WireText};

fn details(kind: Kind) -> Details {
    let content = |text: &str| Body::Text(Draft(WireText::cut(text)));
    let source = |letter: &str| {
        Some(Source {
            mode: 0o100_644,
            oid: Oid::cut(letter.repeat(40)),
            body: content(letter),
        })
    };
    Details {
        label: WireText::cut("work.rs"),
        head: Some(Oid::cut("a".repeat(40))),
        ongoing: Ongoing {
            kind,
            target: Some(Oid::cut("b".repeat(40))),
            unresolved: true,
            ..Ongoing::default()
        },
        stages: [source("c"), source("d"), source("e")],
        working: content("before\n<<<<<<< HEAD\ncurrent\n=======\nincoming\n>>>>>>> topic\nafter"),
    }
}

#[test]
fn failed_save_reload_and_tab_reset_preserve_unsent_edits() {
    let mut state = State::default();
    let file = details(Kind::Merge);
    state.details(1, &file);
    state.editor.as_mut().unwrap().accept(Choice::Both);
    let edited = "before\ncurrent\nincoming\nafter";
    assert_eq!(state.editor.as_ref().unwrap().text, edited);
    assert!(state.active() && state.dirty());
    let request = Request::Resolve {
        ticket: 1,
        resolution: Resolution::Save(Draft(WireText::cut(edited))),
    };
    state.finished(&request, false);
    assert!(state.dirty());
    state.details(2, &file);
    assert_eq!(state.draft.as_ref().unwrap().text, edited);
    state.reset();
    assert!(state.dirty() && !state.active());
    assert!(state.editor.is_none());
}

#[test]
fn after_successful_save_the_old_ticket_cannot_stage() {
    let mut state = State::default();
    state.details(3, &details(Kind::Rebase));
    state.editor.as_mut().unwrap().accept(Choice::Incoming);
    let request = Request::Resolve {
        ticket: 3,
        resolution: Resolution::Save(Draft(WireText::cut("result"))),
    };
    state.finished(&request, true);
    assert!(!state.dirty());
    assert!(state.editor.as_ref().unwrap().saved);
    state.details(4, &details(Kind::Rebase));
    assert!(!state.editor.as_ref().unwrap().saved);
    state.finished(
        &Request::Resolve {
            ticket: 4,
            resolution: Resolution::Mark,
        },
        true,
    );
    assert!(!state.active());
}

#[test]
fn sequences_keep_explicit_order_and_single_target_modes_replace_selection() {
    let a = Oid::cut("a".repeat(40));
    let b = Oid::cut("b".repeat(40));
    let mut picker = Picker::new(Mode::CherryPick, Some(&a));
    picker.choose(&b);
    assert_eq!(picker.targets.as_slice(), [a.clone(), b.clone()]);
    picker.targets.swap(0, 1);
    let Request::Start { targets, .. } = picker.request().unwrap() else {
        panic!()
    };
    assert_eq!(targets.as_slice(), [b.clone(), a.clone()]);
    let mut single = Picker::new(Mode::Merge, Some(&a));
    single.choose(&b);
    assert_eq!(single.targets.as_slice(), [b]);
}

#[test]
fn resolver_shows_rebase_roles_and_one_block_controls_at_two_widths() {
    for width in [380.0, 1120.0] {
        let ctx = egui::Context::default();
        let c = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
        crate::chrome::install_fonts(&ctx);
        crate::chrome::apply_style(&ctx, &c);
        let board = GitSnapshot::default();
        let cx = Context {
            tab: TabId(1),
            data: &board,
            c: &c,
            generation: 2,
            selected: None,
            commit: None,
            patch: None,
            home: None,
            background: None,
        };
        let mut state = State::default();
        state.details(1, &details(Kind::Rebase));
        let mut frame = || {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(window(width, 1450.0)),
                    focused: true,
                    ..egui::RawInput::default()
                },
                |ui| {
                    assert!(state.draw(ui, &cx).is_none());
                },
            );
            out.textures_delta.clear();
            out
        };
        let _ = frame();
        let _ = frame();
        let out = frame();
        let labels = shapes(&out)
            .into_iter()
            .filter_map(|s| match s {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>();
        for item in [
            "New base + replayed commits",
            "Commit being replayed",
            "Accept both",
            "Save result",
        ] {
            assert!(
                labels.iter().any(|label| label == item),
                "missing {item} at {width}, drew {labels:?}"
            );
        }
    }
}
