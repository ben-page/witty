//! Tab commands name a tab by its id (#380): a command built before the
//! tabs reorder acts on the same tab after, and one naming a tab no longer
//! in the workspace does nothing.

use witty_protocol::{
    ClientMsg, CloseTarget, LayoutNode, TabId, TabView, WireVec, WorkspaceTarget, WorkspaceView,
};

use super::test_support::term;
use super::{ClientApp, Dialog};
use crate::command::{Command, CommandId, WorkspaceChoice};
use crate::palette::PaletteRow;

/// Tab `n`'s id: tab `n` holds terminal `n`.
fn id(n: u64) -> TabId {
    TabId::from(10 + n)
}

/// A workspace with a tab per number, in this order, each holding its
/// terminal; the first is active.
fn ws(order: &[u64]) -> WorkspaceView {
    let mut ws = WorkspaceView::default();
    for &n in order {
        let mut tab = TabView::default();
        tab.id = id(n);
        tab.content = witty_protocol::TabContentView::Terminals {
            layout: witty_protocol::LayoutView {
                nodes: [LayoutNode::Leaf(term(n))].into(),
            },
            focused: term(n),
        };
        ws.tabs.try_push(tab).expect("within the cap");
    }
    ws
}

/// An app showing tabs 1, 2 and 3, tab 1 active and its terminal focused.
fn app() -> ClientApp {
    let mut app = ClientApp::for_test();
    app.show(ws(&[1, 2, 3]));
    app.mirror.focus(term(1));
    app.take_sent();
    app
}

/// What running `cmd` did: the messages sent, the dialog opened and the
/// notice shown.
fn outcome(app: &mut ClientApp, cmd: Command) -> (Vec<ClientMsg>, bool, Option<String>) {
    app.run(cmd);
    let dialog = app.dialog.is_open();
    let notice = app.notice.as_ref().map(|(text, _)| text.clone());
    (app.take_sent(), dialog, notice)
}

#[test]
fn a_tab_command_naming_a_tab_no_longer_in_the_workspace_does_nothing() {
    let gone = id(9);
    let commands = [
        Command::SelectTab(gone),
        Command::MoveTab { tab: gone, to: 0 },
        Command::CloseTab(gone),
        Command::CloseOtherTabs(gone),
        Command::RenameTab(gone),
        Command::MoveTabToNewWindow(gone),
        Command::MoveTabToWorkspace(gone, WorkspaceChoice::New),
    ];
    let acted: Vec<String> = commands
        .into_iter()
        .filter_map(|cmd| {
            let did = outcome(&mut app(), cmd);
            (did != (vec![], false, None)).then(|| format!("{cmd:?}: {did:?}"))
        })
        .collect();
    assert_eq!(acted, Vec::<String>::new());
}

#[test]
fn a_tab_command_built_before_the_tabs_reorder_acts_on_the_same_tab_after() {
    // Each is built for the active tab, tab 1, while it is first; the tabs
    // then reorder (tab 1 last) before it runs.
    let built = app();
    let facts = built.window_facts();
    let resolve = |c: CommandId| (c.spec().resolve)(&facts).expect("it acts");
    let to_workspace = PaletteRow::MoveTab(WorkspaceChoice::New)
        .resolve(&facts)
        .expect("it acts");
    let close = |tabs: &[TabId]| {
        ClientMsg::CloseUnlessRunning(CloseTarget::Tabs(WireVec::cut(tabs.to_vec())))
    };
    let to_new_window = resolve(CommandId::MoveTabToNewWindow);
    let rename = resolve(CommandId::RenameTab);
    let cases = [
        (
            resolve(CommandId::GoToTab1),
            // The `Sync` after it tells the tab bar's wheel when the server
            // has caught up.
            vec![
                ClientMsg::SelectTab { tab: id(1) },
                ClientMsg::Sync { id: 1 },
            ],
        ),
        (
            resolve(CommandId::MoveTabRight),
            vec![ClientMsg::MoveTab { tab: id(1), to: 1 }],
        ),
        (resolve(CommandId::CloseTab), vec![close(&[id(1)])]),
        (
            resolve(CommandId::CloseOtherTabs),
            vec![close(&[id(2), id(3)])],
        ),
        (
            to_new_window,
            vec![ClientMsg::MoveTabToNewWindow { tab: id(1) }],
        ),
        (
            to_workspace,
            vec![ClientMsg::MoveTabToWorkspace {
                tab: id(1),
                to: WorkspaceTarget::New,
            }],
        ),
    ];
    for (cmd, want) in cases {
        let mut app = app();
        app.show(ws(&[2, 3, 1]));
        assert_eq!(app.run_and_take(cmd), want, "{cmd:?}");
    }
    let mut app = app();
    app.show(ws(&[2, 3, 1]));
    app.run(rename);
    assert!(
        matches!(app.dialog.as_ref(), Some(Dialog::Rename { tab, .. }) if *tab == id(1)),
        "Rename Tab renames tab 1"
    );
}

impl ClientApp {
    /// Runs `cmd` and returns what it sent.
    fn run_and_take(&mut self, cmd: Command) -> Vec<ClientMsg> {
        self.run(cmd);
        self.take_sent()
    }
}

#[test]
fn go_to_tab_n_names_the_tab_at_n_when_it_resolves() {
    let app = app();
    let facts = app.window_facts();
    let go = |c: CommandId| (c.spec().resolve)(&facts);
    assert_eq!(go(CommandId::GoToTab2), Some(Command::SelectTab(id(2))));
    assert_eq!(go(CommandId::GoToLastTab), Some(Command::SelectTab(id(3))));
    assert_eq!(go(CommandId::GoToTab4), None, "no fourth tab");
}

#[test]
fn git_takes_the_focus_without_typing_into_the_previous_pane() {
    use witty_protocol::{GitOpen, GitPageView, TabContentView};
    let mut app = ClientApp::keyboard_on_1();
    app.take_sent();
    let mut ws = app.mirror.workspace().cloned().expect("workspace");
    let cmd = CommandId::OpenGit.spec();
    app.run((cmd.resolve)(&app.window_facts()).expect("can open Git"));
    assert_eq!(
        app.take_sent(),
        [ClientMsg::OpenGit {
            workspace: ws.id,
            target: GitOpen::Terminal(term(1)),
            another: false
        }]
    );
    let mut git = TabView::default();
    git.id = id(4);
    git.content = TabContentView::Git {
        folder: None,
        source: None,
        page: GitPageView::Auto,
    };
    ws.tabs.try_push(git).expect("space");
    ws.active_tab = 1;
    app.show(ws);
    assert!(app.key_target().is_none());
    assert!(app.mirror.active_layout().is_none());
    assert!((CommandId::SplitRight.spec().resolve)(&app.window_facts()).is_none());
    app.send_text("composition".to_owned());
    app.frame(vec![
        egui::Event::Text("abc".into()),
        egui::Event::Paste("secret".into()),
    ]);
    for msg in app.take_sent() {
        assert!(
            !matches!(
                msg,
                ClientMsg::Text { .. }
                    | ClientMsg::Paste { .. }
                    | ClientMsg::Key { .. }
                    | ClientMsg::Resize { .. }
            ),
            "{msg:?}"
        );
    }
}
