//! The real-shell harness: a shell started in a temporary `HOME`, prepared for integration, driven by typing.
#![allow(clippy::expect_used)]

use std::path::Path;
use std::time::{Duration, Instant};

use super::{Harness, screen, start_spec};
use tempfile::TempDir;
use witty_core::{MarkKind, ShellMark};
use witty_pty::{install_shell_integration, prepare_shell};
use witty_term::TermEvent;
use witty_term::ports::{EmulatorSettings, SpawnSpec};

/// Shell start-up can be slow on a loaded machine; this only bounds a hang.
pub const STARTUP: Duration = Duration::from_secs(20);
pub const STEP: Duration = Duration::from_secs(15);

/// The full path of a required dev tool, or a failure naming it.
pub fn program(name: &str) -> String {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
        .and_then(|p| p.to_str().map(str::to_owned))
        .unwrap_or_else(|| {
            panic!(
                "{name} is not on PATH; it is a required dev tool for the shell integration tests"
            )
        })
}

pub struct Shell {
    pub h: Harness,
    pub tmp: TempDir,
    pub nonce: String,
    pub seen: Vec<TermEvent>,
    /// The program and the environment it got before `prepare_shell`.
    pub program: String,
    pub env: Vec<(String, String)>,
}

/// Starts `name` with a temporary `HOME` holding `files`, prepared for
/// integration (`inject`) or not.
pub fn launch(name: &str, files: &[(&str, &str)], inject: bool) -> Shell {
    launch_with(name, files, inject, &[])
}

/// [`launch`] with `extra` set in the spec's environment; a leading `~/` in
/// a value is the temporary `HOME`.
pub fn launch_with(
    name: &str,
    files: &[(&str, &str)],
    inject: bool,
    extra: &[(&str, &str)],
) -> Shell {
    launch_args(name, &[], files, inject, extra)
}

/// [`launch_with`] with `args` after the program (`-l` for a login shell).
pub fn launch_args(
    name: &str,
    args: &[&str],
    files: &[(&str, &str)],
    inject: bool,
    extra: &[(&str, &str)],
) -> Shell {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    for (rel, text) in files {
        let path = home.join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(&path, text).expect("write dotfile");
    }
    std::fs::create_dir_all(&home).expect("mkdir home");
    let dir = install_shell_integration(&tmp.path().join("si")).expect("install");
    let nonce = witty_platform::random_nonce().expect("nonce");
    let at = |rel: &str| home.join(rel).to_str().expect("utf-8 path").to_owned();
    let mut spec = SpawnSpec {
        shell: std::iter::once(program(name))
            .chain(args.iter().map(|a| (*a).to_owned()))
            .collect(),
        cwd: Some(at("")),
        cancelled: None,
        cols: 80,
        rows: 24,
        emulator: EmulatorSettings {
            colors: None,
            scrollback: 1000,
            kitty_keyboard: false,
            grapheme_clustering: false,
        },
        env: vec![
            ("HOME".into(), at("")),
            ("XDG_CONFIG_HOME".into(), at(".config")),
            ("XDG_DATA_HOME".into(), at(".local/share")),
            ("XDG_STATE_HOME".into(), at(".local/state")),
            ("XDG_CACHE_HOME".into(), at(".cache")),
            ("HISTFILE".into(), at(".history")),
            ("LC_ALL".into(), "C.UTF-8".into()),
        ],
    };
    spec.env
        .retain(|(k, _)| k != "ZDOTDIR" && k != "XDG_DATA_DIRS");
    for (k, v) in extra {
        let v = v.strip_prefix("~/").map_or_else(|| (*v).to_owned(), at);
        spec.env.push(((*k).to_owned(), v));
    }
    let env = spec.env.clone();
    let base = |k: &str| match k {
        "ZDOTDIR" | "XDG_DATA_DIRS" => None,
        _ => std::env::var(k).ok(),
    };
    prepare_shell(&mut spec, Some(&dir), Some(&nonce), inject, &base);
    Shell {
        h: start_spec(spec),
        tmp,
        nonce,
        seen: Vec::new(),
        program: program(name),
        env,
    }
}

impl Shell {
    pub fn path(&self) -> &Path {
        self.tmp.path()
    }

