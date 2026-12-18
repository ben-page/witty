//! A private, single-command Git and SSH askpass channel. Each invocation
//! authenticates with one fresh capability from a bounded set inherited through
//! the environment. The `question` parser never displays raw prompt text.
//! The `tests` module exercises synthetic helpers, refusals and timeouts.

use std::ffi::OsStr;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use witty_core::git::write::{Control, Problem, Prompt};
use witty_platform::{
    Listener, Stream, accept, connect_trusted_at, listen_at, listener_fd, peer_is_us, peer_pid,
    random_nonce, runtime_dir, runtime_dir_in, set_nonblocking, set_read_timeout,
    shutdown_stream_write,
};

mod question;
#[cfg(test)]
mod tests;

const SOCKET: &str = "WITTY_GIT_ASKPASS_SOCKET";
const CAPS: &str = "WITTY_GIT_ASKPASS_CAPS";
const OWNER: &str = "WITTY_GIT_ASKPASS_OWNER";
const TOKEN: usize = 32;
const SLOTS: usize = 8;
const MAX_QUESTION: usize = 2048;
const MAX_ANSWER: usize = 4096;
const HANDSHAKE: Duration = Duration::from_secs(5);
const RESPONSE: Duration = Duration::from_secs(240);

/// Handle a private Git or SSH helper invocation before normal server startup.
/// The caller writes the returned answer to stdout only on success. A malformed
/// invocation fails quietly and cannot proceed to start a server.
#[must_use]
pub fn handle() -> Option<(bool, String)> {
    dispatch(std::env::args_os().skip(1))
}

fn dispatch(mut args: impl Iterator<Item = std::ffi::OsString>) -> Option<(bool, String)> {
    let path = std::env::var_os(SOCKET)?;
    let reply = args
        .next()
        .filter(|_| args.next().is_none())
        .and_then(|prompt| {
            let owner = std::env::var(OWNER).ok()?.parse().ok()?;
            let tokens = std::env::var_os(CAPS)?;
            exchange(
                Path::new(&path),
                owner,
                tokens.as_encoded_bytes(),
                prompt.to_str()?,
            )
        });
    Some(reply.map_or_else(|| (false, String::new()), |value| (true, value)))
}

fn valid(answer: &str) -> bool {
    !answer.is_empty() && answer.len() <= MAX_ANSWER && !answer.contains(['\0', '\r', '\n'])
}

/// A new process serves exactly one prompt. No credential goes in its argv or
/// environment. Refuse to send even the capability to another listening process.
fn exchange(path: &Path, owner: u32, caps: &[u8], prompt: &str) -> Option<String> {
    if !path.is_absolute()
        || caps.len() != TOKEN * SLOTS
        || !caps.iter().all(u8::is_ascii_hexdigit)
        || prompt.is_empty()
        || prompt.len() > MAX_QUESTION
        || prompt.contains('\0')
    {
        return None;
    }
    let stream = connect_trusted_at(path).ok()?;
    if peer_pid(&stream) != Some(owner) {
        return None;
    }
    set_read_timeout(&stream, Some(HANDSHAKE)).ok()?;
    let Stream::UdSocket(socket) = &stream;
    socket.inner().set_write_timeout(Some(HANDSHAKE)).ok()?;
    let mut slot = [0u8; 1];
    let mut io = &stream;
    io.read_exact(&mut slot).ok()?;
    let start = usize::from(slot[0]) * TOKEN;
    io.write_all(caps.get(start..start + TOKEN)?).ok()?;
    io.write_all(prompt.as_bytes()).ok()?;
    shutdown_stream_write(&stream).ok()?;
    set_read_timeout(&stream, Some(RESPONSE)).ok()?;
    let mut header = [0u8; 2];
    io.read_exact(&mut header).ok()?;
    let len = usize::from(u16::from_be_bytes(header));
    if !(1..=MAX_ANSWER).contains(&len) {
        return None;
    }
    let mut bytes = vec![0; len];
    io.read_exact(&mut bytes).ok()?;
    String::from_utf8(bytes).ok().filter(|s| valid(s))
}

struct Pending {
    stream: Stream,
    deadline: Instant,
    input: Vec<u8>,
}

/// Only one helper can be waiting for this worktree operation at a time.
/// The listener and any unfinished request close when its worker returns.
#[derive(Default)]
pub(crate) struct Bridge {
    listener: Option<Listener>,
    tokens: Vec<u8>,
    used: usize,
    pending: Option<Pending>,
    link: Option<PathBuf>,
}

