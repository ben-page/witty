use std::fs::File;
use std::io::{Cursor, Read, Write};

use witty_core::{may_run_elsewhere, runs_elsewhere};

use super::procfs::{CMDLINE_MAX_ARGS, CMDLINE_MAX_BYTES};

/// Whether process `pid` reaches another machine or container. An unreadable name counts as local.
/// The PTY reader asks often, so keep the path and name on the stack. Only programs that need a
/// subcommand incur a command-line read, with the same caps as [`crate::proc_identity`].
#[must_use]
pub fn process_is_elsewhere(pid: u32) -> bool {
    let mut comm = [0; 32];
    let Some(name) = read_proc(pid, "comm", &mut comm).and_then(|raw| str::from_utf8(raw).ok())
    else {
        return false;
    };
    let name = name.trim_end_matches('\n');
    may_run_elsewhere(name)
        && (runs_elsewhere(name, std::iter::empty::<&str>()) || enters_container(pid, name))
}

// Only a listed name with subcommands takes this stack space. Keep the bounded read off the heap.
#[allow(clippy::large_stack_arrays)]
fn enters_container(pid: u32, name: &str) -> bool {
    let mut buf = [0; CMDLINE_MAX_BYTES];
    let Some(raw) = read_proc(pid, "cmdline", &mut buf) else {
        return false;
    };
    // Invalid UTF-8 matches neither a subcommand nor the option terminator.
    let args = raw
        .split(|&b| b == 0)
        .take(CMDLINE_MAX_ARGS)
        .map(|arg| str::from_utf8(arg).unwrap_or(""));
    runs_elsewhere(name, args)
}

fn read_proc<'a>(pid: u32, file: &str, buf: &'a mut [u8]) -> Option<&'a [u8]> {
    let mut path = Cursor::new([0; 32]);
    write!(path, "/proc/{pid}/{file}").ok()?;
    let len = usize::try_from(path.position()).ok()?;
    let mut fd = File::open(str::from_utf8(&path.get_ref()[..len]).ok()?).ok()?;
    let mut n = 0;
    while n < buf.len() {
        let read = fd.read(&mut buf[n..]).ok()?;
        if read == 0 {
            break;
        }
        n += read;
    }
    Some(&buf[..n])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_subcommands_are_read_from_the_running_program() {
        use std::os::unix::fs::PermissionsExt;
        use std::process::{Command, Stdio};

        // The script waits for stdin to close, keeping comm and cmdline stable while sampled.
        let dir = tempfile::tempdir().expect("test directory");
        let program = dir.path().join("docker");
        std::fs::write(&program, "#!/bin/sh\necho ready\nread -r line\nexit 0\n")
            .expect("write script");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700))
            .expect("make executable");
        for (args, remote) in [
            (&["compose", "exec", "web"][..], true),
            (&["build", "--", "exec"][..], false),
        ] {
            let mut child = Command::new(&program)
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("start script");
            let mut ready = [0; 6];
            child
                .stdout
                .take()
                .expect("pipe")
                .read_exact(&mut ready)
                .expect("ready");
            let result = crate::conformance::allocations(|| process_is_elsewhere(child.id()));
            // wait closes stdin first.
            assert!(child.wait().expect("reap script").success());
            assert_eq!(result, (remote, 0), "{args:?}");
        }
    }

    #[test]
    fn checking_a_local_program_allocates_nothing() {
        let pid = std::process::id();
        assert!(crate::process_name(pid).is_some());
        assert_eq!(
            crate::conformance::allocations(|| process_is_elsewhere(pid)),
            (false, 0)
        );
    }
}
