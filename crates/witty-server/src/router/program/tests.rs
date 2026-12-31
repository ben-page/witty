//! When the front program is read, and what the windows, the status and the saved layout say of it.

use witty_core::{ForegroundCommand, LayoutStore, SshProvider, Status, WindowId};
use witty_protocol::{
    AttachTo, ClientMsg, OverviewView, ServerMsg, TerminalView, WireName, WorkspaceView,
};
use witty_pty::testing::TerminalScript;

use super::*;
use crate::router::status::running_tests::{END, PROMPT, START, poll, prints};
use crate::router::test_support::{RouterHarness, capture_logs, config};

fn at(ms: u64) -> Instant {
    RouterHarness::at(ms).at
}

fn program(pid: u32) -> Front {
    Front { pid, shell: false }
}

const READ: Step = Step {
    left: false,
    read: true,
};
const NOTHING: Step = Step {
    left: false,
    read: false,
};

#[test]
fn a_shell_at_its_prompt_is_not_read() {
    let mut look = Look::default();
    let shell = Some(Front {
        pid: 7,
        shell: true,
    });
    assert_eq!(look.poll(shell, START_WINDOW, at(0)), NOTHING);
    assert_eq!(look.poll(shell, START_WINDOW, at(500)), NOTHING);
    assert_eq!(look.poll(None, START_WINDOW, at(1000)), NOTHING);
    assert_eq!(look.found_pid(), None);
}

#[test]
fn a_program_is_read_until_the_window_ends() {
    let mut look = Look::default();
    for ms in [0, 500, 1000] {
        assert_eq!(
            look.poll(Some(program(8)), START_WINDOW, at(ms)),
            READ,
            "{ms} ms"
        );
    }
    for ms in [1001, 1500, 60_000] {
        assert_eq!(
            look.poll(Some(program(8)), START_WINDOW, at(ms)),
            NOTHING,
            "{ms} ms"
        );
    }
}

#[test]
fn a_found_program_is_not_read_again() {
    let mut look = Look::default();
    assert_eq!(look.poll(Some(program(8)), START_WINDOW, at(0)), READ);
    look.found();
    assert_eq!(look.found_pid(), Some(8));
    assert_eq!(look.poll(Some(program(8)), START_WINDOW, at(500)), NOTHING);
    assert_eq!(look.found_pid(), Some(8));
}

#[test]
fn a_change_in_front_ends_the_find_and_starts_afresh() {
    let shell = Some(Front {
        pid: 8,
        shell: true,
    });
    for (what, next, read) in [
        ("another program", Some(program(9)), true),
        ("the shell with the same pid", shell, false),
        ("nothing", None, false),
    ] {
        let mut look = Look::default();
        look.poll(Some(program(8)), START_WINDOW, at(0));
        look.found();
        let step = look.poll(next, START_WINDOW, at(5000));
        assert_eq!(step, Step { left: true, read }, "{what}");
        assert_eq!(look.found_pid(), None, "{what}");
        assert!(!look.poll(next, START_WINDOW, at(5500)).left, "{what}");
    }
    // Nothing was found, so nothing leaves.
    let mut look = Look::default();
    look.poll(Some(program(8)), START_WINDOW, at(0));
    assert_eq!(look.poll(Some(program(9)), START_WINDOW, at(5000)), READ);
}

#[test]
fn a_shell_that_becomes_a_program_is_read() {
    let mut look = Look::default();
    let shell = Some(Front {
        pid: 8,
        shell: true,
    });
    look.poll(shell, START_WINDOW, at(0));
    assert_eq!(look.poll(Some(program(8)), START_WINDOW, at(5000)), READ);
}

/// Window 1 with the Overview open, its first terminal, and what the window was last sent.
struct Rig {
    h: RouterHarness,
    t: TerminalId,
    view: WorkspaceView,
    overview: OverviewView,
    /// The workspace views window 1 was sent so far.
    views: usize,
}

const SSH: u32 = 501;

/// Takes the title away (an empty OSC 2).
const RESET_TITLE: &str = "\x1b]2;\x07";

