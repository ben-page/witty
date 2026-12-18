//! Compact layouts and interrupted click sequences.
use super::*;

fn compact_click(app: &mut ClientApp, label: &str, button: PointerButton) {
    let size = window(420.0, 620.0);
    let out = app.frame(FrameIn::idle().screen(size).after(0.02));
    let pos = toolbar_center(app, label).unwrap_or_else(|| text(&out, label).1.center());
    app.frame(
        FrameIn::new(vec![egui::Event::PointerMoved(pos)])
            .screen(size)
            .after(0.03),
    );
    for pressed in [true, false] {
        app.frame(
            FrameIn::new(vec![crate::test_events::button(
                pos,
                button,
                pressed,
                Modifiers::NONE,
            )])
            .screen(size)
            .after(0.03),
        );
    }
}

#[test]
fn compact_sidebar_keeps_the_first_click_and_allows_a_nested_context_menu() {
    let size = window(420.0, 620.0);
    for context in [false, true] {
        let mut app = review();
        app.frame(FrameIn::idle().screen(size));
        compact_click(&mut app, "More", PointerButton::Primary);
        app.frame(FrameIn::idle().screen(size));
        if context {
            compact_click(&mut app, "linked", PointerButton::Secondary);
            app.frame(FrameIn::idle().screen(size));
            compact_click(&mut app, "Open in Next Tab", PointerButton::Primary);
        } else {
            compact_click(&mut app, "linked", PointerButton::Primary);
            compact_click(&mut app, "linked", PointerButton::Primary);
        }
        assert!(
            matches!(
                opens(&app).as_slice(),
                [ClientMsg::OpenGit { another: true, .. }]
            ),
            "context = {context}"
        );
        app.frame(FrameIn::idle().screen(size).after(0.5));
        assert_eq!(opens(&app), []);
    }
}

#[test]
fn a_pending_single_click_is_cancelled_on_escape_focus_loss_or_another_action() {
    for other in 0..3 {
        let mut app = review();
        click(&mut app, "linked");
        match other {
            0 => {
                app.frame(crate::test_events::tap(egui::Key::Escape));
            }
            1 => {
                app.frame(FrameIn::idle().focused(false));
            }
            _ => click(&mut app, "Working Copy"),
        }
        app.frame(FrameIn::idle().after(0.6));
        assert!(opens(&app).is_empty(), "other action {other}");
    }
}

#[test]
fn a_listed_worktree_requests_a_pinned_refresh_in_the_same_or_next_tab() {
    for another in [false, true] {
        let mut app = review();
        let mut ws = app.mirror.workspace().cloned().expect("workspace");
        if another {
            ws.tabs.try_push(tab(10)).expect("new tab");
            ws.active_tab = 2;
        }
        let TabContentView::Git { folder, .. } = &mut ws.tabs[ws.active_tab as usize].content
        else {
            panic!()
        };
        *folder = Some(path("/linked"));
        app.show(ws);
        app.frame(FrameIn::idle().after(0.02));
        assert_eq!(read_sent(&app).1, GitQuery::Refresh);
    }
}
