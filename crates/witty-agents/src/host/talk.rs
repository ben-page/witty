//! Talking with a command that serves its standard input and output.

use std::io::{self, ErrorKind, PipeReader, Read, Write};
#[cfg(unix)]
use std::os::unix::process::CommandExt as _;
use std::process::{ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

use witty_platform::{ProcessHandle, set_nonblocking, wait_readable_or_exit};

use super::command::Failed;

/// The client's side of a talk with a command, over its standard input and output.
pub trait Talk {
    /// What to say first.
    fn start(&mut self) -> Vec<u8>;
    /// Takes what the command said and gives what to say to it, or how the talk ended: why, if it was in vain.
    fn hear(&mut self, said: &[u8]) -> Heard;
}

/// What a [`Talk`] does after it was told something.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    /// Goes on, with this to say.
    Say(Vec<u8>),
    /// Is over.
    Over(Result<(), String>),
}

/// Why a talk did not come to its end.
pub(super) enum Unheard {
    Failed(Failed),
    /// The command closed its output.
    Silent,
}

impl From<Failed> for Unheard {
    fn from(e: Failed) -> Self {
        Self::Failed(e)
    }
}

/// Runs the command until `talk` is over, then kills and reaps it. What the talk says must fit
/// into a pipe: the command may not read it.
pub(super) fn converse(
    program: &str,
    args: &[String],
    env: &[(String, String)],
    limit: Duration,
    talk: &mut dyn Talk,
) -> Result<Result<(), String>, Unheard> {
    let deadline = Instant::now() + limit;
    let (mut reader, writer) = io::pipe().map_err(Failed::Start)?;
    set_nonblocking(&reader).map_err(Failed::Start)?;
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::piped())
        .stdout(writer)
        .stderr(Stdio::null());
    #[cfg(unix)]
    command.process_group(0);
    let spawned = command.spawn();
    // It holds the pipe's other end.
    drop(command);
    let mut child = spawned.map_err(Failed::Start)?;
    let input = child.stdin.take();
    let over = ProcessHandle::open(child.id())
        .map_err(|e| Failed::Wait(e).into())
        .and_then(|handle| listen(&mut reader, input, &handle, deadline, talk));
    // It alone: its input is closed, which ends what it started for the talk. What it started to stay lives on.
    if let Err(e) = child.kill() {
        tracing::debug!(error = %e, "an agent's command could not be killed");
    }
    child.wait().map_err(Failed::Wait)?;
    over
}

/// Carries `talk` to its end.
fn listen(
    reader: &mut PipeReader,
    input: Option<ChildStdin>,
    child: &ProcessHandle,
    deadline: Instant,
    talk: &mut dyn Talk,
) -> Result<Result<(), String>, Unheard> {
    let mut input = input.ok_or(Unheard::Silent)?;
    // One that has left does not read; its silence tells.
    let _ = input.write_all(&talk.start());
    let mut chunk = [0; 8 * 1024];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Failed::Late.into());
        }
        let ready =
            wait_readable_or_exit(&*reader, child, None, Some(left)).map_err(Failed::Wait)?;
        match reader.read(&mut chunk) {
            Ok(0) => return Err(Unheard::Silent),
            Ok(n) => match talk.hear(&chunk[..n]) {
                Heard::Say(words) => {
                    let _ = input.write_all(&words);
                }
                Heard::Over(result) => return Ok(result),
            },
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                if ready.exited {
                    return Err(Unheard::Silent);
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(Failed::Wait(e).into()),
        }
    }
}