fn command(argv: &[&str]) -> ForegroundCommand {
    ForegroundCommand {
        name: argv[0].into(),
        argv: argv.iter().map(|a| (*a).to_owned()).collect(),
        stdin_is_terminal: true,
    }
}

impl Rig {
    fn new() -> Self {
        let mut cfg = config();
        cfg.programs = vec![Box::new(SshProvider)];
        let mut h = RouterHarness::new(cfg);
        h.attach(1, AttachTo::Default);
        let now = h.r.now;
        h.from(1, ClientMsg::SubscribeOverview { on: true }, now);
        let t = h.r.connections.terms_of(WindowId::from(1))[0];
        let mut rig = Self {
            h,
            t,
            view: WorkspaceView::default(),
            overview: OverviewView::default(),
            views: 0,
        };
        rig.poll();
        rig
    }

    /// The same, with `ssh build-box` in front and recognised.
    fn in_ssh() -> Self {
        let mut rig = Self::new();
        rig.runs(SSH, &["ssh", "build-box"]);
        rig.poll();
        assert_eq!(rig.title(), "build-box");
        rig
    }

    fn script(&self) -> TerminalScript {
        self.h.terminal(self.t)
    }

    fn shell_pid(&self) -> u32 {
        self.h
            .r
            .terminals
            .get(self.t)
            .expect("its terminal")
            .shell_pid()
    }

    fn runs(&self, pid: u32, argv: &[&str]) {
        self.script().set_foreground_command(Some(command(argv)));
        self.script().set_foreground(Some(pid));
    }

    /// The shell is in front again, as `/proc` shows it.
    fn back_in_the_shell(&self) {
        self.runs(self.shell_pid(), &["fish"]);
    }

    fn prints(&mut self, text: &str) {
        prints(&mut self.h, self.t, text);
        self.receive();
    }

    fn poll(&mut self) {
        poll(&mut self.h);
        self.receive();
    }

    fn polls(&mut self, times: usize) {
        for _ in 0..times {
            self.poll();
        }
    }

    fn receive(&mut self) {
        for m in self.h.sent(1) {
            match m {
                ServerMsg::Workspace(v) => {
                    self.view = v;
                    self.views += 1;
                }
                ServerMsg::Overview(v) => self.overview = v,
                _ => {}
            }
        }
    }

    fn terminal(&self) -> &TerminalView {
        let id = self.t.into();
        self.view
            .terminals
            .iter()
            .find(|v| v.id == id)
            .expect("the terminal's view")
    }

    fn title(&self) -> &str {
        &self.terminal().title
    }

    /// The label of the place the window was sent.
    fn place(&self) -> Option<&str> {
        self.terminal().place.as_ref().map(|p| p.label.as_str())
    }

    /// How often the name of the program in front was read, and how often its arguments were too.
    fn reads(&self) -> (usize, usize) {
        (self.script().name_reads(), self.script().argument_reads())
    }

    fn status(&self) -> Status {
        self.h.r.status.board().status(self.t)
    }

    /// Opens another tab, so that the end of this terminal does not close the window.
    fn open_tab(&mut self) {
        let now = self.h.r.now;
        self.h.from(1, ClientMsg::NewTab { cwd_from: None }, now);
        self.receive();
    }
}

#[test]
fn a_second_look_finds_ssh_when_the_first_saw_the_shell() {
    let mut rig = Rig::new();
    rig.runs(SSH, &["fish"]);
    rig.poll();
    assert_eq!(rig.place(), None);
    rig.runs(SSH, &["ssh", "build-box"]);
    rig.poll();
    assert_eq!(rig.title(), "build-box");
    assert_eq!(rig.reads(), (2, 1), "the shell's name, then all of ssh's");
}

