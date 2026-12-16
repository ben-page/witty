//! What the router asks the context service about a terminal's folder: each folder once, with the canonical path only
//! when the shell's own.

use std::sync::Arc;

use jetty_agents::{AgentCmd, AgentService};
use jetty_core::{
    AdapterId, ContextFolder, LaunchPlan, LaunchRequest, LayoutStore, SavedLayout, SavedPane,
    SavedTerminal, StoreError, TerminalId, WindowId,
};
use jetty_protocol::{AttachTo, ClientMsg, LaunchCwd, LaunchSpec, ServerMsg, SplitDir, WirePath};

use crate::router::restore::cap_tests::{chain, workspace};
use crate::router::test_support::{
    ContextCalls, RouterHarness, config, orphan_keeper, recording_context,
};

/// The window every test drives.
const W: u64 = 1;

/// Window [`W`] whose terminal starts in `dir` (a plain folder: the OS reports the same path), and what its context
/// service is asked. Every turn runs at `at(0)`, so no poll does.
fn started_in(dir: &str) -> (RouterHarness, TerminalId, ContextCalls) {
    let mut cfg = config();
    let calls = recording_context(&mut cfg);
    let mut h = RouterHarness::new(cfg);
    let mut spec = LaunchSpec::default();
    spec.cwd = LaunchCwd::Path(WirePath::new(dir.to_owned()).expect("within the cap"));
    h.attach_launching(W, AttachTo::Default, spec);
    let t = h.r.connections.terms_of(WindowId::from(W))[0];
    (h, t, calls)
}

/// Terminal `t`'s shell prints `osc`, and the router handles it.
fn prints(h: &mut RouterHarness, t: TerminalId, osc: &str) {
    h.terminal(t).output(osc.as_bytes());
    h.tick(RouterHarness::at(0));
}

/// Terminal `t`'s shell reports folder `dir` (OSC 7).
fn reports(h: &mut RouterHarness, t: TerminalId, dir: &str) {
    prints(h, t, &format!("\x1b]7;file://localhost{dir}\x07"));
}

/// Terminal `t`'s shell runs a command and prints its next prompt.
fn prompts(h: &mut RouterHarness, t: TerminalId) {
    prints(h, t, "\x1b]133;C\x07\x1b]133;A\x07");
}

/// A program of terminal `t`'s shell takes the foreground.
fn runs_a_program(h: &RouterHarness, t: TerminalId) {
    let shell = h.r.terminals.get(t).expect("its terminal").shell_pid();
    h.terminal(t).set_foreground(Some(shell + 1));
}

/// A folder reported as `logical`, where the shell is in `canonical`.
fn at(logical: &str, canonical: &str) -> ContextFolder {
    ContextFolder {
        logical: logical.to_owned(),
        canonical: Some(canonical.to_owned()),
    }
}

/// `path`, with nothing known of where it leads.
fn given(path: &str) -> ContextFolder {
    ContextFolder::as_given(path.to_owned())
}

#[test]
fn a_new_terminal_is_asked_about_once() {
    let (mut h, t, calls) = started_in("/p");
    reports(&mut h, t, "/p");
    prompts(&mut h, t);
    assert_eq!(calls.locates(t), [at("/p", "/p")]);
    assert_eq!(calls.refreshes(t), 1, "the prompt looks for a new branch");
}

#[test]
fn the_same_folder_is_asked_about_once() {
    let (mut h, t, calls) = started_in("/p");
    h.terminal(t).set_cwd(Some("/q".to_owned()));
    for _ in 0..50 {
        reports(&mut h, t, "/q");
        prompts(&mut h, t);
    }
    assert_eq!(calls.locates(t), [at("/p", "/p"), at("/q", "/q")]);
    assert_eq!(calls.refreshes(t), 50);
}

/// The canonical path is only for the lookup: what the user sees and where a split starts keep the reported name.
#[test]
fn a_report_carries_both_folders() {
    let (mut h, t, calls) = started_in("/start");
    let _ = h.sent(W);
    h.terminal(t).set_cwd(Some("/m/real".to_owned()));
    reports(&mut h, t, "/l/p");
    assert_eq!(calls.locates(t).last(), Some(&at("/l/p", "/m/real")));
    let title = h.sent(W).into_iter().rev().find_map(|m| match m {
        ServerMsg::Workspace(v) => Some(v.tabs[0].title.as_str().to_owned()),
        _ => None,
    });
    assert_eq!(title.as_deref(), Some("p"));

    h.from(
        W,
        ClientMsg::Split {
            term: t.into(),
            dir: SplitDir::Right,
        },
        RouterHarness::at(0),
    );
    let split = h.specs().pop().expect("the split's terminal");
    assert_eq!(split.1.cwd.as_deref(), Some("/l/p"));
}

