//! Working Copy file tools and focused keyboard commands.
use super::*;
#[test]
fn selected_file_tools_seed_only_the_chosen_rows() {
    let mut app = board();
    app.git
        .views
        .get_mut(&TabId(9))
        .unwrap()
        .board
        .as_mut()
        .unwrap()
        .data
        .head = Some(WireText::cut("a".repeat(40)));
    pick(&mut app, "one", false, Modifiers::NONE);
    pick(&mut app, "two", false, Modifiers::COMMAND);
    menu(&mut app, "one");
    let out = app.frame(FrameIn::idle());
    for title in ["Ignore", "Save as patch…", "Show in file manager"] {
        text(&out, title);
    }
    click(&mut app, "Stash 2 files…");
    app.frame(FrameIn::idle());
    click(&mut app, "Review stash");
    let (_, g, cmd) = action(&app);
    assert_eq!(g, 3);
    assert!(
        matches!(cmd, Command::Prepare(Request::Manage(m)) if matches!(*m, witty_protocol::write::manage::Request::SelectedStash{ref files,..} if **files == [1,2]))
    );
}

#[test]
fn single_patch_export_is_bound_to_its_pane_and_snapshot() {
    let mut app = board();
    menu(&mut app, "one");
    click(&mut app, "Save as patch…");
    let out = app.frame(FrameIn::idle());
    text(&out, "Unstaged changes in 1 file");
    refresh(&mut app, 12, &["other"]);
    text(&app.frame(FrameIn::idle()), "The snapshot changed");
}

#[test]
fn keyboard_copy_and_stage_all_use_the_focused_file_list() {
    let mut app = board();
    pick(&mut app, "one", false, Modifiers::NONE);
    pick(&mut app, "two", false, Modifiers::COMMAND);
    let out = app.frame(FrameIn::new(vec![egui::Event::Copy]));
    assert!(
        out.platform_output
            .commands
            .contains(&egui::OutputCommand::CopyText("src/one\nsrc/two".into()))
    );
    let mods = Modifiers::COMMAND | Modifiers::SHIFT | Modifiers::ALT;
    app.frame(FrameIn::new(vec![test_events::press_with(Key::S, mods)]));
    batch(&app, stage::Action::Stage, 3, &[0, 1, 2, 3, 4]);
}

#[test]
fn file_manager_uses_the_clicked_row_and_rejects_a_reply_outside_the_checkout() {
    use witty_protocol::write::{Details, local};
    let mut app = board();
    app.git
        .views
        .get_mut(&TabId(9))
        .unwrap()
        .board
        .as_mut()
        .unwrap()
        .data
        .root = WirePath::new("/repo").unwrap();
    menu(&mut app, "two");
    click(&mut app, "Show in file manager");
    let (request, _, cmd) = action(&app);
    assert!(
        matches!(cmd,Command::Prepare(Request::Local(r)) if matches!(*r,local::Request::Folder(2)))
    );
    event(
        &mut app,
        request,
        Event::Details(Details::Local(Box::new(local::Details::Folder(
            WirePath::new("/repo2"),
        )))),
    );
    assert!(app.git.views[&TabId(9)].review.folder.is_none());
}

#[test]
fn file_context_menu_and_ignore_submenu_use_the_window_menu_style() {
    use crate::chrome;
    for name in ["crisp-dark", "crisp-light"] {
        let mut app = board();
        app.chrome = chrome::chrome_colors(&witty_config::scheme(name).unwrap());
        chrome::apply_style(&app.ctx, &app.chrome);
        menu(&mut app, "one");
        let c = app.chrome;
        let point_at = |app: &mut ClientApp, label: &str| {
            let pos = text(&app.frame(FrameIn::idle()), label).1.center();
            app.frame(FrameIn::new(vec![egui::Event::PointerMoved(pos)]).after(0.05));
            for _ in 0..8 {
                app.frame(FrameIn::idle().after(0.05));
            }
        };
        let hover = |app: &mut ClientApp, label: &str| {
            point_at(app, label);
            let out = app.frame(FrameIn::idle());
            let row = text(&out, label).1;
            let rect = |fill| {
                shapes(&out).into_iter().find_map(|s| match s {
                    egui::Shape::Rect(r) if r.fill == fill && r.rect.contains(row.center()) => {
                        Some(r.rect)
                    }
                    _ => None,
                })
            };
            assert!(rect(c.menu).is_some(), "{name}: menu behind {label}");
            let highlight = rect(c.menu_hover).expect("hover fill");
            assert!(highlight.height() >= row.height() + 2. * chrome::BUTTON_PADDING.y);
        };
        hover(&mut app, "Show in file manager");
        point_at(&mut app, "Ignore");
        hover(&mut app, "Exact paths…");
    }
}
