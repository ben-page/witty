//! What a row offers for its terminal's status and attention, where a step
//! lands from a row that cannot be selected, and a fold under a filter. The
//! fixtures are the parent's.

use super::*;

/// Every status, in the order of its definition. The match fails to compile
/// when one is added: name it in both.
fn statuses() -> [StatusView; 7] {
    use StatusView::{Done, Failed, GoneQuiet, Idle, NeedsYou, NewOutput, Working};
    let all = [Idle, NewOutput, Working, GoneQuiet, Done, Failed, NeedsYou];
    for s in all {
        match s {
            Idle | NewOutput | Working | GoneQuiet | Done | Failed | NeedsYou => {}
        }
    }
    all
}

/// What terminal 1 of [`sample`] offers once `change` is made to it.
fn offers(change: impl FnOnce(&mut OverviewTerminal)) -> Vec<RowAction> {
    let mut v = sample();
    change(&mut v.workspaces[0].tabs[0].terminals[0]);
    let r = all_rows(&v, &[], Some(1));
    row_actions(&row_of(&r, 1), &v, &[], WindowMode::Window)
}

#[test]
fn stepping_from_a_heading_lands_on_its_neighbour() {
    // A notice, then each status's heading and its terminals.
    let mut v = sample();
    v.desktop = services(true, false, true);
    let r = by_status(&v, &[], &status_list(""), &unfolded(), None);
    assert!(matches!(r[0], Row::Notice { .. }), "{r:?}");
    assert!(matches!(r[1], Row::StatusHeader { .. }), "{r:?}");
    let heading = (2..r.len())
        .find(|&i| matches!(r[i], Row::StatusHeader { .. }))
        .expect("a second heading");
    for i in [2, heading - 1, heading + 1] {
        assert!(matches!(r[i], Row::Terminal { .. }), "row {i}: {r:?}");
    }
    // Down, or in place: the row under the heading. Up: the one above it.
    for (delta, lands) in [(1, heading + 1), (0, heading + 1), (-1, heading - 1)] {
        assert_eq!(
            select_next(&r, Some(heading), delta),
            Some(lands),
            "{delta} from the heading"
        );
        // Nothing above the notice can be selected: the first row that can.
        assert_eq!(
            select_next(&r, Some(0), delta),
            Some(2),
            "{delta} from the notice"
        );
    }
}

#[test]
fn mark_seen_is_offered_for_done_failed_and_new_output_only() {
    for status in statuses() {
        let offered = offers(|t| t.view.status = status).contains(&RowAction::MarkSeen);
        let clears = [StatusView::Done, StatusView::Failed, StatusView::NewOutput];
        assert_eq!(offered, clears.contains(&status), "{status:?}");
    }
}

#[test]
fn a_watched_terminal_offers_unwatch_and_mute() {
    use RowAction::{Mute, Unmute, Unwatch, Watch};
    let a = offers(|t| t.attention = AttentionView::Watched);
    let attention: Vec<RowAction> = a
        .into_iter()
        .filter(|a| matches!(a, Mute | Unmute | Watch | Unwatch))
        .collect();
    assert_eq!(attention, [Mute, Unwatch]);
}

#[test]
fn a_folded_workspace_stays_folded_under_a_filter() {
    let mut folds = Collapsed::default();
    folds.toggle_workspace(WorkspaceId::from(1));
    let list = |filter, query: &str| {
        let opts = ListOptions {
            query: query.to_owned(),
            ..workspace_list(filter)
        };
        let here = Some(WindowId::from(1));
        rows(&sample(), &[], &opts, &folds, here, None)
    };
    let needs_you = StateFilter::Only(StatusView::NeedsYou);

    // Workspace 1 holds the only terminal that needs the user.
    let r = list(needs_you, "");
    assert!(
        matches!(&r[..], [Row::Workspace { id, collapsed: true, .. }] if id.0 == 1),
        "{r:?}"
    );
    let r = list(StateFilter::Only(StatusView::Failed), "");
    assert!(r.is_empty(), "{r:?}");
    // A search opens it, for what the filter still shows.
    let r = list(needs_you, "claude");
    assert!(
        matches!(
            r[0],
            Row::Workspace {
                collapsed: false,
                ..
            }
        ),
        "{r:?}"
    );
    assert_eq!(ids(&r), [1]);
}

#[test]
fn git_opens_from_a_local_worktree_heading_without_selecting_a_hidden_terminal() {
    let mut v = sample();
    for (i, branch) in ["main", "dev"].iter().enumerate() {
        let tab = &mut v.workspaces[0].tabs[i];
        let term = tab.terminals[0].clone();
        tab.terminals[0] = in_repo(term, Some(&format!("/tmp/{branch}")), branch);
    }
    let rows = all_rows(&v, &[], Some(1));
    let group = rows
        .iter()
        .find(|r| matches!(r, Row::Group { .. }))
        .expect("local worktree");
    assert_eq!(
        row_actions(group, &v, &[], WindowMode::Window),
        [RowAction::OpenGit]
    );
    let got = outcome(RowAction::OpenGit, group, &v, true, WindowMode::Window);
    assert!(matches!(
        got.as_slice(),
        [
            Outcome::Send(ClientMsg::OpenGit {
                target: witty_protocol::GitOpen::Terminal(_),
                ..
            }),
            Outcome::CloseOverlay
        ]
    ));
}
