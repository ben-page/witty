//! Exercise two-commit selection through the graph, inspector and context menu.
use super::*;

#[test]
fn comparing_two_graph_rows_shows_both_revisions_and_can_reverse_the_list() {
    use witty_protocol::review::explore::Request as Read;
    let mut app = board();
    let pos = text(&app.frame(FrameIn::idle().after(0.1)), "Older subject")
        .1
        .center();
    let mods = Modifiers::COMMAND;
    app.frame(
        FrameIn::new(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::ModifiersChanged(mods),
        ])
        .after(0.04),
    );
    for pressed in [true, false] {
        app.frame(
            FrameIn::new(vec![crate::test_events::button(
                pos,
                PointerButton::Primary,
                pressed,
                mods,
            )])
            .after(0.04),
        );
    }
    app.frame(FrameIn::new(vec![egui::Event::ModifiersChanged(Modifiers::NONE)]).after(0.04));
    let out = app.frame(FrameIn::idle());
    let check = |app: &ClientApp, from: char, to: char| {
        let GitQuery::Explore(q) = read_sent(app).1 else {
            panic!("expected changed files")
        };
        let Read::Files { range, .. } = *q else {
            panic!()
        };
        assert!(range.from.unwrap().starts_with(from));
        assert!(range.to.starts_with(to));
    };
    check(&app, 'b', 'a');
    text(&out, "From");
    text(&out, "To");
    click(&mut app, "Swap");
    app.frame(FrameIn::idle());
    check(&app, 'a', 'b');
    menu(&mut app, "Latest");
    text(&app.frame(FrameIn::idle()), "Copy both commit IDs");
    click(&mut app, "Reverse comparison");
    app.frame(FrameIn::idle());
    check(&app, 'b', 'a');
}
