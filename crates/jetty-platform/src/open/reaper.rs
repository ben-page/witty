//! Spawning a program with its stdio closed and reaping it on a thread of its own.

use std::io;
use std::process::{Command, Stdio};

/// Spawns `command` with stdio null and reaps it on a named thread so it never lingers as a zombie.
pub(super) fn spawn_reaped(command: &mut Command, thread: &str) -> io::Result<()> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::Builder::new()
        .name(thread.to_owned())
        .spawn(move || {
            // Only reaping: the handler's exit status means nothing to us.
            let _ = child.wait();
        })?;
    Ok(())
}
