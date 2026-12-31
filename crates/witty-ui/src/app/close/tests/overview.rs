//! The Overview row is a snapshot. A delayed `CloseAsks` can arrive after
//! its selection, names and even its presence in the list have changed.

use super::*;
use witty_protocol::WireName;

pub(super) const OTHER_SCRATCH: &str = "\"zsh\" is the last terminal of other. Closing it also ends the program in its Scratch Terminal. Close it?";
const OTHER_BOTH: &str =
    "\"zsh\" is still running, and so is the Scratch Terminal of other. Close both?";

/// Delete on the last terminal of workspace other. Its busy flag can
/// disagree with the server's later answer.
fn sent(detached: bool) -> ClientApp {
    let mut app = with_overview();
    let mut view = witty_view(&app);
    let mut other = other_workspace();
    if detached {
        other.window = None;
    }
    view.workspaces.try_push(other).expect("room");
    app.overview_view(view);
    app.refresh_overview();
    assert_eq!(
        delete_row(&mut app, term(9)),
        [ClientMsg::CloseUnlessRunning(terminal(term(9)))]
    );
    assert_eq!(question(&app), None);
    app
}

#[test]
fn the_other_scratch_terminal_is_the_only_busy_one() {
    let mut app = sent(false);
    select_term(&mut app, term(1));
    app.deliver(asks(terminal(term(9)), false, true));
    assert_eq!(question(&app), Some(OTHER_SCRATCH));
    let sent = confirm(&mut app);
    assert!(sent.contains(&ClientMsg::CloseTerminal { term: term(9) }));
    assert!(app.overview.is_some());
}

#[test]
fn a_renamed_terminal_and_workspace_keep_the_names_the_user_chose() {
    let mut app = sent(false);
    let mut view = witty_view(&app);
    let mut other = other_workspace();
    other.name = WireName::cut("renamed");
    other.tabs[0].terminals[0].view.title = WireName::cut("vim");
    view.workspaces.try_push(other).expect("room");
    app.overview_view(view);
    app.refresh_overview();
    app.deliver(asks(terminal(term(9)), true, true));
    assert_eq!(question(&app), Some(OTHER_BOTH));
    app.show_dialog(AREA, 3, Vec::new());
    app.take_sent();
    app.show_dialog(AREA, 1, vec![press(Key::Escape)]);
    assert!(!app.dialog.is_open(), "cancelled");
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::CloseTerminal { .. }))
    );
}

#[test]
fn a_removed_detached_row_keeps_its_question_through_an_upgrade_abort() {
    let mut app = sent(true);
    app.overview_view(witty_view(&app));
    app.refresh_overview();
    assert_ne!(app.previewed(), Some(term(9)));
    app.deliver(ServerMsg::Upgrading);
    app.deliver(asks(terminal(term(9)), true, true));
    assert_eq!(question(&app), None);
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut("aborted"),
    });
    assert_eq!(question(&app), Some(OTHER_BOTH));
    assert!(confirm(&mut app).contains(&ClientMsg::CloseTerminal { term: term(9) }));
}

#[test]
fn an_older_local_close_never_borrows_the_other_workspaces_names() {
    let mut app = sent(false);
    app.deliver(asks(terminal(term(1)), true, true));
    assert_eq!(question(&app), Some(BOTH));
    app.close_dialog();
    app.deliver(asks(terminal(term(9)), false, true));
    assert_eq!(question(&app), Some(OTHER_SCRATCH));
}

#[test]
fn reconnect_forgets_the_other_workspaces_names() {
    let mut app = sent(false);
    let _peer = app.reconnect();
    app.deliver(asks(terminal(term(9)), true, true));
    assert_eq!(question(&app), Some(BOTH));
}