#[test]
fn a_launched_ssh_is_named_after_a_slow_login_shell() {
    let mut rig = Rig::new();
    rig.h.r.status.mark_command(rig.t);
    let pid = rig.shell_pid();
    rig.runs(pid, &["bash", "-lc", "exec ssh build-box"]);
    rig.polls(10);
    assert_eq!(rig.place(), None);
    rig.runs(pid, &["ssh", "build-box"]);
    rig.poll();
    assert_eq!(rig.title(), "build-box");
}

#[test]
fn a_terminal_is_read_only_while_a_look_can_find_something() {
    let mut rig = Rig::new();
    rig.back_in_the_shell();
    rig.polls(5);
    assert_eq!(rig.reads(), (0, 0), "a shell at its prompt");

    rig.runs(600, &["vim", "ssh"]);
    rig.polls(10);
    assert_eq!(rig.reads(), (3, 0), "a program nobody knows, for 1 s");

    rig.runs(SSH, &["ssh", "build-box"]);
    rig.polls(10);
    assert_eq!(rig.reads(), (4, 1), "a program that was found");

    let mut rig = Rig::new();
    rig.h.r.status.mark_command(rig.t);
    rig.runs(rig.shell_pid(), &["vim"]);
    rig.polls(100);
    assert_eq!(rig.reads(), (61, 0), "a launched command, for 30 s");
}

/// A second question could name another process than the one whose arrival or exit the poll goes by.
#[test]
fn a_find_goes_by_the_process_the_poll_saw() {
    let mut rig = Rig::new();
    let asked = rig.script().foreground_reads();
    rig.poll();
    let each_poll = rig.script().foreground_reads() - asked;
    rig.runs(SSH, &["ssh", "build-box"]);
    rig.poll();
    assert_eq!(rig.place(), Some("build-box"));
    assert_eq!(rig.script().foreground_reads(), asked + 2 * each_poll);
}

#[test]
fn a_server_without_providers_reads_nothing() {
    let mut h = RouterHarness::new(config());
    h.attach(1, AttachTo::Default);
    let t = h.r.connections.terms_of(WindowId::from(1))[0];
    h.terminal(t).set_foreground(Some(SSH));
    poll(&mut h);
    poll(&mut h);
    assert_eq!(h.terminal(t).name_reads(), 0);
}

#[test]
fn a_shell_that_execs_ssh_is_named() {
    let mut rig = Rig::new();
    rig.prints(START);
    rig.script().set_replaced(true);
    rig.runs(rig.shell_pid(), &["ssh", "build-box"]);
    rig.poll();
    assert_eq!(rig.title(), "build-box");
    // Its pid is still the shell's when the remote shell marks a prompt.
    rig.prints(&format!("{END}{PROMPT}"));
    rig.poll();
    assert_eq!(rig.title(), "build-box");
    assert!(rig.h.r.running(rig.t));
    assert!(rig.h.r.running_now(rig.t), "closing it asks first");
}

#[test]
fn one_ssh_after_another_starts_afresh() {
    for next in ["db-1", "build-box"] {
        let mut rig = Rig::in_ssh();
        rig.prints("\x1b]2;htop\x07");
        rig.poll();
        assert_eq!(rig.title(), "build-box · htop");
        let views = rig.views;
        rig.runs(SSH + 1, &["ssh", next]);
        rig.poll();
        assert_eq!(rig.title(), next, "the old host's title is gone");
        assert_eq!(rig.place(), Some(next));
        assert_eq!(rig.views, views + 1, "one view for one poll");
    }
}

/// `state=working` with the title "deploy", in base64.
const DEPLOY: &str = "\x1b]7501;state=working:title=ZGVwbG95\x07";

/// ssh with a prompt, and ssh that runs one command.
const OLD_SSH: [&[&str]; 2] = [&["ssh", "build-box"], &["ssh", "build-box", "make"]];

#[test]
fn a_program_status_goes_with_its_host() {
    for old in OLD_SSH {
        let mut rig = Rig::new();
        rig.runs(SSH, old);
        rig.poll();
        rig.prints(DEPLOY);
        rig.poll();
        assert_eq!(rig.title(), "build-box · deploy");
        assert_eq!(rig.status(), Status::Working);
        // No poll, mark or title shows the shell between the two.
        rig.runs(SSH + 1, &["ssh", "db-1"]);
        rig.polls(3);
        assert_eq!(rig.title(), "db-1", "after {old:?}");
        assert_ne!(rig.status(), Status::Working, "after {old:?}");
    }
}