#[test]
fn canonical_is_sent_only_for_the_shell_in_front() {
    // A program in front: the shell's own folder says nothing of the one the program reported.
    let (mut h, t, calls) = started_in("/a");
    runs_a_program(&h, t);
    reports(&mut h, t, "/b");
    assert_eq!(calls.locates(t).last(), Some(&given("/b")));

    // A shell whose paths do not name this process's folders, its folder reported or read.
    let (mut h, t, calls) = started_in("/a");
    h.terminal(t).set_cwd_canonical(false);
    h.terminal(t).set_cwd(Some("/b".to_owned()));
    prompts(&mut h, t);
    assert_eq!(calls.locates(t).last(), Some(&given("/b")), "read");
    h.terminal(t).set_cwd(Some("/c".to_owned()));
    reports(&mut h, t, "/c");
    assert_eq!(calls.locates(t).last(), Some(&given("/c")), "reported");

    // Nothing to read: the last known folder, which was asked about already.
    let (h, t, calls) = started_in("/a");
    h.terminal(t).set_cwd(None);
    assert_eq!(h.r.folder_of(t), Some(given("/a")));
    assert_eq!(calls.locates(t), [at("/a", "/a")]);
}

#[test]
fn a_changed_folder_is_read_once() {
    let (mut h, t, calls) = started_in("/p");
    let shell = h.terminal(t);
    shell.set_cwd(Some("/q".to_owned()));
    let reads = shell.cwd_reads();
    assert!(h.r.follow_folder(t), "a new folder is asked about");
    assert_eq!(shell.cwd_reads(), reads + 1);
    assert_eq!(calls.locates(t), [at("/p", "/p"), at("/q", "/q")]);

    assert!(!h.r.follow_folder(t), "the same folder is not");
    assert_eq!(shell.cwd_reads(), reads + 2);
    assert_eq!(calls.locates(t).len(), 2);
}

/// A program in front prints prompts in a loop: the shell behind it cannot have moved, so its folder is not read.
#[test]
fn a_prompt_of_a_program_in_front_only_refreshes() {
    let (mut h, t, calls) = started_in("/p");
    runs_a_program(&h, t);
    h.terminal(t).set_cwd(Some("/q".to_owned()));
    prompts(&mut h, t);
    assert_eq!(calls.locates(t), [at("/p", "/p")]);
    assert_eq!(calls.refreshes(t), 1);
}

/// However a terminal ends, nothing asked about it is kept.
#[test]
fn a_terminal_that_ended_is_forgotten() {
    let (mut h, t, _calls) = started_in("/p");
    for _ in 0..2 {
        let cwd_from = Some(t.into());
        h.from(W, ClientMsg::NewTab { cwd_from }, RouterHarness::at(0));
    }
    let terms = h.r.connections.terms_of(WindowId::from(W));
    let (closed, exited) = (terms[1], terms[2]);
    assert_eq!(h.r.context.asked_about(), [t, closed, exited]);

    h.from(
        W,
        ClientMsg::CloseTerminal {
            term: closed.into(),
        },
        RouterHarness::at(0),
    );
    h.terminal(exited).exit(Some(0));
    h.tick(RouterHarness::at(0));
    assert_eq!(h.r.context.asked_about(), [t]);
}

/// A saved layout of one terminal, number 5, in `/p`.
struct OneSaved;

impl LayoutStore for OneSaved {
    fn load(&self) -> Result<SavedLayout, StoreError> {
        let mut tab = chain(0);
        tab.tree = SavedPane::Leaf(SavedTerminal {
            id: Some(TerminalId::from(5)),
            cwd: Some("/p".to_owned()),
            ..SavedTerminal::default()
        });
        Ok(SavedLayout {
            workspaces: vec![workspace(vec![tab], false)],
        })
    }

    fn save(&self, _: &SavedLayout) -> Result<(), StoreError> {
        Ok(())
    }
}

/// An agent host that keeps the folder each terminal is said to have started in.
#[derive(Default)]
struct Told(parking_lot::Mutex<Vec<Option<String>>>);

impl AgentService for Told {
    fn send(&self, cmd: AgentCmd) {
        if let AgentCmd::TerminalStarted { cwd, .. } = cmd {
            self.0.lock().push(cwd);
        }
    }

    fn launch_plan(&self, _: &AdapterId, _: &LaunchRequest) -> Option<LaunchPlan> {
        None
    }
}

/// A terminal taken over from the keeper: one read and one question, and the agent host is told the folder it found
/// (here the saved one: the OS gives none).
#[test]
fn a_terminal_taken_over_is_asked_about_once() {
    let mut cfg = config();
    let calls = recording_context(&mut cfg);
    let told = Arc::new(Told::default());
    cfg.agents = Arc::clone(&told) as Arc<dyn AgentService>;
    cfg.layouts = Box::new(OneSaved);
    orphan_keeper(&mut cfg, &[5]);
    let mut h = RouterHarness::new(cfg);
    h.r.take_orphans();
    h.r.restore_layouts();

    let t = TerminalId::from(5);
    assert_eq!(h.adopted(), [t]);
    assert_eq!(calls.locates(t), [given("/p")]);
    assert_eq!(h.terminal(t).cwd_reads(), 1);
    assert_eq!(*told.0.lock(), [Some("/p".to_owned())]);
}
