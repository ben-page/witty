use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;

use tempfile::TempDir;
use witty_config::{ConfigError, Settings};

use super::super::fake::{FilePort, TestPort};
use super::*;

/// A save delay no test outlasts: a queued save is written only by `settle`,
/// a Save, or the port's end, as the harness contract says.
const NEVER: Duration = Duration::from_secs(3600);

/// The new, empty config files a harness's ports write, each in its own
/// directory, kept until the harness goes.
#[derive(Default)]
struct Files(Vec<TempDir>);

impl Files {
    /// The path of a new config file, not yet written.
    fn path(&mut self) -> PathBuf {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        self.0.push(dir);
        path
    }

    /// A [`FilePort`] over a new file, waking nothing until `set_wake`.
    fn file_port(&mut self) -> FilePort {
        FilePort::start(&self.path(), Settings::default(), NEVER, Box::new(|| {}))
    }
}

/// [`FilePort`]s over new files.
#[derive(Default)]
struct FileHarness(Files);

impl PortHarness for FileHarness {
    type Port = FilePort;
    fn start(&mut self) -> FilePort {
        self.0.file_port()
    }
    fn settle(&self, port: &FilePort) {
        port.settle();
    }
    fn stop(&self, port: &FilePort) {
        stop_with_a_panicking_wake(port);
    }
}

/// [`TestPort`]s with a new file attached, fed nothing.
#[derive(Default)]
struct TestPortHarness(Files);

impl PortHarness for TestPortHarness {
    type Port = TestPort;
    fn start(&mut self) -> TestPort {
        let port = TestPort::default();
        port.attach_file_with_delay(&self.0.path(), Settings::default(), NEVER, Box::new(|| {}));
        port
    }
    fn settle(&self, port: &TestPort) {
        port.settle();
    }
    fn stop(&self, port: &TestPort) {
        port.stop();
    }
}

#[test]
fn the_file_port_meets_the_contract() {
    settings_port_conformance(&mut FileHarness::default());
}

#[test]
fn the_test_port_meets_the_contract() {
    settings_port_conformance(&mut TestPortHarness::default());
}

/// One way a port breaks the contract.
#[derive(Clone, Copy)]
enum Flaw {
    /// `set_wake` drops the wake it is given.
    IgnoresSetWake,
    /// The first two reads come in the wrong order.
    SwapsReads,
    /// `is_running` says true after the thread ended.
    RunsAfterStop,
    /// `is_pending` forgets a saved key before its write.
    ForgetsPending,
}

/// A [`FilePort`] with one flaw.
struct Flawed {
    port: FilePort,
    flaw: Flaw,
    /// The reads taken from `port` and not yet given out.
    reads: Mutex<VecDeque<FileRead>>,
}

impl SettingsPort for Flawed {
    fn discover(&self, installed: witty_config::Installed) {
        self.port.discover(installed);
    }
    fn save(&self, edits: Vec<SettingEdit>) {
        self.port.save(edits);
    }
    fn save_now(&self, edits: Vec<SettingEdit>) -> bool {
        self.port.save_now(edits)
    }
    fn try_read(&self) -> Option<FileRead> {
        let mut reads = self.reads.lock().expect("the flawed port's reads");
        reads.extend(std::iter::from_fn(|| self.port.try_read()));
        match self.flaw {
            Flaw::SwapsReads if reads.len() >= 2 => reads.remove(1),
            _ => reads.pop_front(),
        }
    }
    fn is_pending(&self, key: &str) -> bool {
        !matches!(self.flaw, Flaw::ForgetsPending) && self.port.is_pending(key)
    }
    fn take_errors(&self) -> Vec<ConfigError> {
        self.port.take_errors()
    }
    fn set_wake(&self, wake: Box<dyn Fn() + Send + Sync>) {
        if !matches!(self.flaw, Flaw::IgnoresSetWake) {
            self.port.set_wake(wake);
        }
    }
    fn is_running(&self) -> bool {
        matches!(self.flaw, Flaw::RunsAfterStop) || self.port.is_running()
    }
}

/// [`Flawed`] ports over new files. It stops the inner port, so a port
/// that lies about running or ignores `set_wake` still stops.
struct FlawedHarness(Files, Flaw);

impl PortHarness for FlawedHarness {
    type Port = Flawed;
    fn start(&mut self) -> Flawed {
        Flawed {
            port: self.0.file_port(),
            flaw: self.1,
            reads: Mutex::default(),
        }
    }
    fn settle(&self, port: &Flawed) {
        port.port.settle();
    }
    fn stop(&self, port: &Flawed) {
        stop_with_a_panicking_wake(&port.port);
    }
}

fn flawed(flaw: Flaw) {
    settings_port_conformance(&mut FlawedHarness(Files::default(), flaw));
}

#[test]
#[should_panic(expected = "a wake given by set_wake must be called when a read is ready")]
fn a_port_that_ignores_set_wake_is_caught() {
    flawed(Flaw::IgnoresSetWake);
}

#[test]
#[should_panic(expected = "the first Save's read-back must come first and carry its value")]
fn a_port_that_swaps_two_reads_is_caught() {
    flawed(Flaw::SwapsReads);
}

#[test]
#[should_panic(expected = "a stopped port must not say it runs")]
fn a_port_that_runs_after_stop_is_caught() {
    flawed(Flaw::RunsAfterStop);
}

#[test]
#[should_panic(expected = "after save, its key must be pending until written")]
fn a_port_that_forgets_a_pending_key_is_caught() {
    flawed(Flaw::ForgetsPending);
}