/// `ssh a; ssh b` and `ssh a; make` on one line: a poll that sees the shell between the two makes no difference.
#[test]
fn a_shell_no_poll_saw_changes_no_status() {
    let after = |old: &[&str], next: &[&str], exit: u32, seen: bool| {
        let mut rig = Rig::new();
        rig.prints(&format!("{PROMPT}{START}"));
        rig.runs(SSH, old);
        rig.polls(30);
        rig.prints(DEPLOY);
        rig.poll();
        if seen {
            rig.back_in_the_shell();
            rig.poll();
        }
        rig.runs(SSH + 1, next);
        let mut shown = Vec::new();
        for _ in 0..25 {
            rig.poll();
            shown.push((rig.status(), rig.title().to_owned()));
        }
        rig.back_in_the_shell();
        rig.prints(&format!("\x1b]133;D;{exit}\x07{PROMPT}"));
        rig.polls(2);
        shown.push((rig.status(), rig.title().to_owned()));
        shown
    };
    for old in OLD_SSH {
        for (next, exit, end) in [
            (&["ssh", "db-1"][..], 255, Status::Failed),
            (&["make"], 0, Status::Done),
            (&["make"], 2, Status::Failed),
        ] {
            let unseen = after(old, next, exit, false);
            let what = format!("{old:?}, then {next:?} with {exit}");
            assert_eq!(unseen, after(old, next, exit, true), "{what}");
            assert_eq!(
                unseen.last().map(|(status, _)| *status),
                Some(end),
                "{what}"
            );
        }
    }
}

/// What the next program says before the poll is its own, and is not thrown away with the old one's.
#[test]
fn what_the_next_program_says_before_the_poll_is_kept() {
    for old in OLD_SSH {
        for (what, says, status) in [
            ("a report", DEPLOY, Status::Working),
            ("a bell", "\x07", Status::NeedsYou),
            ("a notification", "\x1b]9;ready\x07", Status::NeedsYou),
        ] {
            let mut rig = Rig::new();
            rig.runs(SSH, old);
            rig.poll();
            rig.runs(600, &["make"]);
            rig.prints(says);
            rig.polls(3);
            assert_eq!(rig.status(), status, "{what} after {old:?}");
            assert_eq!(rig.place(), None);
        }
    }
    let mut rig = Rig::in_ssh();
    rig.runs(SSH + 1, &["ssh", "db-1"]);
    rig.prints(DEPLOY);
    rig.polls(3);
    assert_eq!(rig.title(), "db-1 · deploy");

    let mut rig = Rig::in_ssh();
    rig.runs(600, &["make"]);
    rig.prints("\x1b]9;4;1;40\x07");
    rig.polls(3);
    assert!(rig.terminal().progress.is_some());
}

/// The shell can print a status at its prompt. The poll drops it only when it is the first to see the shell back.
#[test]
fn what_the_shell_says_before_the_poll_is_kept() {
    let mut rig = Rig::in_ssh();
    rig.back_in_the_shell();
    rig.prints(DEPLOY);
    rig.polls(3);
    assert_eq!(rig.title(), "deploy");
    assert_eq!(rig.place(), None);
}

/// A host that cannot be shown is no place, so nothing else tells the Overview that the shell is back.
#[test]
fn the_overview_shows_the_shell_back_without_a_place() {
    let mut rig = Rig::new();
    rig.runs(SSH, &["ssh", "build\u{1b}box"]);
    // Later output then changes no status, which the Overview would show.
    rig.prints("$ ");
    rig.polls(3);
    assert_eq!(rig.status(), Status::NewOutput);
    assert_eq!(rig.h.r.programs.found_pid(rig.t), Some(SSH));
    assert!(rig.overview.workspaces[0].tabs[0].terminals[0].busy);
    rig.back_in_the_shell();
    rig.prints(&format!("{END}{PROMPT}"));
    rig.polls(3);
    assert!(!rig.overview.workspaces[0].tabs[0].terminals[0].busy);
}

