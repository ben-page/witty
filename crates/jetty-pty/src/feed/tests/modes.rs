//! The input modes are published by the time anyone hears of the output that set them.

use jetty_term::InputModes;

use super::*;

/// A sink that looks at the published modes in every call.
struct Looking {
    state: SharedTerm,
    seen: Mutex<Vec<(&'static str, InputModes)>>,
}

impl Looking {
    /// Puts a looking sink in place of `f`'s own.
    fn install(f: &mut Fixture) -> Arc<Self> {
        let sink = Arc::new(Self {
            state: f.feeder.state.clone(),
            seen: Mutex::default(),
        });
        f.feeder.sink = Arc::clone(&sink) as Arc<dyn TerminalSink>;
        sink
    }

    fn look(&self, call: &'static str) {
        self.seen.lock().push((call, self.state.input_modes()));
    }
}

impl TerminalSink for Looking {
    fn damaged(&self, _t: TerminalId) {
        self.look("damaged");
    }
    fn events(&self, _t: TerminalId, _ev: Vec<TermEvent>) {
        self.look("events");
    }
    fn exited(&self, _t: TerminalId, _code: Option<i32>) {}
}

/// A [`Script`] that looks at the published modes before each read.
struct LookingScript {
    script: Script,
    before_reads: Vec<InputModes>,
}

impl Source for LookingScript {
    fn front(&mut self) -> Option<Front> {
        self.script.front()
    }
    fn is_elsewhere(&mut self, pid: u32) -> bool {
        self.script.is_elsewhere(pid)
    }
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.before_reads.push(self.script.state.input_modes());
        self.script.read(buf)
    }
    fn ready(&mut self) -> bool {
        self.script.ready()
    }
    fn wait(&mut self, timeout: Option<Duration>) -> Wait {
        self.script.wait(timeout)
    }
    fn now(&self) -> Instant {
        self.script.now()
    }
    fn recheck(&mut self) -> bool {
        self.script.recheck()
    }
}

/// The input modes of a fresh terminal fed `output`.
fn modes_after(output: &[u8]) -> InputModes {
    let mut state = TermState::new(80, 24, 100);
    state.feed(output, Instant::now(), &mut EventBatch::new());
    state.input_modes()
}

#[test]
fn modes_are_published_before_anyone_hears_of_the_output() {
    let mut f = fixture();
    let sink = Looking::install(&mut f);
    // Cursor keys; then a shell mark with a mode on each side of it.
    let first = b"\x1b[?1h";
    let second = b"\x1b[?2004h\x1b]133;A\x07\x1b[?1004h";
    let (fresh, after_first) = (modes_after(b""), modes_after(first));
    let after_both = modes_after(&[&first[..], second].concat());
    assert!(fresh != after_first && after_first != after_both);

    let mut src = LookingScript {
        script: f.script(&[first, second], false),
        before_reads: Vec::new(),
    };
    f.feeder
        .batch(&mut src, &mut f.elsewhere, &mut f.buf, &mut f.events);
    assert_eq!(src.before_reads, [fresh, after_first]);
    assert_eq!(
        *sink.seen.lock(),
        [("events", after_both), ("damaged", after_both)]
    );
}

#[test]
fn a_held_update_does_not_hold_back_its_modes() {
    let mut f = fixture();
    let sink = Looking::install(&mut f);
    let mut src = f.waits(vec![
        step(0, Answer::Output(b"\x1b[?2026h\x1b[?2004hheld")),
        step(1000, Answer::TimedOut),
        step(1000, Answer::End),
    ]);
    assert!(matches!(f.run(&mut src), End::Eof));
    assert_eq!(f.feeder.state.with(|s| s.sync_deadline()), None);
    let seen: Vec<_> = sink
        .seen
        .lock()
        .iter()
        .map(|(call, modes)| (*call, modes.bracketed_paste()))
        .collect();
    // The batch's signal, sent while the update holds the frame, then the timeout's, which shows it. An update holds
    // back the frame, not the modes, so the first signal already finds them.
    assert_eq!(seen, [("damaged", true), ("damaged", true)]);
}
