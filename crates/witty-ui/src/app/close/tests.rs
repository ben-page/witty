//! Closes through the real `ClientApp`: the one message each sends, the question the server's answer opens, and what
//! confirming it sends. The server's side is `witty-server`'s `router/closing`.
//! The child `overview` checks delayed replies for a terminal in another workspace.
//! The `git` tests exercise local draft and active-write warnings.

mod git;
mod overview;

use egui::{Key, Modifiers};
use witty_protocol::{
    ClientMsg, CloseTarget, LayoutNode, ServerMsg, SplitDir, TabId, TabView, TerminalId, WireText,
    WireVec,
};

use super::NOT_CLOSED;
use crate::app::dialogs::tests::with_workspace;
use crate::app::overview_tests::{other_workspace, select_term, with_overview, witty_view};
use crate::app::test_support::{AREA, FrameIn, split, term};
use crate::app::{ClientApp, Dialog};
use crate::command::Command;
use crate::test_events::{press, press_with};
use crate::upgrade::UPGRADING_WAIT;

const PANE: &str = "A program is still running in this pane. Close it?";
const TAB: &str = "A program is still running in this tab. Close it?";
const OTHER_TABS: &str = "A program is still running in another tab. Close the other tabs?";
const SCRATCH: &str =
    "A program is still running in the Scratch Terminal. Close the window's last tab and end it?";
const BOTH: &str = "Programs are still running in this tab and in the Scratch Terminal. Close the \
                    window's last tab and end them?";

fn terminal(t: TerminalId) -> CloseTarget {
    CloseTarget::Terminal(t)
}

fn tabs(ids: &[u64]) -> CloseTarget {
    CloseTarget::Tabs(WireVec::cut(ids.iter().copied().map(TabId::from).collect()))
}

/// The server's answer about `target`: a program runs in it (`own`), in the scratch terminal that goes with it, or both.
fn asks(target: CloseTarget, own: bool, scratch: bool) -> ServerMsg {
    ServerMsg::CloseAsks {
        target,
        own,
        scratch,
    }
}

/// The open confirmation's question, if one is open.
fn question(app: &ClientApp) -> Option<&str> {
    match app.dialog.as_ref()? {
        Dialog::Confirm { text, ok, .. } => {
            assert_eq!(*ok, "Close");
            Some(text)
        }
        _ => panic!("another dialog"),
    }
}

fn notice(app: &ClientApp) -> Option<&str> {
    app.notice.as_ref().map(|(text, _)| text.as_str())
}

/// `cmd` run, and what it sent.
fn sent_by(app: &mut ClientApp, cmd: Command) -> Vec<ClientMsg> {
    app.take_sent();
    app.run(cmd);
    app.take_sent()
}

/// The open question's Close button, pressed from the keyboard, and what it sent.
fn confirm(app: &mut ClientApp) -> Vec<ClientMsg> {
    app.show_dialog(AREA, 3, Vec::new());
    app.take_sent();
    // The first Tab lands on Cancel, the second goes round to Close.
    for key in [Key::Tab, Key::Tab, Key::Space] {
        app.show_dialog(AREA, 1, vec![press(key)]);
    }
    assert!(!app.dialog.is_open(), "confirmed");
    app.take_sent()
}

/// [`with_workspace`] (tab 0: terminals 1 and 2, 2 busy by the last flag) with tabs 11 and 12 after it.
fn three_tabs() -> ClientApp {
    let mut app = with_workspace();
    let mut ws = split(SplitDir::Right, term(1), term(2));
    for n in [11, 12] {
        let mut tab = TabView::default();
        tab.id = TabId::from(n);
        tab.content = witty_protocol::TabContentView::Terminals {
            layout: witty_protocol::LayoutView {
                nodes: [LayoutNode::Leaf(term(n))].into(),
            },
            focused: term(n),
        };
        ws.tabs.try_push(tab).expect("within the cap");
    }
    app.show(ws);
    app
}

