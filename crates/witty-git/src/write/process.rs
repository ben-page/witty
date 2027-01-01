//! Bounded, full-duplex input and output. Never block on a pipe while another pipe
//! might be full. Keep the leader unreaped until its descendants close both outputs.
//! The `tests` exercise flooded pipes, cancelled helpers and private failure output.
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, Stdio};
use witty_core::git::Failure;
use witty_platform::{Signal, set_nonblocking, signal_group};

use super::{Control, Duration, OsStr, OsString, Output, Problem, Run};

const CAP: usize = 128 * 1024;
const POLL: Duration = Duration::from_millis(5);

fn command(
    read: &Run<'_>,
    args: &[OsString],
    env: &[(&str, &OsStr)],
    network: bool,
    background: bool,
) -> Result<Command, Problem> {
    let mut cmd = Command::new("git");
    cmd.env_clear()
        .envs(read.git.env.iter().map(|(k, v)| (k, v)))
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", ":")
        .env("GIT_SEQUENCE_EDITOR", ":")
        .env("GIT_MERGE_AUTOEDIT", "no")
        .env("GIT_ASKPASS", "/bin/false")
        .env("SSH_ASKPASS", "/bin/false")
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env("LC_ALL", "C")
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .args([
            "--literal-pathspecs",
            "--no-pager",
            "--no-lazy-fetch",
            "--no-replace-objects",
            "-c",
            "color.ui=false",
            "-c",
            "maintenance.auto=false",
            "-c",
            "protocol.ext.allow=never",
            "-C",
            read.folder,
        ]);
    if background {
        cmd.env("GCM_INTERACTIVE", "Never").args([
            "-c",
            "credential.interactive=false",
            "-c",
            "core.hooksPath=/dev/null",
        ]);
    }
    // Init and clone run once in a newly reserved destination with their own ceiling.
    if !env.iter().any(|(k, _)| *k == "GIT_CEILING_DIRECTORIES") {
        read.limit_discovery(&mut cmd)?;
    }
    cmd.args(args);
    if !network {
        cmd.env("GIT_ALLOW_PROTOCOL", "");
    }
    Ok(cmd)
}

pub(super) fn run(
    read: &Run<'_>,
    control: &dyn Control,
    args: &[OsString],
    input: &[u8],
    env: &[(&str, &OsStr)],
    accepted: &[i32],
    network: bool,
) -> Result<Output, Problem> {
    if input.len() > 16 * 1024 * 1024 {
        return Err(Problem::new(
            "This input exceeds the 16 MiB Git operation limit.",
        ));
    }
    read.remaining()?;
    let mut cmd = command(read, args, env, network, control.background())?;
    let mut bridge = if !control.background()
        && let Some(program) = &read.git.askpass
    {
        Some(crate::askpass::Bridge::start(&mut cmd, program)?)
    } else {
        None
    };
    let mut child = cmd.spawn().map_err(|_| {
        Problem::new("Could not start Git. Check the executable and the size of this change.")
    })?;
    let mut denied = None;
    let result = collect(read, &mut child, input, || {
        if let Some(bridge) = &mut bridge
            && let Err(e) = bridge.poll(control)
        {
            denied = Some(e);
            return Err(io::ErrorKind::Interrupted.into());
        }
        Ok(())
    });
    let Ok(out) = result else {
        let _ = signal_group(child.id(), Signal::Kill);
        let _ = child.kill();
        let _ = child.wait();
        if let Some(mut reason) = denied {
            reason.uncertain = true;
            return Err(reason);
        }
        return Err(Problem::uncertain(
            if control.cancelled() || (read.cancelled)() {
                "Cancelled while Git was running. Some changes may already have been made. Inspect the repository before retrying."
            } else {
                "Git stopped responding. Check for changes and active Git processes before retrying."
            },
        ));
    };
    if out.code == 129
        && !accepted.contains(&129)
        && let old @ Failure::TooOld(_) = read.refused()
    {
        return Err(old.into());
    }
    if !accepted.contains(&out.code) {
        return Err(failure(
            &out,
            network
                || bridge
                    .as_ref()
                    .is_some_and(crate::askpass::Bridge::prompted),
            input,
        ));
    }
    Ok(out)
}

