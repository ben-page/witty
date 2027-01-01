//! A program that reports its folder (a nested shell, here) in front of the terminal's own shell.

use super::*;

/// The title of window [`W`]'s first tab, as it was last sent, if anything was.
fn title(h: &mut RouterHarness) -> Option<String> {
    h.sent(W).into_iter().rev().find_map(|m| match m {
        ServerMsg::Workspace(v) => Some(v.tabs[0].title.as_str().to_owned()),
        _ => None,
    })
}

/// The folder a split of terminal `t` starts in.
fn split_starts_in(h: &mut RouterHarness, t: TerminalId) -> Option<String> {
    let dir = SplitDir::Right;
    h.from(
        W,
        ClientMsg::Split {
            term: t.into(),
            dir,
        },
        RouterHarness::at(0),
    );
    h.specs().pop().expect("the split's terminal").1.cwd
}

/// Window [`W`] whose shell is in `/a` and reports no folder, with a nested shell in front that has reported `/b`.
fn nested_in_b() -> (RouterHarness, TerminalId, ContextCalls) {
    let (mut h, t, calls) = started_in("/a");
    runs_a_program(&h, t);
    reports(&mut h, t, "/b");
    assert_eq!(calls.locates(t).last(), Some(&given("/b")));
    (h, t, calls)
}

#[test]
fn a_nested_shells_folder_lasts_as_long_as_the_shell() {
    let (mut h, t, calls) = nested_in_b();
    let _ = h.sent(W);
    for _ in 0..8 {
        h.r.poll_busy_all();
        h.r.observe_unshown_cwds();
    }
    assert_eq!(calls.locates(t), [at("/a", "/a"), given("/b")]);
    assert_eq!(h.r.known_cwd(t).as_deref(), Some("/b"));

    program_ended(&h, t);
    h.terminal(t).set_cwd(Some("/c".to_owned()));
    h.r.poll_busy_all();
    assert_eq!(calls.locates(t).last(), Some(&at("/c", "/c")));
    assert_eq!(title(&mut h).as_deref(), Some("c"));
    assert_eq!(h.r.known_cwd(t).as_deref(), Some("/c"));
}

/// At once, not only after the next poll.
#[test]
fn what_starts_from_the_terminal_starts_in_its_own_shells_folder() {
    let (mut h, t, _) = nested_in_b();
    assert_eq!(split_starts_in(&mut h, t).as_deref(), Some("/b"));
    program_ended(&h, t);
    assert_eq!(h.r.known_cwd(t).as_deref(), Some("/a"));
    assert_eq!(h.r.folder_of(t), Some(at("/a", "/a")));
    assert_eq!(split_starts_in(&mut h, t).as_deref(), Some("/a"));

    let (mut h, t, _) = nested_in_b();
    program_ended(&h, t);
    let ws = h.r.model.workspace_of(t).expect("its workspace");
    let _ = h.r.model.focus(ws, t);
    let fx = h.r.toggle_scratch(ws);
    h.r.apply(fx);
    let scratch = h.specs().pop().expect("the scratch terminal");
    assert_eq!(scratch.1.cwd.as_deref(), Some("/a"));
}

/// The OS gives no folder for the shell: it has the one known before the nested shell.
#[test]
fn the_folder_known_before_comes_back_without_one_from_the_os() {
    let (mut h, t, calls) = nested_in_b();
    h.terminal(t).set_cwd(None);
    program_ended(&h, t);
    h.r.poll_busy_all();
    assert_eq!(calls.locates(t).last(), Some(&given("/a")));
    assert_eq!(h.r.known_cwd(t).as_deref(), Some("/a"));
}

/// A terminal that no window shows is looked at too.
#[test]
fn a_nested_shell_that_ends_unseen_takes_its_folder_along() {
    let (mut h, t, calls) = nested_in_b();
    h.from(W, ClientMsg::Detach, RouterHarness::at(0));
    assert_eq!(h.r.connections.holder_of(t), None);
    program_ended(&h, t);
    for _ in 0..8 {
        h.r.observe_unshown_cwds();
    }
    assert_eq!(calls.locates(t).last(), Some(&at("/a", "/a")));
}

/// A shell that reports its folder is followed by its reports alone, whatever ran in front of it.
#[test]
fn a_shell_that_reports_its_folder_keeps_the_last_report() {
    let (mut h, t, calls) = started_in("/a");
    reports(&mut h, t, "/l/a");
    runs_a_program(&h, t);
    reports(&mut h, t, "/b");
    program_ended(&h, t);
    h.r.poll_busy_all();
    assert_eq!(h.r.known_cwd(t).as_deref(), Some("/b"));
    reports(&mut h, t, "/l/a");
    h.terminal(t).set_cwd(Some("/elsewhere".to_owned()));
    h.r.poll_busy_all();
    assert_eq!(h.r.known_cwd(t).as_deref(), Some("/l/a"));
    assert_eq!(calls.locates(t).len(), 4, "{:?}", calls.locates(t));
}

/// Who is in front is asked once per report, and then only while a program's folder stands.
#[test]
fn a_shell_that_reports_costs_one_look_per_report() {
    let (mut h, t, _) = started_in("/a");
    reports(&mut h, t, "/a");
    let before = h.terminal(t).foreground_reads();
    for _ in 0..8 {
        h.r.observe_cwds(&[t]);
    }
    assert_eq!(h.r.known_cwd(t).as_deref(), Some("/a"));
    assert_eq!(h.terminal(t).foreground_reads(), before);
    reports(&mut h, t, "/a");
    assert_eq!(h.terminal(t).foreground_reads(), before + 1);
}

/// bash and zsh can run a program right after their report, from a prompt hook of the user's, and it is in front when the
/// report is handled. The mark that follows tells a shell that Witty loaded its script into from one that it did not.
#[test]
fn a_program_at_the_prompt_does_not_take_an_integrated_shells_report() {
    for (shell, after) in [("bash", "/link"), ("sh", "/real")] {
        let scripts = tempfile::tempdir().expect("a folder");
        let mut cfg = config();
        cfg.settings.shell = vec![shell.to_owned()];
        cfg.settings.shell_integration = true;
        let dir = witty_pty::install_shell_integration(&scripts.path().join("si"));
        cfg.integration_dir = Some(dir.expect("install"));
        let mut h = RouterHarness::new(cfg);
        h.attach(W, AttachTo::Default);
        let t = h.r.connections.terms_of(WindowId::from(W))[0];
        let env = h.specs().pop().expect("its start").1.env;
        let nonce = env
            .iter()
            .find(|(k, _)| k == "WITTY_SHELL_INTEGRATION_NONCE");
        let nonce = &nonce.expect("a nonce").1;

        h.terminal(t).set_cwd(Some("/real".to_owned()));
        runs_a_program(&h, t);
        prints(
            &mut h,
            t,
            &format!("\x1b]7;file://localhost/link\x07\x1b]133;A;witty={nonce}\x07"),
        );
        program_ended(&h, t);
        h.r.poll_busy_all();
        assert_eq!(h.r.known_cwd(t).as_deref(), Some(after), "{shell}");
    }
}