impl Bridge {
    pub(crate) fn start(cmd: &mut Command, program: &Path) -> Result<Self, Problem> {
        // A missing private runtime directory must not block a command that
        // can complete using a configured helper, SSH agent or no credentials.
        cmd.env_remove(SOCKET)
            .env_remove(CAPS)
            .env_remove(OWNER)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "/bin/false")
            .env("SSH_ASKPASS", "/bin/false")
            .env("SSH_ASKPASS_REQUIRE", "force");
        if !program.is_absolute() {
            return Err(Problem::invalid());
        }
        let runtime = cmd
            .get_envs()
            .find(|(key, _)| *key == "XDG_RUNTIME_DIR")
            .map_or_else(
                || runtime_dir().ok(),
                |(_, base)| base.and_then(|p| runtime_dir_in(Path::new(p)).ok()),
            );
        Ok(runtime
            .and_then(|root| Self::bind(cmd, program, &root))
            .unwrap_or_default())
    }

    fn bind(cmd: &mut Command, program: &Path, root: &Path) -> Option<Self> {
        let name = random_nonce().ok()?;
        let socket = root.join(format!("ask-{name}"));
        let listener = listen_at(&socket).ok()?;
        set_nonblocking(listener_fd(&listener)).ok()?;
        let mut tokens = String::with_capacity(TOKEN * SLOTS);
        for _ in 0..SLOTS {
            tokens.push_str(&random_nonce().ok()?);
        }
        // Git may interpret a helper containing shell metacharacters as a
        // command. Expose an executable path only, using a private safe link
        // for installations under a folder with spaces.
        let link = if executable_name(program.as_os_str()) {
            None
        } else {
            let path = root.join(format!("helper-{name}"));
            if !executable_name(path.as_os_str()) {
                return None;
            }
            std::os::unix::fs::symlink(program, &path).ok()?;
            Some(path)
        };
        let helper = link.as_deref().unwrap_or(program);
        cmd.env("GIT_ASKPASS", helper)
            .env("SSH_ASKPASS", helper)
            .env(SOCKET, socket)
            .env(OWNER, std::process::id().to_string())
            .env(CAPS, &tokens);
        Some(Self {
            listener: Some(listener),
            tokens: tokens.into_bytes(),
            link,
            pending: None,
            used: 0,
        })
    }

    pub(crate) fn prompted(&self) -> bool {
        self.used > 0
    }

    /// Run on the process worker. Socket reads never wait for another byte.
    /// Only a complete and authenticated question may wait on the window.
    pub(crate) fn poll(&mut self, control: &dyn Control) -> Result<(), Problem> {
        let Some(listener) = &self.listener else {
            return Ok(());
        };
        if self.pending.is_none() {
            let stream = match accept(listener) {
                Ok(stream) => stream,
                Err(error) if retry(&error) => return Ok(()),
                Err(_) => return Err(failed()),
            };
            if control.background() || control.cancelled() || !peer_is_us(&stream) {
                return Err(failed());
            }
            if self.used == SLOTS {
                return Err(Problem::new(
                    "Too many Git prompts. Check your credential helper and SSH agent.",
                ));
            }
            self.pending = Some(Pending::begin(stream, self.used)?);
            self.used += 1;
        }
        let mut pending = self.pending.take().ok_or_else(failed)?;
        if control.cancelled() || control.background() {
            return Err(failed());
        }
        if !pending.complete()? {
            self.pending = Some(pending);
            return Ok(());
        }
        let start = (self.used - 1) * TOKEN;
        let token = &mut self.tokens[start..start + TOKEN];
        let authenticated = pending.input.starts_with(token);
        token.fill(0);
        if !authenticated {
            return Err(failed());
        }
        let question = str::from_utf8(&pending.input[TOKEN..]).ok()
            .and_then(question::parse).ok_or_else(||Problem::new(
                "Git requested an unsupported prompt. Check the configured helper or verify the SSH host in a terminal."))?;
        pending.answer(control, question)
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.tokens.fill(0);
        if let Some(link) = self.link.take() {
            let _ = std::fs::remove_file(link);
        }
    }
}

fn executable_name(value: &OsStr) -> bool {
    value
        .as_encoded_bytes()
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(b))
}

fn retry(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

fn failed() -> Problem {
    Problem::new("The Git prompt was interrupted. Check the initiating window before retrying.")
}

impl Pending {
    fn begin(stream: Stream, slot: usize) -> Result<Self, Problem> {
        let Stream::UdSocket(socket) = &stream;
        set_nonblocking(socket).map_err(|_| failed())?;
        let slot = u8::try_from(slot).map_err(|_| failed())?;
        (&stream).write_all(&[slot]).map_err(|_| failed())?;
        Ok(Self {
            stream,
            deadline: Instant::now() + HANDSHAKE,
            input: Vec::with_capacity(TOKEN + MAX_QUESTION),
        })
    }

    fn complete(&mut self) -> Result<bool, Problem> {
        if Instant::now() >= self.deadline {
            return Err(failed());
        }
        let mut buf = [0; TOKEN + MAX_QUESTION + 1];
        match (&self.stream).read(&mut buf) {
            Ok(0) => Ok(true),
            Ok(n) if self.input.len() + n <= TOKEN + MAX_QUESTION => {
                self.input.extend(&buf[..n]);
                Ok(false)
            }
            Err(error) if retry(&error) => Ok(false),
            Ok(_) | Err(_) => Err(failed()),
        }
    }

    fn answer(self, control: &dyn Control, (kind, label): (Prompt, String)) -> Result<(), Problem> {
        let refused = || {
            Problem::new(if kind == Prompt::Host {
                "SSH host verification was declined. Verify the host key with a trusted source."
            } else {
                "Git authentication was cancelled. Check your credential helper or SSH agent."
            })
        };
        let begin = Instant::now();
        let answer = control
            .prompt(kind, &label)
            .filter(|value| valid(value))
            .filter(|value| kind != Prompt::Host || value == "yes")
            .ok_or_else(refused)?;
        if control.cancelled() || control.background() || begin.elapsed() >= RESPONSE {
            return Err(failed());
        }
        let len = u16::try_from(answer.len()).map_err(|_| failed())?;
        let mut stream = &self.stream;
        stream.write_all(&len.to_be_bytes()).map_err(|_| failed())?;
        stream.write_all(answer.as_bytes()).map_err(|_| failed())
    }
}