/// The wrapper connects for longer than the looks last, then becomes `mosh-client` with the same pid.
#[test]
fn a_slow_mosh_is_named_before_and_after_it_connects() {
    let mut rig = Rig::new();
    rig.runs(SSH, &["perl", "/usr/bin/mosh", "build-box"]);
    rig.polls(5);
    assert_eq!(rig.title(), "build-box");
    rig.runs(
        SSH,
        &["mosh-client", "-# build-box |", "192.0.2.1", "60001"],
    );
    rig.polls(20);
    assert_eq!(rig.title(), "build-box");
    assert_eq!(rig.reads(), (1, 1));
}

#[test]
fn another_program_after_ssh_has_no_place() {
    let mut rig = Rig::in_ssh();
    rig.runs(SSH + 1, &["vim"]);
    rig.poll();
    assert_eq!(rig.place(), None);
    assert_ne!(rig.title(), "build-box");
}

#[test]
fn a_place_without_a_new_title_is_sent() {
    let mut rig = Rig::new();
    let now = rig.h.r.now;
    let tab = rig.view.tabs[0].id;
    let title = Some(WireName::cut("deploys"));
    rig.h.from(1, ClientMsg::RenameTab { tab, title }, now);
    rig.poll();
    let views = rig.views;
    // The program's own title is already the host's name.
    rig.prints("\x1b]2;build-box\x07");
    rig.runs(SSH, &["ssh", "build-box"]);
    rig.poll();
    assert_eq!(rig.view.tabs[0].title, "deploys");
    assert_eq!(rig.place(), Some("build-box"));
    assert!(rig.views > views);
    rig.poll();
    let shown = &rig.overview.workspaces[0].tabs[0].terminals[0].view;
    assert!(shown.place.is_some(), "the Overview has it too");
}

#[test]
fn a_remote_shells_marks_keep_the_place() {
    let mut rig = Rig::in_ssh();
    // Every mark of a remote shell, with the command it ran failing.
    rig.prints(&format!("{PROMPT}{START}\x1b]133;D;1\x07{PROMPT}"));
    assert_eq!(rig.place(), Some("build-box"));
    rig.prints("\x1b]2;htop\x07");
    rig.poll();
    assert_eq!(rig.title(), "build-box · htop");
    assert_eq!(rig.reads(), (1, 1));
    // Its prompt stays too: a minute of silence is no work.
    rig.polls(120);
    assert_ne!(rig.status(), Status::Working);
}

#[test]
fn a_local_mark_ends_the_place_before_the_next_poll() {
    let mut rig = Rig::in_ssh();
    rig.prints("\x1b]2;htop\x07");
    rig.back_in_the_shell();
    rig.prints(&format!("{END}{PROMPT}"));
    let info = rig.h.r.model.terminal(rig.t).expect("its record");
    assert_eq!(info.place, None);
    assert!(!info.title_from_place);
    assert_ne!(info.title, "htop");
}

#[test]
fn the_shells_title_before_the_poll_ends_the_place_and_is_kept() {
    for custom in [false, true] {
        let mut rig = Rig::in_ssh();
        if custom {
            let tab = rig.view.tabs[0].id;
            let title = Some(WireName::cut("deploys"));
            let now = rig.h.r.now;
            rig.h.from(1, ClientMsg::RenameTab { tab, title }, now);
        }
        rig.prints("\x1b]2;htop\x07");
        rig.poll();
        assert_eq!(rig.title(), "build-box · htop");
        rig.back_in_the_shell();
        rig.prints("\x1b]2;~/app\x07");
        assert_eq!(rig.place(), None, "sent before the poll, custom: {custom}");
        assert_eq!(rig.title(), "~/app");
        rig.poll();
        assert_eq!(rig.place(), None);
        assert_eq!(rig.title(), "~/app", "the poll keeps it");
    }
}

