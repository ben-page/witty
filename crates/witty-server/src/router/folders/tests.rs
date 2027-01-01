//! What the router asks the context service about a terminal's folder: each folder once, with the canonical path only
//! when the shell's own.

use std::sync::Arc;

use witty_agents::conformance::{ExpectedService, agent_service_conformance};
use witty_agents::{AgentCmd, AgentService};
use witty_core::{
    AdapterId, Branch, ContextAnswer, ContextFolder, ContextKey, GitContext, Launch, LaunchPlan,
    LaunchRequest, LayoutStore, RepoId, SavedLayout, SavedPane, SavedTerminal, StoreError,
    TerminalContext, TerminalId, WindowId,
};
use witty_protocol::{
    AttachTo, ClientMsg, ClientPrefs, LaunchCwd, LaunchPlace, LaunchSpec, ServerMsg, SplitDir,
    WirePath,
};
use witty_pty::testing::ScriptedSpawner;
use witty_term::ports::{
    AdoptSpec, PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

mod nested;

use crate::router::RouterMsg;
use crate::router::restore::cap_tests::{chain, workspace};
use crate::router::test_support::{
    ContextCalls, RouterHarness, config, orphan_keeper, recording_context, router_of,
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

/// The program [`runs_a_program`] started ended: the shell is in front again.
fn program_ended(h: &RouterHarness, t: TerminalId) {
    let shell = h.r.terminals.get(t).expect("its terminal").shell_pid();
    h.terminal(t).set_foreground(Some(shell));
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

/// A program in front prints prompts in a loop: the shell behind it has usually not moved, so its folder is not read. The
/// poll finds it if it has.
#[test]
fn a_prompt_of_a_program_in_front_only_refreshes() {
    let (mut h, t, calls) = started_in("/p");
    runs_a_program(&h, t);
    h.terminal(t).set_cwd(Some("/q".to_owned()));
    prompts(&mut h, t);
    assert_eq!(calls.locates(t), [at("/p", "/p")]);
    assert_eq!(calls.refreshes(t), 1);
}

/// The context service's answer for terminal `t` in `/<repo>`: that repo.
fn answers(h: &mut RouterHarness, t: TerminalId, folder: ContextFolder, repo: &str) {
    let answer = ContextAnswer {
        key: ContextKey::Terminal(t),
        folder,
        ctx: TerminalContext {
            git: Some(GitContext {
                repo: RepoId::new(format!("/{repo}/.git")),
                repo_name: repo.to_owned(),
                worktree: Some(format!("/{repo}")),
                branch: Branch::Unknown,
            }),
        },
    };
    h.msg(RouterMsg::Context(answer), RouterHarness::at(0));
}

/// `cd /a; cd /b` with auto workspace per repo on: the answer for `/a` comes when the terminal is in `/b`, so its
/// workspace does not take `a`'s name and repo on the way.
#[test]
fn an_answer_for_a_folder_already_left_changes_nothing() {
    let (mut h, t, calls) = started_in("/start");
    let mut prefs = ClientPrefs::default();
    prefs.auto_workspace_per_repo = true;
    h.from(W, ClientMsg::SetPrefs(prefs), RouterHarness::at(0));
    for dir in ["/a", "/b"] {
        h.terminal(t).set_cwd(Some(dir.to_owned()));
        reports(&mut h, t, dir);
    }
    assert_eq!(calls.locates(t)[1..], [at("/a", "/a"), at("/b", "/b")]);
    let workspace = |h: &RouterHarness| {
        let wk = h.r.model.workspaces().next().expect("the workspace");
        (wk.name.clone(), wk.repo.clone())
    };
    let before = workspace(&h);

    answers(&mut h, t, at("/a", "/a"), "a");
    assert_eq!(workspace(&h), before);
    assert_eq!(h.r.model.terminal(t).expect("known").context, None);

    answers(&mut h, t, at("/b", "/b"), "b");
    let repo = RepoId::new("/b/.git".to_owned());
    assert_eq!(workspace(&h), ("b".to_owned(), Some(repo)));
}

/// A shell with no prompt marks reported `/p`, and `/q` was reported while a program was in front, so its canonical folder was not asked about.
/// The first new tab from it, once the shell is in front again, waits for a probe. It asks about the terminal too, so the
/// next one does not wait.
#[test]
fn only_the_first_new_tab_from_a_folder_waits_for_a_probe() {
    let (mut h, t, calls) = started_in("/p");
    let mut prefs = ClientPrefs::default();
    prefs.auto_workspace_per_repo = true;
    h.from(W, ClientMsg::SetPrefs(prefs), RouterHarness::at(0));
    reports(&mut h, t, "/p");
    runs_a_program(&h, t);
    reports(&mut h, t, "/q");
    answers(&mut h, t, given("/q"), "q");
    let shell = h.terminal(t);
    shell.set_cwd(Some("/q".to_owned()));
    program_ended(&h, t);
    let new_tab = |h: &mut RouterHarness| {
        let mut spec = LaunchSpec::default();
        spec.cwd = LaunchCwd::FromTerminal(t.into());
        let place = LaunchPlace::NewTab;
        h.from(W, ClientMsg::Launch { spec, place }, RouterHarness::at(0));
    };

    let reads = shell.cwd_reads();
    new_tab(&mut h);
    assert_eq!(shell.cwd_reads(), reads + 1, "one read for both questions");
    assert_eq!(calls.probes(), [at("/q", "/q")]);
    assert_eq!(calls.locates(t).last(), Some(&at("/q", "/q")));
    assert_eq!(h.specs().len(), 1, "the tab waits");
    answers(&mut h, t, at("/q", "/q"), "q");

    new_tab(&mut h);
    assert_eq!(calls.probes().len(), 1, "no second probe");
    assert_eq!(h.specs().len(), 2, "placed at once");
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
        *tab.tree_mut().unwrap() = SavedPane::Leaf(SavedTerminal {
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

/// A terminal taken over from the keeper: one read and one question, and the agent host is told the folder the model
/// has (here the saved one: the OS gives none).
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

/// Starts scripted terminals whose shell the OS finds in `/os`, wherever they were asked to start.
struct StartsInOs(Arc<ScriptedSpawner>);

impl TerminalSpawner for StartsInOs {
    fn spawn(
        &self,
        id: TerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        let io = self.0.spawn(id, spec, sink)?;
        let script = self.0.terminal(id).expect("just started");
        script.set_cwd(Some("/os".to_owned()));
        Ok(io)
    }

    fn adopt(
        &self,
        id: TerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        self.0.adopt(id, spec, sink)
    }
}

/// The agent host is told the folder a terminal was asked to start in, not the one the OS gives: none for a default
/// start, so an agent's monitor does not take the home folder for the agent's.
#[test]
fn the_agent_host_is_told_the_folder_asked_for() {
    for asked in [None, Some("/p".to_owned())] {
        let told = Arc::new(Told::default());
        let mut cfg = config();
        cfg.agents = Arc::clone(&told) as Arc<dyn AgentService>;
        cfg.spawner = Arc::new(StartsInOs(ScriptedSpawner::new()));
        let mut r = router_of(cfg);
        let (_, fx) = r
            .model
            .attach_window_with(WindowId::from(W), asked.clone(), Launch::default())
            .expect("a new workspace");
        r.apply(fx);
        assert_eq!(*told.0.lock(), [asked]);
    }
}

mod views;

#[test]
fn starts_in_os_terminal_contract() {
    let spawner = StartsInOs(ScriptedSpawner::new());
    witty_pty::testing::conformance::spawner(&spawner, Some(&spawner.0));
}

#[test]
fn the_folder_recorder_meets_the_agent_service_contract() {
    let dir = tempfile::tempdir().unwrap();
    let told = Told::default();
    agent_service_conformance(&told, dir.path(), &ExpectedService::default());
    assert_eq!(*told.0.lock(), [Some("/work/project".into())]);
}
