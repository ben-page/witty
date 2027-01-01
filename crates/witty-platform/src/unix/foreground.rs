use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::fs::{AtFlags, FileType, StatxFlags};
use witty_core::ForegroundCommand;

use super::procfs::{
    CMDLINE_MAX_BYTES, PROC_LINE_MAX_BYTES, open_proc_dir_in, parse_cmdline, parse_stat_field,
    read_comm, read_proc_file,
};

/// The major and minor number of a device.
type Device = (u32, u32);

/// `/dev/tty`: each process's own terminal.
const OWN_TERMINAL: Device = (5, 0);

/// The name and arguments of process `pid`, capped as in [`ProcIdentity`](crate::ProcIdentity), and whether its
/// standard input is the terminal it runs in. `None` if the process is gone or cannot be read, or if its name isn't
/// `wanted`: then nothing but the name is read.
///
/// The name comes from what the kernel holds and waits for nothing the process does. The arguments are read from the
/// process's memory, so they wait while it changes its memory map, as a large program that starts others does, or while
/// that memory is fetched from disk. Nothing limits that wait. So want only programs that are small.
///
/// The terminal is the one that controls the process, so a process in front of a PTY is compared with that PTY. An
/// input that cannot be looked at, such as another user's, counts as another file.
///
/// Every part is read from one opened `/proc/<pid>` folder, so all describe one process: one file for the name, then two
/// more, and one look at the input that asks no file server.
#[must_use]
pub fn foreground_command(pid: u32, wanted: &dyn Fn(&str) -> bool) -> Option<ForegroundCommand> {
    read(Path::new("/proc"), pid, wanted)
}

/// [`foreground_command`] of a tree laid out as `/proc`.
fn read(root: &Path, pid: u32, wanted: &dyn Fn(&str) -> bool) -> Option<ForegroundCommand> {
    let dir = open_proc_dir_in(root, pid)?;
    let name = read_comm(&dir).filter(|name| wanted(name))?;
    let argv = parse_cmdline(&read_proc_file(&dir, "cmdline", CMDLINE_MAX_BYTES as u64)?);
    let stat = String::from_utf8(read_proc_file(&dir, "stat", PROC_LINE_MAX_BYTES)?).ok()?;
    // Printed as a signed number.
    let terminal = parse_stat_field::<i32>(&stat, 7)
        .map(i32::cast_unsigned)
        .filter(|tty| *tty != 0)
        .map(device);
    Some(ForegroundCommand {
        name,
        argv,
        stdin_is_terminal: terminal.is_some_and(|t| reads_from(&dir, t)),
    })
}

/// The device a terminal number of `/proc/<pid>/stat` names (the kernel's `new_encode_dev`).
fn device(tty: u32) -> Device {
    (tty >> 8 & 0xfff, tty & 0xff | tty >> 12 & 0xf_ff00)
}

