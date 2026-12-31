//! A title that comes before the first poll has seen the program that is in front now.

use super::*;

/// What a remote shell sets on a quick login.
const REMOTE: &str = "\x1b]2;me@build-box: work\x07";

/// Output that shows nothing and sets nothing.
const NO_TITLE: &str = "\x1b[m";

fn title(text: &str) -> String {
    format!("\x1b]2;{text}\x07")
}

impl Rig {
    /// The title the model has, and whether it counts as the place's.
    fn own_title(&self) -> (&str, bool) {
        let info = self.h.r.model.terminal(self.t).expect("its record");
        (&info.title, info.title_from_place)
    }

    /// How often the router asked what is in front while it handled `text`.
    fn asks_for(&mut self, text: &str) -> usize {
        let before = self.script().foreground_reads();
        self.prints(text);
        self.script().foreground_reads() - before
    }
}

#[test]
fn a_remote_title_before_the_poll_is_the_places() {
    for launched in [false, true] {
        let mut rig = Rig::new();
        rig.prints(&title("~/app"));
        rig.poll();
        let pid = if launched {
            // As it is from the start, before any poll.
            rig.h.r.status.mark_command(rig.t);
            rig.h.r.programs.forget(rig.t);
            rig.shell_pid()
        } else {
            SSH
        };
        rig.runs(pid, &["ssh", "build-box"]);
        rig.prints(REMOTE);
        assert_eq!(rig.own_title(), ("me@build-box: work", true));
        assert_eq!(rig.h.r.programs.found_pid(rig.t), Some(pid));
        rig.poll();
        assert_eq!(rig.title(), "build-box · work", "launched: {launched}");
        assert_eq!(rig.place(), Some("build-box"));
        assert_eq!(rig.reads(), (1, 1), "the poll reads nothing more");
        rig.runs(600, &["make"]);
        rig.polls(2);
        assert_eq!(rig.place(), None);
        assert_eq!(rig.title(), "terminal", "the remote title went with ssh");
    }
}

/// The tab's name stays the same, so only the place tells the two views apart.
#[test]
fn a_place_found_by_a_title_is_sent_without_a_new_name() {
    let mut rig = Rig::new();
    rig.prints(&title("build-box"));
    rig.polls(2);
    assert_eq!((rig.title(), rig.place()), ("build-box", None));
    rig.runs(SSH, &["ssh", "build-box"]);
    rig.prints(&title("me@build-box"));
    assert_eq!((rig.title(), rig.place()), ("build-box", Some("build-box")));
}

/// The first poll can come between the two steps of a start, and see the shell's name.
#[test]
fn a_remote_title_between_two_looks_is_the_places() {
    let mut rig = Rig::new();
    rig.runs(SSH, &["fish"]);
    rig.poll();
    rig.runs(SSH, &["ssh", "build-box"]);
    rig.prints(REMOTE);
    assert_eq!(rig.own_title(), ("me@build-box: work", true));
}

#[test]
fn a_title_reset_before_the_poll_finds_the_place() {
    let mut rig = Rig::new();
    rig.prints(&title("~/app"));
    rig.runs(SSH, &["ssh", "build-box"]);
    rig.prints(RESET_TITLE);
    assert_eq!(rig.h.r.programs.found_pid(rig.t), Some(SSH));
    rig.poll();
    assert_eq!(rig.title(), "build-box");
}

/// The local shell names the command it is about to run, and the router can be late with that.
#[test]
fn the_command_the_shell_was_about_to_run_is_its_own_title() {
    for text in [
        "ssh build-box",
        "~/app - ssh",
        "ssh: ~/app",
        "[ssh] build-box",
        "/usr/bin/ssh build-box",
        "mosh build-box",
        "fish mosh",
    ] {
        let mut rig = Rig::new();
        rig.runs(SSH, &["ssh", "build-box"]);
        rig.prints(&title(text));
        assert_eq!(rig.own_title(), (text, false));
        rig.poll();
        assert_eq!(rig.title(), "build-box", "{text}");
        // A later one is the far side's, unless it starts with the command.
        rig.prints(&title("~/app - ssh"));
        rig.poll();
        assert_eq!(rig.title(), "build-box · ~/app - ssh");
    }
    for text in ["me@ssh-box: ~", "[ssh-box] ~", "ssh.example.com: ~", "sshd"] {
        let mut rig = Rig::new();
        rig.runs(SSH, &["ssh", "build-box"]);
        rig.prints(&title(text));
        assert_eq!(rig.own_title(), (text, true));
    }
}