/// Whatever the window's own busy flags say, a close is one message and no question; an answer opens its command's
/// question, or the scratch terminal's.
#[test]
fn every_close_is_the_servers_to_decide() {
    let cases = [
        (Command::CloseTerminal(term(1)), terminal(term(1)), PANE),
        (Command::CloseTerminal(term(2)), terminal(term(2)), PANE),
        (Command::CloseTab(TabId::from(0)), tabs(&[0]), TAB),
        (
            Command::CloseOtherTabs(TabId::from(0)),
            tabs(&[11, 12]),
            OTHER_TABS,
        ),
        (
            Command::CloseOtherTabs(TabId::from(11)),
            tabs(&[0, 12]),
            OTHER_TABS,
        ),
    ];
    for (cmd, target, own) in cases {
        for (asked, text) in [
            ((true, false), own),
            ((false, true), SCRATCH),
            ((true, true), BOTH),
        ] {
            let mut app = three_tabs();
            assert_eq!(
                sent_by(&mut app, cmd),
                [ClientMsg::CloseUnlessRunning(target.clone())],
                "{cmd:?}"
            );
            assert_eq!(question(&app), None, "{cmd:?}");
            app.deliver(asks(target.clone(), asked.0, asked.1));
            assert_eq!(question(&app), Some(text), "{cmd:?} {asked:?}");
            assert_eq!(app.take_sent(), [], "{cmd:?}");
            assert_eq!(notice(&app), None, "{cmd:?}");
        }
    }
}

/// Two tabs where the close names the second: the question is Close Other Tabs', not one tab's.
#[test]
fn closing_the_one_other_tab_asks_about_another_tab() {
    let mut app = three_tabs();
    let mut ws = app.mirror.workspace().expect("a workspace").clone();
    ws.tabs.truncate(2);
    app.show(ws.clone());
    app.run(Command::CloseOtherTabs(TabId::from(0)));
    app.deliver(asks(tabs(&[11]), true, false));
    assert_eq!(question(&app), Some(OTHER_TABS));
    app.close_dialog();

    ws.tabs.truncate(1);
    app.show(ws);
    let sent = sent_by(&mut app, Command::CloseOtherTabs(TabId::from(0)));
    assert_eq!(sent, [], "no other tab");
}

#[test]
fn the_confirmation_sends_the_plain_messages() {
    let close_tab = |n| ClientMsg::CloseTab {
        tab: TabId::from(n),
    };
    let cases = [
        (
            terminal(term(2)),
            vec![ClientMsg::CloseTerminal { term: term(2) }],
        ),
        (tabs(&[0]), vec![close_tab(0)]),
        (tabs(&[11, 12]), vec![close_tab(11), close_tab(12)]),
    ];
    for (target, want) in cases {
        let mut app = three_tabs();
        // The tabs are gone by the answer (another window closed them): the server skips what it no longer has.
        let gone = split(SplitDir::Right, term(1), term(2));
        app.show(gone);
        app.deliver(asks(target.clone(), true, false));
        assert_eq!(confirm(&mut app), want, "{target:?}");
    }
}

/// The second close was sent before the first was answered: the window kept only the second's question.
#[test]
fn an_answer_to_an_earlier_close_asks_a_general_question() {
    let mut app = three_tabs();
    app.run(Command::CloseTerminal(term(1)));
    app.run(Command::CloseOtherTabs(TabId::from(0)));
    app.run(Command::CloseTab(TabId::from(11)));
    for (target, text) in [
        (terminal(term(1)), PANE),
        (tabs(&[11, 12]), OTHER_TABS),
        (tabs(&[11]), TAB),
    ] {
        app.deliver(asks(target, true, false));
        assert_eq!(question(&app), Some(text));
        app.close_dialog();
    }
    // A question already open keeps its place; the second close is not asked about, and the window says so.
    app.deliver(asks(terminal(term(1)), true, false));
    app.deliver(asks(tabs(&[11]), true, false));
    assert_eq!(question(&app), Some(PANE));
    assert_eq!(notice(&app), Some(NOT_CLOSED));
}

/// A double click closes the same tab twice: one question, and nothing says another dialog is open.
#[test]
fn the_same_close_sent_twice_asks_once() {
    let mut app = three_tabs();
    for _ in 0..2 {
        app.run(Command::CloseTab(TabId::from(11)));
    }
    for _ in 0..2 {
        app.deliver(asks(tabs(&[11]), true, false));
    }
    assert_eq!(question(&app), Some(TAB));
    assert_eq!(notice(&app), None);
}

#[test]
fn an_answer_under_another_dialog_says_nothing_closed() {
    let mut app = with_workspace();
    app.run(Command::CloseTab(TabId::from(0)));
    app.run(Command::ShowAbout);
    app.deliver(asks(tabs(&[0]), true, false));
    assert!(matches!(app.dialog.as_ref(), Some(Dialog::About)));
    assert_eq!(notice(&app), Some("Not closed: another dialog is open."));
    app.take_sent();
    app.close_dialog();
    assert_eq!(app.take_sent(), []);
}