    /// What `-c script` prints in the same shell started without
    /// integration, with `ZDOTDIR` and `XDG_DATA_DIRS` really unset.
    pub fn baseline(&self, script: &str) -> String {
        let out = std::process::Command::new(&self.program)
            .args(["-c", script])
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .env_remove("ZDOTDIR")
            .env_remove("XDG_DATA_DIRS")
            .output()
            .expect("run baseline shell");
        assert!(out.status.success(), "baseline: {out:?}");
        String::from_utf8(out.stdout)
            .expect("utf-8")
            .trim_end()
            .to_owned()
    }

    /// A mark of `kind` carrying this terminal's nonce.
    pub fn authentic(&self, kind: MarkKind) -> TermEvent {
        TermEvent::Shell(ShellMark {
            kind,
            nonce: Some(self.nonce.clone()),
        })
    }

    pub fn is_authentic(&self, ev: &TermEvent, want: impl Fn(&MarkKind) -> bool) -> bool {
        matches!(ev, TermEvent::Shell(m) if m.nonce.as_deref() == Some(self.nonce.as_str()) && want(&m.kind))
    }

    /// Collects events until one at index `from` or later satisfies `pred`;
    /// returns its index.
    pub fn wait_event(
        &mut self,
        what: &str,
        from: usize,
        timeout: Duration,
        pred: impl Fn(&Self, &TermEvent) -> bool,
    ) -> usize {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(i) = self.seen[from..].iter().position(|e| pred(self, e)) {
                return from + i;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match self.h.events.recv_timeout(left) {
                Ok(ev) => self.seen.extend(ev),
                Err(e) => panic!(
                    "{e} waiting for {what}; events: {:?}\nscreen:\n{}",
                    self.seen,
                    screen(&*self.h.io)
                ),
            }
        }
    }

    /// Waits for the first authentic prompt.
    pub fn wait_prompt(&mut self) {
        self.wait_event("the first prompt", 0, STARTUP, |s, e| {
            s.is_authentic(e, |k| *k == MarkKind::PromptStart)
        });
    }

    /// Types `line`, waits for its authentic end mark and the next prompt,
    /// and returns the events from typing to that prompt.
    pub fn run(&mut self, line: &str) -> Vec<TermEvent> {
        self.run_typed(line, line)
    }

    /// [`run`](Self::run) for `typed` bytes (control bytes among them),
    /// naming them `label` in a failure.
    pub fn run_typed(&mut self, typed: &str, label: &str) -> Vec<TermEvent> {
        let from = self.seen.len();
        self.h.io.write(format!("{typed}\r").into_bytes());
        let end = self.wait_event(&format!("the end of {label:?}"), from, STEP, |s, e| {
            s.is_authentic(e, |k| matches!(k, MarkKind::CommandEnd { .. }))
        });
        let prompt = self.wait_event(&format!("the prompt after {label:?}"), end, STEP, |s, e| {
            s.is_authentic(e, |k| *k == MarkKind::PromptStart)
        });
        self.seen[from..=prompt].to_vec()
    }

    /// Waits until a screen line, trailing blanks trimmed, equals `want`.
    pub fn wait_line(&self, want: &str) {
        self.wait_screen(&format!("a line {want:?}"), |s| {
            s.lines().any(|l| l.trim_end() == want)
        });
    }

    pub fn wait_text(&self, want: &str) {
        self.wait_screen(&format!("{want:?} on screen"), |s| s.contains(want));
    }

    pub fn wait_screen(&self, what: &str, cond: impl Fn(&str) -> bool) {
        let deadline = Instant::now() + STEP;
        while Instant::now() < deadline {
            if cond(&screen(&*self.h.io)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!(
            "timed out waiting for {what}; screen:\n{}",
            screen(&*self.h.io)
        );
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.h.io.kill();
    }
}

pub fn str_of(p: &Path) -> &str {
    p.to_str().expect("utf-8 path")
}

/// The command-line (E) texts in `ev` carrying `nonce`.
pub fn command_lines(ev: &[TermEvent], nonce: &str) -> Vec<String> {
    ev.iter()
        .filter_map(|e| match e {
            TermEvent::Shell(ShellMark {
                kind: MarkKind::CommandLine(text),
                nonce: Some(n),
            }) if n == nonce => Some(text.clone()),
            _ => None,
        })
        .collect()
}