#[test]
fn a_title_of_the_next_ssh_before_the_poll_is_its_own() {
    let mut rig = Rig::in_ssh();
    rig.runs(SSH + 1, &["ssh", "db-1"]);
    assert_eq!(rig.asks_for(&title("work")), 1);
    rig.poll();
    assert_eq!(rig.title(), "db-1 · work");
}

/// One question for each title, whatever is in front, and a read only while a look can still find something.
#[test]
fn a_title_asks_once_what_is_in_front() {
    let mut rig = Rig::new();
    let titles = [&title("~/app"), RESET_TITLE, &title("~/src")];
    for text in titles {
        assert_eq!(rig.asks_for(text), 1, "a shell at its prompt");
    }
    rig.prints(START);
    let names = rig.script().replaced_reads();
    for text in titles {
        assert_eq!(rig.asks_for(text), 1, "a shell that runs a function");
    }
    assert_eq!(rig.script().replaced_reads(), names, "its name is not read");
    assert_eq!(rig.reads(), (0, 0));

    rig.runs(600, &["vim"]);
    for text in titles {
        assert_eq!(rig.asks_for(text), 1, "a program nobody knows");
    }
    assert_eq!(rig.reads(), (3, 0), "one name for each title");
    rig.poll();
    rig.back_in_the_shell();
    let names = rig.script().replaced_reads();
    for text in titles {
        assert_eq!(rig.asks_for(text), 1, "the shell again, before a poll");
    }
    assert_eq!(rig.script().replaced_reads(), names, "its name is not read");
    assert_eq!(rig.reads(), (4, 0));
    rig.runs(600, &["vim"]);
    rig.polls(5);
    assert_eq!(rig.reads(), (6, 0), "one for each poll of 1 s");
    for text in titles {
        assert_eq!(rig.asks_for(text), 1, "a program nobody knows, later");
    }
    assert_eq!(rig.reads(), (6, 0), "the look has ended");

    rig.runs(SSH, &["ssh", "build-box"]);
    for text in titles {
        assert_eq!(rig.asks_for(text), 1, "ssh");
    }
    assert_eq!(rig.reads(), (7, 1), "found by the first");
    rig.back_in_the_shell();
    assert_eq!(rig.asks_for(&title("~/app")), 1, "ssh has left");
}

/// A program that replaced the shell keeps its pid, and its look ends as any other's does.
#[test]
fn a_title_of_a_program_that_replaced_the_shell_reads_nothing_after_its_look() {
    let mut rig = Rig::new();
    rig.prints(START);
    rig.script().set_replaced(true);
    rig.runs(rig.shell_pid(), &["vim"]);
    rig.polls(5);
    let names = rig.script().replaced_reads();
    let reads = rig.reads();
    for _ in 0..3 {
        rig.prints(&title("~/app"));
    }
    assert_eq!(rig.script().replaced_reads(), names);
    assert_eq!(rig.reads(), reads);
}

/// The time to look counts from the poll: a title must not use it up.
#[test]
fn a_title_that_finds_nothing_leaves_the_poll_its_time() {
    let mut rig = Rig::new();
    rig.runs(SSH, &["sh", "connect.sh"]);
    rig.prints(&title("connect.sh"));
    rig.polls(2);
    assert_eq!(rig.place(), None);
    rig.runs(SSH, &["ssh", "build-box"]);
    rig.poll();
    assert_eq!(rig.title(), "build-box");
}

/// The statuses that `run` leads to, seen after each step: with a title in the output, and with none.
fn with_and_without_a_title(run: impl Fn(&mut Rig, &str) -> Vec<Status>) -> [Vec<Status>; 2] {
    [&title("work"), NO_TITLE].map(|says| {
        let mut rig = Rig::new();
        rig.prints(&format!("{PROMPT}{START}"));
        run(&mut rig, says)
    })
}

impl Rig {
    /// The status after each of `times` polls.
    fn statuses(&mut self, times: usize) -> Vec<Status> {
        std::iter::repeat_with(|| {
            self.poll();
            self.status()
        })
        .take(times)
        .collect()
    }
}