/// The shell's title is the host's name, as in a folder called that: only the place tells the two views apart.
#[test]
fn a_place_that_ends_without_a_new_name_is_sent() {
    let mut rig = Rig::in_ssh();
    rig.back_in_the_shell();
    rig.prints("\x1b]2;build-box\x07");
    assert_eq!(rig.title(), "build-box");
    assert_eq!(rig.place(), None);
}

/// A shell's return would drop what the next program reports of its work.
#[test]
fn a_title_of_the_next_program_is_not_the_shells_return() {
    let mut rig = Rig::in_ssh();
    rig.runs(600, &["make"]);
    rig.prints("\x1b]7501;state=working\x07");
    rig.prints("\x1b]2;all\x07");
    let info = rig.h.r.model.terminal(rig.t).expect("its record");
    assert_eq!(info.place, None);
    assert_eq!(rig.status(), Status::Working);
}

#[test]
fn a_title_reset_before_the_poll_ends_the_place() {
    let mut rig = Rig::in_ssh();
    rig.back_in_the_shell();
    rig.prints(RESET_TITLE);
    assert_eq!(rig.place(), None);
    assert_eq!(rig.title(), "terminal");
}

#[test]
fn a_title_while_ssh_is_in_front_is_the_places() {
    let mut rig = Rig::in_ssh();
    rig.prints("\x1b]2;htop\x07");
    rig.poll();
    assert_eq!(rig.title(), "build-box · htop");
    rig.prints(RESET_TITLE);
    rig.poll();
    assert_eq!(rig.title(), "build-box");
    assert_eq!(rig.reads(), (1, 1), "still the first find");
}

#[test]
fn a_title_asks_what_is_in_front_only_with_a_recognised_program() {
    let mut rig = Rig::new();
    for (what, pid) in [("a shell", rig.shell_pid()), ("another program", 600)] {
        rig.runs(pid, &["vim"]);
        rig.poll();
        let reads = rig.script().foreground_reads();
        rig.prints(&format!("\x1b]2;~/app\x07{RESET_TITLE}"));
        assert_eq!(rig.script().foreground_reads(), reads, "{what}");
    }
    let mut rig = Rig::in_ssh();
    let reads = rig.script().foreground_reads();
    rig.prints("\x1b]2;htop\x07");
    assert_eq!(rig.script().foreground_reads(), reads + 1, "ssh");
}

/// The shell's title can come before its end mark, and before the poll.
#[test]
fn a_title_first_leaves_the_end_of_ssh_judged_as_it_was() {
    for (exit, failed) in [(255, true), (1, false)] {
        for poll_between in [false, true] {
            let mut rig = Rig::new();
            rig.prints(&format!("{PROMPT}{START}"));
            rig.runs(SSH, &["ssh", "build-box"]);
            rig.polls(30);
            rig.back_in_the_shell();
            rig.prints("\x1b]2;~/app\x07");
            assert_eq!(rig.place(), None);
            if poll_between {
                rig.poll();
            }
            assert_ne!(rig.status(), Status::Working);
            rig.prints(&format!("\x1b]133;D;{exit}\x07{PROMPT}"));
            rig.polls(2);
            let what = format!("exit {exit}, poll between: {poll_between}");
            assert_eq!(rig.status() == Status::Failed, failed, "{what}");
            assert_ne!(rig.status(), Status::Done, "{what}");
        }
    }
}

