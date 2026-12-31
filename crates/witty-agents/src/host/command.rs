//! Running an agent's own command, with a limit on its time and its output.

use std::io::{self, ErrorKind, PipeReader, Read};
#[cfg(unix)]
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::str::Chars;
use std::time::{Duration, Instant};

use witty_core::truncate_chars;
use witty_platform::{ProcessHandle, Signal, set_nonblocking, signal_group, wait_readable_or_exit};

/// Most output kept; the rest is read and dropped.
const MAX_OUTPUT: usize = 16 * 1024;
/// Longest line of a program's own words in a reason, in characters.
const MAX_REASON_LINE: usize = 200;
/// The exit code of a command line that the program does not understand.
const USAGE_ERROR: i32 = 2;

/// Runs the commands that wake agents (ADR-0022). The composition root passes [`SystemRunner`]; a test fakes it.
pub trait CommandRunner: Send + Sync {
    /// Runs `argv`, program first (a path, or a name to look up on the `PATH` of `env`), with no input and with `env`
    /// as its whole environment, for `limit` at most. Returns what it printed, cut short, if it succeeded.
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
    ) -> Result<String, String>;
}

/// [`CommandRunner`] with real processes. A command that is not done in time is killed together with what it started,
/// as far as that stayed in its process group. What a finished command leaves running lives on.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemRunner;

impl CommandRunner for SystemRunner {
    fn run(
        &self,
        argv: &[String],
        env: &[(String, String)],
        limit: Duration,
    ) -> Result<String, String> {
        let (program, rest) = argv.split_first().ok_or("there is no command to run")?;
        let name = Path::new(program)
            .file_name()
            .map_or_else(|| program.clone(), |n| n.to_string_lossy().into_owned());
        let (status, output) = supervise(program, rest, env, limit).map_err(|e| match e {
            Failed::Start(e) if e.kind() == ErrorKind::NotFound => format!("{name} was not found"),
            Failed::Start(e) => format!("{name} could not be started: {}", e.kind()),
            Failed::Wait(e) => format!("{name} could not be waited for: {}", e.kind()),
            Failed::Late => format!("{name} did not finish within {} s", limit.as_secs_f32()),
        })?;
        let output = String::from_utf8_lossy(&output).into_owned();
        if status.success() {
            return Ok(output);
        }
        Err(reason(&name, rest.first(), status, &output))
    }
}

/// Why a command came to no end of its own.
enum Failed {
    Start(io::Error),
    Wait(io::Error),
    Late,
}

/// Runs the command to its end or its limit, and reaps it.
fn supervise(
    program: &str,
    args: &[String],
    env: &[(String, String)],
    limit: Duration,
) -> Result<(ExitStatus, Vec<u8>), Failed> {
    let deadline = Instant::now() + limit;
    let (mut reader, writer) = io::pipe().map_err(Failed::Start)?;
    set_nonblocking(&reader).map_err(Failed::Start)?;
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(writer.try_clone().map_err(Failed::Start)?)
        .stderr(writer);
    #[cfg(unix)]
    command.process_group(0);
    let spawned = command.spawn();
    // It holds the pipe's other end.
    drop(command);
    let mut child = spawned.map_err(Failed::Start)?;

    let mut output = Vec::new();
    let ended = ProcessHandle::open(child.id())
        .map_err(Failed::Wait)
        .and_then(|handle| follow(&mut reader, &handle, deadline, &mut output));
    if ended.is_err() {
        // Before it is reaped: until then its group's id can name no other.
        if let Err(e) = signal_group(child.id(), Signal::Kill) {
            tracing::warn!(error = %e, "could not kill an agent's command");
        }
    }
    let status = child.wait().map_err(Failed::Wait)?;
    ended?;
    Ok((status, output))
}

/// Collects the command's output until it exits. A process it left behind can hold the pipe open, so the end of the
/// output is not waited for.
fn follow(
    reader: &mut PipeReader,
    child: &ProcessHandle,
    deadline: Instant,
    output: &mut Vec<u8>,
) -> Result<(), Failed> {
    let mut open = true;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Failed::Late);
        }
        let exited = if open {
            let ready =
                wait_readable_or_exit(&*reader, child, None, Some(left)).map_err(Failed::Wait)?;
            open = take(reader, output);
            ready.exited
        } else {
            child.wait_exit(left).map_err(Failed::Wait)?
        };
        if exited {
            // What it wrote between the two.
            take(reader, output);
            return Ok(());
        }
    }
}

/// Reads what is there now, at most a pipe's worth, and keeps the first [`MAX_OUTPUT`] bytes of it all. False once
/// nobody can write any more.
fn take(reader: &mut PipeReader, output: &mut Vec<u8>) -> bool {
    let mut chunk = [0; 8 * 1024];
    for _ in 0..8 {
        match reader.read(&mut chunk) {
            Ok(0) => return false,
            Ok(n) => {
                let room = MAX_OUTPUT.saturating_sub(output.len());
                output.extend_from_slice(&chunk[..n.min(room)]);
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return e.kind() == ErrorKind::WouldBlock,
        }
    }
    true
}

/// Why `name` failed, in its own words where it has some. `first` is its first argument, the subcommand.
fn reason(name: &str, first: Option<&String>, status: ExitStatus, output: &str) -> String {
    let subcommand = first.map_or("", String::as_str);
    if status.code() == Some(USAGE_ERROR) {
        return format!(
            "the installed {name} does not understand '{name} {subcommand}'. Updating {name} may help"
        );
    }
    // A carriage return starts the line again, as a progress line does.
    let lines: Vec<String> = output.split(['\n', '\r']).map(plain).collect();
    let mut lines = lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty());
    let words = lines
        .clone()
        .find_map(error_text)
        .or_else(|| lines.next())
        .map(str::to_owned);
    match (words, status.code()) {
        (Some(mut words), _) => {
            truncate_chars(&mut words, MAX_REASON_LINE);
            format!("{name}: {words}")
        }
        (None, Some(code)) => format!("{name} failed (exit {code})"),
        (None, None) => format!("{name} failed ({status})"),
    }
}

/// `line` without escape sequences and control characters: a program can colour its words even where no terminal shows
/// them.
fn plain(line: &str) -> String {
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
