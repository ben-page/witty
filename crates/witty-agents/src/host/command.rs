//! Running an agent's own command, with a limit on its time and its output.

use std::io::{self, ErrorKind, PipeReader, PipeWriter, Read};
#[cfg(unix)]
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::str::Chars;
use std::time::{Duration, Instant};

use witty_core::{CommandOutput, truncate_chars};
use witty_platform::{
    Pollable, ProcessHandle, Signal, set_nonblocking, signal_group, wait_readable_or_exit,
};

use super::talk::{Talk, Unheard, converse};

/// Most output kept; the rest is read and dropped.
const MAX_OUTPUT: usize = 16 * 1024;
/// Longest line of a program's own words in a reason, in characters.
const MAX_REASON_LINE: usize = 200;
/// Where the commands run. An agent's own command can answer for the folder it runs in, and the server's is any.
pub(super) const FOLDER: &str = "/";
/// The exit code of a command line that the program does not understand.
const USAGE_ERROR: i32 = 2;

/// Runs the commands that wake agents and that change their configuration (ADR-0022). The composition root
/// passes [`SystemRunner`]; a test fakes it.
pub trait CommandRunner: Send + Sync {
    /// Runs `argv`, program first (a path, or a name to look up on the `PATH` of `env`), with no input and with `env`
    /// as its whole environment, for `limit` at most. Returns what it printed on its standard output, cut short, if it
    /// succeeded.
    ///
    /// Called on a thread of its own, so it may block that long.
    ///
    /// # Errors
    /// Why it did not succeed, for the user to read: one short line.
    fn run(
        &self,
        argv: &[String],
        env: &[(String, String)],
        limit: Duration,
    ) -> Result<String, String> {
        let output = self.ask(argv, env, limit)?;
        if output.code == 0 {
            return Ok(output.stdout);
        }
        Err(why_failed(argv, &output))
    }

    /// [`run`](Self::run), for a command whose failure can be its answer: gives what it printed either way.
    ///
    /// # Errors
    /// Why it did not come to an end: it was not found or took too long, say.
    fn ask(
        &self,
        argv: &[String],
        env: &[(String, String)],
        limit: Duration,
    ) -> Result<CommandOutput, String>;

    /// Runs `argv` as [`run`](Self::run) does, but with `talk` at its input and output, and ends it when the talk is
    /// over.
    ///
    /// # Errors
    /// What the talk ended with, or why there was none, for the user to read: one short line.
    fn talk(
        &self,
        argv: &[String],
        env: &[(String, String)],
        limit: Duration,
        talk: &mut dyn Talk,
    ) -> Result<(), String>;
}

/// [`CommandRunner`] with real processes. A command that is not done in time is killed together with what it started,
/// as far as that stayed in its process group. What a finished command leaves running lives on.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemRunner;

impl CommandRunner for SystemRunner {
    fn ask(
        &self,
        argv: &[String],
        env: &[(String, String)],
        limit: Duration,
    ) -> Result<CommandOutput, String> {
        let (name, rest) = named(argv)?;
        let (status, said) =
            supervise(&argv[0], rest, env, limit).map_err(|e| e.words(&name, limit))?;
        let [stdout, stderr] = said.map(|s| String::from_utf8_lossy(&s.kept).into_owned());
        // Killed by another, it said nothing.
        let code = status
            .code()
            .ok_or_else(|| format!("{name} failed ({status})"))?;
        Ok(CommandOutput {
            code,
            stdout,
            stderr,
        })
    }

    fn talk(
        &self,
        argv: &[String],
        env: &[(String, String)],
        limit: Duration,
        talk: &mut dyn Talk,
    ) -> Result<(), String> {
        let (name, rest) = named(argv)?;
        converse(&argv[0], rest, env, limit, talk).map_err(|e| match e {
            Unheard::Failed(e) => e.words(&name, limit),
            Unheard::Silent => format!("{name} ended without an answer"),
        })?
    }
}

/// The name of the program of `argv` for the user, and its arguments.
fn named(argv: &[String]) -> Result<(String, &[String]), String> {
    let (program, rest) = argv.split_first().ok_or("there is no command to run")?;
    let name = Path::new(program)
        .file_name()
        .map_or_else(|| program.clone(), |n| n.to_string_lossy().into_owned());
    Ok((name, rest))
}

/// Why a command came to no end of its own.
pub(super) enum Failed {
    Start(io::Error),
    Wait(io::Error),
    Late,
}

impl Failed {
    /// Why, about the program `name`.
    fn words(&self, name: &str, limit: Duration) -> String {
        match self {
            Self::Start(e) if e.kind() == ErrorKind::NotFound => format!("{name} was not found"),
            Self::Start(e) => format!("{name} could not be started: {}", e.kind()),
            Self::Wait(e) => format!("{name} could not be waited for: {}", e.kind()),
            Self::Late => format!("{name} did not finish within {} s", limit.as_secs_f32()),
        }
    }
}

/// One of a command's outputs as it comes.
struct Stream {
    reader: PipeReader,
    /// False once nobody can write to it any more.
    open: bool,
    /// The first [`MAX_OUTPUT`] bytes.
    kept: Vec<u8>,
}

