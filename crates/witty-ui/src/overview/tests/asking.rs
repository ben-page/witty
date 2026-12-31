//! A terminal whose agent asks the user whether it may go on exchanging messages: it is listed as one that needs them,
//! with what it asks, whatever its status is.

use super::*;
use crate::overview::row_text::{Lines, show_labels, texts, two_lines};

/// `t` with an agent that asks about Price API.
fn asking(mut t: OverviewTerminal) -> OverviewTerminal {
    let mut agent = witty_protocol::AgentView::default();
    agent.messages.asking = Some(witty_protocol::WireName::cut("Price API"));
    t.view.agent = Some(agent);
    t
}

/// Terminal 1 works and asks, 2 works, 3 needs the user by its status.
fn asked() -> OverviewView {
    let one = |id, t| tab(id, "", vec![t]);
    view(vec![ws(
        1,
        "shop",
        Some(1),
        None,
        vec![
            one(10, asking(term(1, "Dashboards", StatusView::Working))),
            one(11, term(2, "Price API", StatusView::Working)),
            one(12, term(3, "zsh", StatusView::NeedsYou)),
        ],
    )])
}

const ONE_LINE: Lines = Lines {
    status: false,
    header: false,
};

#[test]
fn an_asking_terminal_is_under_needs_you() {
    let v = asked();
    let r = by_status(&v, &[], &status_list(""), &unfolded(), None);
    let heading = |status, count| Row::StatusHeader { status, count };
    assert_eq!(r[0], heading(StatusView::NeedsYou, 2));
    assert_eq!(ids(&r[1..3]), [1, 3]);
    assert_eq!(r[3], heading(StatusView::Working, 1));
    let t = texts(&r, GroupBy::Status, None);
    assert_eq!(t[1].sub, "Asks: keep messaging Price API? \u{b7} shop");
    // It is read in full, however the other rows are laid out.
    assert!(two_lines(&t[1], ONE_LINE));
    assert!(!two_lines(&t[2], ONE_LINE));

    // By workspace: under its status word, and among those the filter shows.
    let filter = workspace_list(StateFilter::Only(StatusView::NeedsYou));
    let r = rows(&v, &[], &filter, &Collapsed::default(), None, None);
    assert_eq!(ids(&r), [1, 3]);
    let t = texts(&r, GroupBy::Workspace, None);
    let row = t.iter().find(|t| t.main == "Dashboards").expect("listed");
    assert_eq!(row.status_word, Some("Needs you"));
    assert_eq!(row.sub, "Asks: keep messaging Price API?");
    assert!(two_lines(row, ONE_LINE));
    let labels = show_labels(Some(&v));
    assert!(labels.contains(&"Needs you  2".to_owned()), "{labels:?}");
    assert!(labels.contains(&"Working  1".to_owned()), "{labels:?}");
}
