//! The tab tooltips: what each shows, and the width it keeps.

use super::*;

/// The rows and width of the galley of the tooltip text that contains
/// `needle` in the last frame.
fn tooltip_galley(bar: &Bar, needle: &str) -> (usize, f32) {
    bar.shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.text().contains(needle) => {
                Some((t.galley.rows.len(), t.galley.size().x))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no text with {needle:?}: {:?}", texts(bar)))
}

#[test]
fn moving_from_the_status_marker_to_the_title_keeps_the_tooltip_wide() {
    let title = "a long title ".repeat(5);
    let title = title.trim_end();
    let mut list = tabs(&[title]);
    list[0].status = StatusView::Done;
    let mut fresh = marked_bar(&list, &[], RepoMarker::Dot);
    fresh.max_width = TAB_MAX_WIDTH_MIN;
    fresh.step(&list, Vec::new());
    let tab = fresh.rects[0];
    hover_at(&mut fresh, &list, tab.center());
    let wanted = tooltip_galley(&fresh, title);
    assert_eq!(wanted.0, 1, "the title fits the tooltip's width");

    let mut bar = marked_bar(&list, &[], RepoMarker::Dot);
    bar.max_width = TAB_MAX_WIDTH_MIN;
    bar.step(&list, Vec::new());
    let tab = bar.rects[0];
    let shown = hover_at(&mut bar, &list, status_slot(tab).center());
    assert!(
        shown.iter().all(|t| !t.contains(title)),
        "the status tooltip is short: {shown:?}"
    );
    hover_at(&mut bar, &list, tab.center());
    assert_eq!(
        tooltip_galley(&bar, title),
        wanted,
        "the title tooltip is as wide as when it shows first"
    );
}

#[test]
fn a_long_status_message_wraps_at_the_tooltip_width() {
    let mut list = tabs(&["zsh"]);
    list[0].status = StatusView::NeedsYou;
    list[0].layout_mut().expect("terminal tab").nodes =
        [LayoutNode::Leaf(TerminalId::from(1))].into();
    let mut view = TerminalView::default();
    view.id = TerminalId::from(1);
    view.status = StatusView::NeedsYou;
    view.status_msg = Some(witty_protocol::WireText::cut("i".repeat(300)));
    let mut bar = marked_bar(&list, &[repo_deco()], RepoMarker::Dot);
    bar.terminals.insert(view.id, view);
    bar.step(&list, Vec::new());
    let tab = bar.rects[0];
    let label = marker(StatusView::NeedsYou).expect("a marker").label;
    // The repo marker's tooltip is short, so the area remembers a narrow one.
    hover_at(
        &mut bar,
        &list,
        repo_marker_area(tab, RepoMarker::Dot).center(),
    );
    let (_, short) = tooltip_galley(&bar, "/src/witty");
    hover_at(&mut bar, &list, status_slot(tab).center());
    let (rows, width) = tooltip_galley(&bar, label);
    let style = bar.ui.ctx.global_style();
    let inner = style.spacing.tooltip_width - egui::Frame::popup(&style).total_margin().sum().x;
    assert!(rows > 1, "a long message wraps: {rows} rows");
    assert!(
        (width - inner).abs() <= 1.0 && width > short,
        "wraps at the tooltip's width {inner}, not the earlier tooltip's {short}: {width}"
    );
}

/// The texts of `after` that `before` did not have: what a hover added.
fn added(before: &[String], after: Vec<String>) -> Vec<String> {
    let mut left = before.to_vec();
    after
        .into_iter()
        .filter(|t| match left.iter().position(|b| b == t) {
            Some(i) => {
                left.swap_remove(i);
                false
            }
            None => true,
        })
        .collect()
}

#[test]
fn away_from_its_markers_a_tabs_tooltip_is_the_tabs_own() {
    let long = "a long title ".repeat(5);
    let long = long.trim_end();
    let done = marker(StatusView::Done).expect("Done has a marker").label;
    // A tab of `title` in a repo, `status`, where the tooltip over the
    // tab's middle, off both markers, adds these texts.
    let hovered = |title: &str, status: StatusView| {
        let mut list = tabs(&[title]);
        list[0].status = status;
        let mut bar = marked_bar(&list, &[repo_deco()], RepoMarker::Dot);
        bar.max_width = TAB_MAX_WIDTH_MIN;
        bar.step(&list, Vec::new());
        let before = texts(&bar);
        let tab = bar.rects[0];
        let shown = hover_at(&mut bar, &list, tab.center());
        added(&before, shown)
    };
    assert_eq!(hovered(long, StatusView::Done), [long, done]);
    assert_eq!(hovered("zsh", StatusView::Done), [done]);
    assert_eq!(hovered("zsh", StatusView::Idle), Vec::<String>::new());
}