impl Stream {
    /// It, and the end that the command gets.
    fn new() -> io::Result<(Self, PipeWriter)> {
        let (reader, writer) = io::pipe()?;
        set_nonblocking(&reader)?;
        let stream = Self {
            reader,
            open: true,
            kept: Vec::new(),
        };
        Ok((stream, writer))
    }

    /// Reads what is there now, at most a pipe's worth.
    fn take(&mut self) {
        let mut chunk = [0; 8 * 1024];
        for _ in 0..8 {
            if !self.open {
                return;
            }
            match self.reader.read(&mut chunk) {
                Ok(0) => self.open = false,
                Ok(n) => {
                    let room = MAX_OUTPUT.saturating_sub(self.kept.len());
                    self.kept.extend_from_slice(&chunk[..n.min(room)]);
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => return,
                Err(_) => self.open = false,
            }
        }
    }
}

/// Runs the command to its end or its limit, and reaps it. Gives its standard output and its standard error, apart: only
/// the first is its answer, and a warning in it would spoil that.
fn supervise(
    program: &str,
    args: &[String],
    env: &[(String, String)],
    limit: Duration,
) -> Result<(ExitStatus, [Stream; 2]), Failed> {
    let deadline = Instant::now() + limit;
    let (out, stdout) = Stream::new().map_err(Failed::Start)?;
    let (err, stderr) = Stream::new().map_err(Failed::Start)?;
    let mut said = [out, err];
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .current_dir(FOLDER)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr);
    #[cfg(unix)]
    command.process_group(0);
    let spawned = command.spawn();
    // It holds the pipes' other ends.
    drop(command);
    let mut child = spawned.map_err(Failed::Start)?;

    let ended = ProcessHandle::open(child.id())
        .map_err(Failed::Wait)
        .and_then(|handle| follow(&mut said, &handle, deadline));
    if ended.is_err() {
        // Before it is reaped: until then its group's id can name no other.
        if let Err(e) = signal_group(child.id(), Signal::Kill) {
            tracing::warn!(error = %e, "could not kill an agent's command");
        }
    }
    let status = child.wait().map_err(Failed::Wait)?;
    ended?;
    Ok((status, said))
}

/// Collects the command's outputs until it exits. A process it left behind can hold them open, so their end is not
/// waited for.
fn follow(said: &mut [Stream; 2], child: &ProcessHandle, deadline: Instant) -> Result<(), Failed> {
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Failed::Late);
        }
        let mut open = said.iter().filter(|s| s.open).map(|s| &s.reader);
        let exited = match (open.next(), open.next()) {
            (Some(one), other) => {
                let other = other.map(|o| o as &dyn Pollable);
                wait_readable_or_exit(one, child, other, Some(left))
                    .map_err(Failed::Wait)?
                    .exited
            }
            (None, _) => child.wait_exit(left).map_err(Failed::Wait)?,
        };
        // After the exit too: what it wrote last.
        said.iter_mut().for_each(Stream::take);
        if exited {
            return Ok(());
        }
    }
}

/// Why the command `argv` failed that printed `output`: in its own words where it has some, those on its standard error
/// first.
pub(super) fn why_failed(argv: &[String], output: &CommandOutput) -> String {
    let (name, rest) = match named(argv) {
        Ok(named) => named,
        Err(e) => return e,
    };
    let subcommand = rest.first().map_or("", String::as_str);
    if output.code == USAGE_ERROR {
        return format!(
            "the installed {name} does not understand '{name} {subcommand}'. Updating {name} may help"
        );
    }
    match words(&output.stderr).or_else(|| words(&output.stdout)) {
        Some(mut words) => {
            truncate_chars(&mut words, MAX_REASON_LINE);
            format!("{name}: {words}")
        }
        None => format!("{name} failed (exit {})", output.code),
    }
}

/// The line of `output` that says what went wrong, or else its first.
fn words(output: &str) -> Option<String> {
    // A carriage return starts the line again, as a progress line does.
    let lines: Vec<String> = output.split(['\n', '\r']).map(plain).collect();
    let mut lines = lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty());
    let error = lines.clone().find_map(error_text);
    error.or_else(|| lines.next()).map(str::to_owned)
}

/// `line` without escape sequences and control characters: a program can colour its words even where no terminal shows
/// them.
pub(super) fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => skip_escape(&mut chars),
            '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Takes what belongs to an escape sequence, its first character aside: to the end of `chars` if it has no end.
fn skip_escape(chars: &mut Chars<'_>) {
    match chars.next() {
        // Colours, the cursor.
        Some('[') => {
            chars.find(|c| ('@'..='~').contains(c));
        }
        // A title or a link, up to a bell or `ESC \`.
        Some(']' | 'P' | 'X' | '^' | '_') => {
            if chars.find(|c| matches!(c, '\u{7}' | '\u{1b}')) == Some('\u{1b}') {
                chars.next();
            }
        }
        // A character set.
        Some(' '..='/') => {
            chars.find(|c| !(' '..='/').contains(c));
        }
        _ => {}
    }
}

/// What a line that starts with `Error:` says.
fn error_text(line: &str) -> Option<&str> {
    let (head, rest) = line.split_once(':')?;
    let rest = rest.trim();
    (head.eq_ignore_ascii_case("error") && !rest.is_empty()).then_some(rest)
}