/// Whether the standard input of the process of `dir` is `terminal`, which controls it.
fn reads_from(dir: &OwnedFd, terminal: Device) -> bool {
    // The link leads to the open file itself, and what the kernel holds of it is enough: a file on a server that no
    // longer answers must not hold this up.
    rustix::fs::statx(dir, "fd/0", AtFlags::STATX_DONT_SYNC, StatxFlags::TYPE).is_ok_and(|input| {
        let device = (input.stx_rdev_major, input.stx_rdev_minor);
        FileType::from_raw_mode(input.stx_mode.into()) == FileType::CharacterDevice
            && (device == terminal || device == OWN_TERMINAL)
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::os::unix::fs::symlink;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::JoinHandle;
    use std::time::Duration;

    use rustix::fs::{Mode, OFlags};

    use super::*;

    /// The number `stat` gives for `/dev/null`, a device every machine has.
    const NULL: u32 = 1 << 8 | 3;

    /// A `/proc` tree with one process, whose terminal is number `tty` and whose input is `stdin`.
    fn tree(tty: u32, stdin: Option<&str>) -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("tempdir");
        let dir = root.path().join("40");
        std::fs::create_dir_all(dir.join("fd")).expect("process folder");
        std::fs::write(dir.join("comm"), "ssh\n").expect("comm");
        std::fs::write(dir.join("cmdline"), "ssh\0build-box\0").expect("cmdline");
        std::fs::write(
            dir.join("stat"),
            format!("40 (ssh) S 1 40 40 {tty} 40 0 0\n"),
        )
        .expect("stat");
        if let Some(stdin) = stdin {
            symlink(stdin, dir.join("fd/0")).expect("fd 0");
        }
        root
    }

    #[test]
    fn the_name_and_arguments_are_read() {
        let root = tree(0, None);
        let command = read(root.path(), 40, &|name| name == "ssh").expect("a process");
        assert_eq!(command.name, "ssh");
        assert_eq!(command.argv, ["ssh", "build-box"]);
        assert_eq!(read(root.path(), 41, &|_| true), None, "no such process");
    }

    /// A pipe in place of the file at `path`, and what says whether it was read, once `done` is set. A reader gets what is
    /// in the pipe and then waits for the end of the file, which comes when nothing is left. One byte, as a new pipe has
    /// room for little once its user's pipes hold much.
    fn watched(path: &Path, done: &Arc<AtomicBool>) -> JoinHandle<bool> {
        std::fs::remove_file(path).expect("remove the file");
        let kind = FileType::Fifo;
        rustix::fs::mknodat(rustix::fs::CWD, path, kind, Mode::RUSR | Mode::WUSR, 0)
            .expect("a pipe in its place");
        let flags = OFlags::RDWR | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let pipe = rustix::fs::open(path, flags, Mode::empty()).expect("open the pipe");
        let mut pipe = std::fs::File::from(pipe);
        pipe.write_all(b"x").expect("fill the pipe");
        let done = Arc::clone(done);
        std::thread::spawn(move || {
            loop {
                let last = done.load(Ordering::Acquire);
                if rustix::io::ioctl_fionread(&pipe).expect("what is left") == 0 {
                    return true;
                }
                if last {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        })
    }

    /// Reading the arguments can wait for the process, so its name decides first.
    #[test]
    fn only_a_wanted_program_has_more_than_its_name_read() {
        for (wanted, read_too) in [("vim", false), ("ssh", true)] {
            let root = tree(NULL, Some("/dev/null"));
            let done = Arc::new(AtomicBool::new(false));
            let files = ["cmdline", "stat"]
                .map(|file| (file, watched(&root.path().join("40").join(file), &done)));
            let _ = read(root.path(), 40, &|name| name == wanted);
            done.store(true, Ordering::Release);
            for (file, was_read) in files {
                let was_read = was_read.join().expect("the watching thread");
                assert_eq!(was_read, read_too, "{wanted}: {file}");
            }
        }
    }

    #[test]
    fn only_the_processs_own_terminal_is_its_terminal() {
        for (what, tty, stdin, expected) in [
            ("its terminal", NULL, Some("/dev/null"), true),
            ("its terminal by name", NULL, Some("/dev/tty"), true),
            ("another device", NULL, Some("/dev/zero"), false),
            ("another terminal", 136 << 8 | 3, Some("/dev/null"), false),
            ("a file", NULL, Some("/etc/passwd"), false),
            ("nothing", NULL, None, false),
            ("no terminal", 0, Some("/dev/tty"), false),
        ] {
            let command = read(tree(tty, stdin).path(), 40, &|_| true).expect("a process");
            assert_eq!(command.stdin_is_terminal, expected, "{what}");
        }
    }

    #[test]
    fn a_large_minor_number_is_split_around_the_major() {
        // `new_encode_dev` in the kernel: bits 0 to 7 and 20 to 31 are the minor number.
        assert_eq!(device(136 << 8 | 3), (136, 3));
        assert_eq!(device(136 << 8 | 0x2c | 1 << 20), (136, 300));
    }
}