#[test]
fn a_title_changes_no_status_of_a_program_nobody_knows() {
    // It ends before a poll sees it, so what the shell then says at its prompt stays.
    let [titled, plain] = with_and_without_a_title(|rig, says| {
        rig.runs(600, &["make"]);
        rig.prints(says);
        rig.back_in_the_shell();
        rig.prints(&format!("{END}{PROMPT}{DEPLOY}"));
        rig.statuses(3)
    });
    assert_eq!(titled, plain);
    assert_eq!(plain, [Status::Working; 3]);
    // It comes after another in one command, and works for long.
    let [titled, plain] = with_and_without_a_title(|rig, says| {
        rig.runs(600, &["make"]);
        rig.polls(3);
        rig.back_in_the_shell();
        rig.poll();
        rig.runs(601, &["make"]);
        rig.prints(says);
        let mut shown = rig.statuses(25);
        rig.back_in_the_shell();
        rig.prints(&format!("{END}{PROMPT}"));
        shown.extend(rig.statuses(2));
        shown
    });
    assert_eq!(titled, plain);
    assert_eq!(plain.last(), Some(&Status::Done));
}

#[test]
fn a_title_changes_no_status_of_an_ssh() {
    for (exit, polls, end) in [
        (255, 30, Status::Failed),
        (255, 5, Status::NewOutput),
        (1, 30, Status::NewOutput),
        (0, 30, Status::NewOutput),
        // It ends before a poll sees it.
        (255, 0, Status::NewOutput),
    ] {
        let [titled, plain] = with_and_without_a_title(|rig, says| {
            rig.runs(SSH, &["ssh", "build-box"]);
            rig.prints(says);
            let mut shown = rig.statuses(polls);
            rig.back_in_the_shell();
            rig.prints(&format!("\x1b]133;D;{exit}\x07{PROMPT}"));
            shown.extend(rig.statuses(2));
            shown
        });
        assert_eq!(titled, plain, "{exit} after {polls} polls");
        assert_eq!(plain.last(), Some(&end), "{exit} after {polls} polls");
    }
    // What the shell says at its prompt, before a poll sees that it is back.
    let [titled, plain] = with_and_without_a_title(|rig, says| {
        rig.runs(SSH, &["ssh", "build-box"]);
        rig.prints(says);
        rig.back_in_the_shell();
        rig.prints(&format!("{END}{PROMPT}{DEPLOY}"));
        rig.statuses(3)
    });
    assert_eq!(titled, plain);
    assert_eq!(plain, [Status::Working; 3]);
}

/// Output counts from the title on, which is ssh's own, and never from before it.
#[test]
fn an_ssh_found_by_its_title_works_after_ten_seconds_of_output() {
    let mut rig = Rig::new();
    rig.runs(600, &["make"]);
    for _ in 0..19 {
        rig.prints("building\r\n");
        rig.poll();
    }
    rig.runs(SSH, &["ssh", "build-box"]);
    rig.prints(REMOTE);
    let shown: Vec<_> = (0..30)
        .map(|_| {
            rig.prints("building\r\n");
            rig.poll();
            rig.status()
        })
        .collect();
    let first = shown.iter().position(|s| *s == Status::Working);
    // The first poll is half a second after the title, and has the first output to count.
    assert_eq!(first, Some(20), "{shown:?}");
}

/// A shell without Witty's marks can set its title before its start mark. Once ssh is known, such a mark counts as
/// the far side's, and the end of the command would then say nothing.
#[test]
fn a_title_before_the_start_mark_is_the_shells() {
    let run = |says: &str| {
        let mut rig = Rig::new();
        rig.prints(PROMPT);
        rig.runs(SSH, &["ssh", "build-box"]);
        rig.prints(&format!("{says}{START}"));
        let own = rig.own_title().1;
        rig.polls(30);
        assert_eq!(rig.title(), "build-box");
        rig.back_in_the_shell();
        rig.prints(&format!("\x1b]133;D;255\x07{PROMPT}"));
        rig.polls(2);
        (own, rig.status())
    };
    assert_eq!(run(&title("b")), (false, Status::Failed));
    assert_eq!(run(NO_TITLE), (false, Status::Failed));
}