/// No poll sees the shell between the two, only its title does.
#[test]
fn one_ssh_after_another_with_a_title_between_starts_afresh() {
    for (pid, host) in [(SSH + 1, "db-1"), (SSH, "build-box")] {
        let mut rig = Rig::new();
        rig.prints(&format!("{PROMPT}{START}"));
        rig.runs(SSH, &["ssh", "build-box"]);
        rig.polls(30);
        rig.prints("\x1b]2;htop\x07");
        rig.back_in_the_shell();
        rig.prints("\x1b]2;~/app\x07");
        // The view of the title before it is still paced.
        let info = rig.h.r.model.terminal(rig.t).expect("its record");
        assert_eq!(info.place, None);
        rig.runs(pid, &["ssh", host]);
        rig.poll();
        assert_eq!(rig.title(), host);
        assert_eq!(rig.place(), Some(host));
        // Its time is its own: losing it at once is no lost connection of the first one's length.
        rig.back_in_the_shell();
        rig.prints(&format!("\x1b]133;D;255\x07{PROMPT}"));
        rig.polls(2);
        assert_ne!(rig.status(), Status::Failed, "{host}");
        assert_eq!(rig.title(), "~/app", "the shell's title is still there");
    }
}

#[test]
fn an_ssh_brought_back_between_two_polls_is_named_again() {
    let mut rig = Rig::in_ssh();
    rig.back_in_the_shell();
    rig.prints(&format!("\x1b]133;D;148\x07{PROMPT}"));
    assert_eq!(
        rig.h.r.model.terminal(rig.t).expect("its record").place,
        None
    );
    rig.prints(START);
    rig.runs(SSH, &["ssh", "build-box"]);
    rig.poll();
    assert_eq!(rig.place(), Some("build-box"));
}

#[test]
fn a_lost_connection_fails_by_the_mark_and_by_the_poll() {
    for poll_first in [false, true] {
        let mut rig = Rig::new();
        rig.prints(&format!("{PROMPT}{START}"));
        rig.runs(SSH, &["ssh", "build-box"]);
        rig.poll();
        rig.polls(30);
        assert_ne!(rig.status(), Status::Working, "a prompt is no work");
        rig.back_in_the_shell();
        if poll_first {
            rig.poll();
        }
        rig.prints(&format!("\x1b]133;D;255\x07{PROMPT}"));
        rig.polls(2);
        assert_eq!(rig.status(), Status::Failed, "poll first: {poll_first}");
        assert_eq!(rig.place(), None);
    }
}

#[test]
fn an_idle_ssh_prompt_is_not_working() {
    let mut rig = Rig::new();
    rig.prints(&format!("{PROMPT}{START}"));
    rig.runs(600, &["make"]);
    rig.polls(30);
    assert_eq!(rig.status(), Status::Working, "any other program is");

    let mut rig = Rig::new();
    rig.prints(&format!("{PROMPT}{START}"));
    rig.runs(SSH, &["ssh", "build-box"]);
    rig.polls(30);
    assert_ne!(rig.status(), Status::Working);
}

#[test]
fn a_place_is_not_saved() {
    let mut rig = Rig::new();
    // The first save of an empty folder: a later one counts up in the file.
    let saved = |rig: &Rig| {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = witty_persist::JsonLayoutStore::new(dir.path());
        store.save(&rig.h.r.model.saved_layout()).expect("save");
        std::fs::read(dir.path().join("layouts.json")).expect("the file")
    };
    rig.prints("\x1b]2;~/app\x07");
    let without = saved(&rig);
    rig.runs(SSH, &["ssh", "build-box"]);
    rig.poll();
    assert_eq!(rig.place(), Some("build-box"));
    assert_eq!(saved(&rig), without);
}

#[test]
fn a_closed_terminal_is_forgotten() {
    let mut rig = Rig::in_ssh();
    rig.open_tab();
    rig.script().exit(Some(0));
    let now = rig.h.r.now;
    rig.h.tick(now);
    assert!(!rig.h.r.programs.looks.contains_key(&rig.t));
}

#[test]
fn no_argument_is_logged() {
    let logs = capture_logs(|| {
        let mut rig = Rig::new();
        rig.runs(600, &["psql", "postgres://me:hunter2@db-1/staging"]);
        rig.poll();
        rig.runs(SSH, &["ssh", "build-box", "PGPASSWORD=hunter2 psql"]);
        rig.poll();
        assert_eq!(rig.place(), Some("build-box"));
        rig.back_in_the_shell();
        rig.poll();
    });
    assert!(!logs.contains("hunter2"), "{logs}");
}