/// The Overview's Close Terminal on `t`'s row (Delete), and what it sent about closing.
fn delete_row(app: &mut ClientApp, t: TerminalId) -> Vec<ClientMsg> {
    select_term(app, t);
    app.take_sent();
    app.frame(FrameIn::new(vec![press_with(Key::Delete, Modifiers::NONE)]).after(0.1));
    let mut sent = app.take_sent();
    sent.retain(|m| {
        matches!(
            m,
            ClientMsg::CloseUnlessRunning(_)
                | ClientMsg::CloseTerminal { .. }
                | ClientMsg::CloseTab { .. }
        )
    });
    sent
}

/// A row of this window's workspace and one of another's: the question names the terminal, and opens over the Overview.
#[test]
fn the_overviews_close_terminal_asks_with_its_title() {
    for (t, busy) in [(term(1), false), (term(9), true)] {
        let mut app = with_overview();
        let mut view = witty_view(&app);
        let mut other = other_workspace();
        // The Overview's own flag does not decide.
        other.tabs[0].terminals[0].busy = busy;
        view.workspaces.try_push(other).expect("within the cap");
        app.overview_view(view);
        app.refresh_overview();

        let target = terminal(t);
        let sent = delete_row(&mut app, t);
        assert_eq!(sent, [ClientMsg::CloseUnlessRunning(target.clone())]);
        assert_eq!(question(&app), None);
        app.deliver(asks(target.clone(), true, false));
        assert_eq!(
            question(&app),
            Some("\"zsh\" is still running. Close it?"),
            "{t:?}"
        );
        app.close_dialog();
        app.deliver(asks(target, false, true));
        let scratch = if t == term(1) {
            SCRATCH
        } else {
            overview::OTHER_SCRATCH
        };
        assert_eq!(question(&app), Some(scratch));
        let sent = confirm(&mut app);
        assert!(
            sent.contains(&ClientMsg::CloseTerminal { term: t }),
            "{sent:?}"
        );
        assert!(app.overview.is_some(), "the Overview stays open");
    }
}

/// A close the server held while it handed its terminals over is answered before the window hears of the abort, under
/// the overlay, where no dialog opens: it asks once the overlay is gone, however it goes.
#[test]
fn an_answer_under_the_upgrade_overlay_asks_once_it_is_gone() {
    for silent in [false, true] {
        let mut app = three_tabs();
        app.run(Command::CloseTab(TabId::from(11)));
        app.deliver(ServerMsg::Upgrading);
        app.deliver(asks(tabs(&[11]), true, false));
        assert!(!app.dialog.is_open(), "silent: {silent}");
        assert_eq!(notice(&app), None, "silent: {silent}");
        if silent {
            let since = app.upgrade.upgrading_since().expect("the overlay is up");
            app.leave_silent_upgrade(since + UPGRADING_WAIT);
        } else {
            app.deliver(ServerMsg::UpgradeAborted {
                text: WireText::cut("The upgrade did not finish."),
            });
        }
        assert_eq!(question(&app), Some(TAB), "silent: {silent}");
        let close = ClientMsg::CloseTab {
            tab: TabId::from(11),
        };
        assert!(confirm(&mut app).contains(&close), "silent: {silent}");
    }
}

/// A way the user closes the window.
type Closing = fn(&mut ClientApp);

/// Closing the window leaves its terminals running, busy or not: it only detaches, and asks nothing.
#[test]
fn closing_the_window_ends_nothing() {
    let closes: [(&str, Closing); 2] = [
        ("Close Window", |a| a.run(Command::CloseWindow)),
        ("its close button", |a| {
            a.frame(FrameIn::idle().closing());
        }),
    ];
    for (how, close) in closes {
        // Terminal 2 of this window is busy, and so is one of another window's.
        let mut app = with_workspace();
        app.mirror.set_busy(term(9), true);
        app.frame(FrameIn::idle());
        app.take_sent();
        close(&mut app);
        assert!(!app.dialog.is_open(), "{how}");
        eframe::App::on_exit(&mut app);
        assert_eq!(app.take_sent(), [ClientMsg::Detach], "{how}");
    }
}