fn collect(
    read: &Run<'_>,
    child: &mut Child,
    mut input: &[u8],
    mut poll: impl FnMut() -> io::Result<()>,
) -> io::Result<Output> {
    let mut stdin = child.stdin.take().filter(|_| !input.is_empty());
    if let Some(pipe) = &stdin {
        set_nonblocking(pipe)?;
    }
    let mut stdout = reader(child.stdout.take())?;
    let mut stderr = reader(child.stderr.take())?;
    let mut output = Output {
        code: 0,
        stdout: Vec::new(),
        stderr: Vec::new(),
        cut: false,
    };
    loop {
        read.remaining().map_err(|_| io::ErrorKind::TimedOut)?;
        poll()?;
        let mut progress = drain(&mut stdout, &mut output.stdout, &mut output.cut)?;
        progress |= drain(&mut stderr, &mut output.stderr, &mut output.cut)?;
        if let Some(pipe) = &mut stdin {
            match pipe.write(input) {
                Ok(0) => stdin = None,
                Ok(n) => {
                    input = &input[n..];
                    progress = true;
                    if input.is_empty() {
                        stdin = None;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::BrokenPipe => stdin = None,
                Err(e) if retry(&e) => {}
                Err(e) => return Err(e),
            }
        }
        if stdout.is_none()
            && stderr.is_none()
            && let Some(status) = child.try_wait()?
        {
            output.code = status.code().unwrap_or(-1);
            return Ok(output);
        }
        if !progress {
            std::thread::sleep(POLL);
        }
    }
}

fn reader<T: AsFd>(pipe: Option<T>) -> io::Result<Option<T>> {
    if let Some(fd) = &pipe {
        set_nonblocking(fd)?;
    }
    Ok(pipe)
}

fn retry(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

fn drain<T: Read>(pipe: &mut Option<T>, to: &mut Vec<u8>, cut: &mut bool) -> io::Result<bool> {
    let Some(reader) = pipe else { return Ok(false) };
    let mut buf = [0u8; 8192];
    match reader.read(&mut buf) {
        Ok(0) => {
            *pipe = None;
            Ok(true)
        }
        Ok(n) => {
            let keep = n.min(CAP - to.len());
            to.extend_from_slice(&buf[..keep]);
            *cut |= keep < n;
            Ok(true)
        }
        Err(e) if retry(&e) => Ok(false),
        Err(e) => Err(e),
    }
}

fn failure(out: &Output, network: bool, input: &[u8]) -> Problem {
    let error = String::from_utf8_lossy(&out.stderr);
    let lower = error.to_ascii_lowercase();
    let explain = |p: &[&str]| p.iter().any(|s| lower.contains(s));
    let message = if explain(&[
        "index.lock",
        "another git process",
        "cannot lock ref",
        "could not lock config",
    ]) {
        "Git could not obtain a lock. Check other Git processes and refresh. Witty leaves existing locks in place."
    } else if explain(&["host key verification", "host identification has changed"]) {
        "SSH host verification failed. Check the server fingerprint with a trusted source and your known hosts."
    } else if explain(&[
        "authentication failed",
        "could not read username",
        "could not read password",
        "permission denied",
        "access denied",
        "authorization failed",
        "invalid credentials",
    ]) {
        "Git could not authenticate. Check access, expiring credentials, your credential helper or SSH agent."
    } else if explain(&["signing failed", "failed to sign", "gpg:", "ssh-keygen"]) {
        "Signing failed. Check the configured key, signing agent and passphrase prompt."
    } else if explain(&[
        "stale info",
        "non-fast-forward",
        "fetch first",
        "would clobber existing tag",
    ]) {
        "The remote ref has changed or cannot advance safely. Fetch, inspect its tip and review the change again."
    } else if explain(&[
        "identity unknown",
        "unable to auto-detect email",
        "empty ident name",
    ]) {
        "Git needs a configured author and committer name and email."
    } else if explain(&[
        "conflict",
        "fix conflicts",
        "unmerged files",
        "automatic merge failed",
        "could not apply",
    ]) {
        "Git stopped with conflicts. Inspect Working Copy before continuing or aborting."
    } else if network {
        "Git could not complete the remote operation. Check the address, connection, permissions and configured helpers."
    } else {
        return local_failure(out.code, &error, input);
    };
    Problem::new(message)
}

/// Hooks can print anything, including the full draft or patch. Keep only a short,
/// single-line diagnostic from a local command. Transport output is always private.
fn local_failure(code: i32, error: &str, input: &[u8]) -> Problem {
    let mut message =
        format!("Git exited with status {code}. Check the working copy and any configured hooks.");
    let line = error.trim();
    if !line.is_empty()
        && line.len() <= 240
        && !line.chars().any(witty_core::git::label_control)
        && !line.contains(['@', '/', '\\', '?', '=', '+', '%'])
        && ![
            "secret",
            "key",
            "token",
            "pass",
            "credential",
            "auth",
            "bearer",
        ]
        .iter()
        .any(|s| line.to_ascii_lowercase().contains(s))
        && !input
            .split(|b| *b == b'\n')
            .any(|s| s.len() > 2 && line.as_bytes().windows(s.len()).any(|w| w == s))
    {
        message.push('\n');
        message.push_str(line);
    }
    Problem {
        message,
        uncertain: code < 0,
    }
}

#[cfg(test)]
mod tests;

/// Run a reviewed local action or desktop Trash helper with literal arguments and no Git bridge.
pub(crate) fn external(
    read: &Run<'_>,
    program: &std::path::Path,
    args: &[OsString],
) -> Result<(), Problem> {
    read.remaining()?;
    let mut child=Command::new(program)
        .env_clear()
        .envs(read.git.env.iter().map(|(k,v)|(k,v)))
        .current_dir(read.folder)
        .args(args)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .process_group(0).spawn().map_err(|_|Problem::new("Cannot start the action. Check the executable and its permissions in Repository settings."))?;
    match collect(read, &mut child, &[], || Ok(())) {
        Ok(out) if out.code == 0 => Ok(()),
        Ok(_) => Err(Problem::uncertain(
            "The action reported a failure. Check for partial changes.",
        )),
        Err(_) => {
            let _ = signal_group(child.id(), Signal::Kill);
            let _ = child.kill();
            let _ = child.wait();
            Err(Problem::uncertain(
                "The action was interrupted. Inspect the working copy before retrying.",
            ))
        }
    }
}
