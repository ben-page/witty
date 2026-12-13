//! Processes as `/proc` describes them (Linux): a process's working directory, name and identity, the members
//! of a process group and one environment variable. Every read goes through a [`ProcFs`] rooted at `/proc`, or
//! at a fixture tree in tests.

use std::fs::File;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::path::PathBuf;

use rustix::fs::{AtFlags, Mode, OFlags};

/// What the kernel appends to the `/proc/<pid>/cwd` text of a removed folder.
const DELETED_SUFFIX: &str = " (deleted)";
/// Most bytes read from a one-line `/proc/<pid>` file (`comm`, `stat`); both are far shorter.
pub(super) const PROC_LINE_MAX_BYTES: u64 = 4096;

/// Opens the folder `/proc/<pid>`. Files read relative to it all describe the process that held
/// `pid` when it was opened: once that process is reaped, reads fail rather than reaching a later
/// process that reuses the pid.
fn open_proc_dir(pid: u32) -> Option<OwnedFd> {
    open_proc_dir_in(Path::new("/proc"), pid)
}

/// Opens the folder `<root>/<pid>` of a tree laid out as `/proc`, as [`open_proc_dir`] does.
pub(super) fn open_proc_dir_in(root: &Path, pid: u32) -> Option<OwnedFd> {
    rustix::fs::open(
        root.join(pid.to_string()),
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()
}

/// At most `max` bytes of the file `name` in the open `/proc/<pid>` folder `dir`.
pub(super) fn read_proc_file(dir: &OwnedFd, name: &str, max: u64) -> Option<Vec<u8>> {
    let fd = rustix::fs::openat(dir, name, OFlags::RDONLY | OFlags::CLOEXEC, Mode::empty()).ok()?;
    let mut raw = Vec::new();
    File::from(fd).take(max).read_to_end(&mut raw).ok()?;
    Some(raw)
}

/// The working directory of process `pid`, from `/proc/<pid>/cwd`. `None` if the process is gone,
/// the path is not UTF-8, or the folder was removed.
///
/// The kernel reports a removed folder as its old path followed by ` (deleted)`, and a live folder
/// may carry that name too. So for a text ending in ` (deleted)` the folder itself is asked, through
/// `/proc/<pid>/cwd` rather than by walking the path: a removed folder has no links left
/// (`st_nlink == 0`), a live one keeps its text.
#[must_use]
pub fn proc_cwd(pid: u32) -> Option<String> {
    let dir = open_proc_dir(pid)?;
    let text = rustix::fs::readlinkat(&dir, "cwd", Vec::new())
        .ok()?
        .into_string()
        .ok()?;
    if !text.ends_with(DELETED_SUFFIX) {
        return Some(text);
    }
    let cwd = rustix::fs::statat(&dir, "cwd", AtFlags::empty()).ok()?;
    (cwd.st_nlink != 0).then_some(text)
}

/// The name of process `pid` (`/proc/<pid>/comm`: the executable's file
/// name, cut to 15 bytes by the kernel, unless the process renamed itself).
/// `None` if the process is gone or the name is unreadable.
#[must_use]
pub fn process_name(pid: u32) -> Option<String> {
    read_comm(&open_proc_dir(pid)?)
}

/// The process name from `comm` in the open `/proc/<pid>` folder `dir`.
pub(super) fn read_comm(dir: &OwnedFd) -> Option<String> {
    let comm = String::from_utf8(read_proc_file(dir, "comm", PROC_LINE_MAX_BYTES)?).ok()?;
    Some(comm.trim_end_matches('\n').to_owned())
}

/// What identifies a process: enough to recognise a program and to tell a
/// process from a later one that reused its pid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcIdentity {
    /// The process name, as [`process_name`] reports it.
    pub name: String,
    /// The command line (`/proc/<pid>/cmdline`), at most 256 arguments from
    /// the first 64 KiB, invalid UTF-8 replaced. Empty for a process that
    /// hides its command line (kernel threads, zombies).
    pub argv: Vec<String>,
    /// When the process started, in clock ticks since boot (`/proc/<pid>/stat`
    /// field 22). Together with the pid it names one process for the life of
    /// the machine.
    pub start_ticks: u64,
    /// The executable's path (`/proc/<pid>/exe`), if readable and UTF-8.
    pub exe: Option<String>,
}

impl ProcIdentity {
    /// The command line for the user: the arguments joined by spaces, or the process name when it hides them.
    #[must_use]
    pub fn command_line(&self) -> String {
        if self.argv.is_empty() {
            self.name.clone()
        } else {
            self.argv.join(" ")
        }
    }
}

/// Most bytes of `/proc/<pid>/cmdline` read.
pub(super) const CMDLINE_MAX_BYTES: u64 = 64 * 1024;
/// Most arguments kept from the command line.
const CMDLINE_MAX_ARGS: usize = 256;

/// The identity of process `pid` ([`ProcFs::identity`](crate::ProcFs::identity) on the system's
/// `/proc`).
#[must_use]
pub fn proc_identity(pid: u32) -> Option<ProcIdentity> {
    crate::ProcFs::system().identity(pid)
}

/// Splits a raw `/proc/<pid>/cmdline` into at most 256 arguments, replacing
/// invalid UTF-8. Arguments are NUL-terminated; an empty command line has none.
pub(super) fn parse_cmdline(raw: &[u8]) -> Vec<String> {
    if raw.is_empty() {
        return Vec::new();
    }
    raw.strip_suffix(&[0])
        .unwrap_or(raw)
        .split(|&b| b == 0)
        .take(CMDLINE_MAX_ARGS)
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect()
}

/// Field `n` (counted from 1, `n` at least 3) of a `/proc/<pid>/stat` line, such as 5 (the
/// process group) or 22 (the start time). The name (field 2) may contain spaces and parentheses,
/// so the fields are counted from the last `)`; the field after it is field 3.
pub(super) fn parse_stat_field<T: std::str::FromStr>(stat: &str, n: usize) -> Option<T> {
    let after = &stat[stat.rfind(')')? + 1..];
    after
        .split_whitespace()
        .nth(n.checked_sub(3)?)?
        .parse()
        .ok()
}

/// Most bytes of `/proc/<pid>/environ` read.
const ENVIRON_MAX_BYTES: u64 = 256 * 1024;
/// Most members of a process group returned; a pipeline or a launcher chain has a handful.
pub const MAX_GROUP_MEMBERS: usize = 64;

/// A `/proc` tree: the system's, or a fixture laid out the same way.
#[derive(Clone, Debug)]
pub struct ProcFs {
    root: PathBuf,
}

impl ProcFs {
    /// The system's `/proc`.
    #[must_use]
    pub fn system() -> Self {
        Self::at("/proc")
    }

    /// The tree at `root`, laid out as `/proc` (`<root>/<pid>/stat` and so on).
    #[must_use]
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The identity of process `pid`. `None` if the process is gone or its `comm`, `cmdline`
    /// or `stat` is unreadable or malformed; an unreadable `exe` is only `exe: None`. Reads from
    /// one opened `<root>/<pid>` folder, so every part describes the same process; call it from a
    /// thread that may block briefly, not per frame.
    #[must_use]
    pub fn identity(&self, pid: u32) -> Option<ProcIdentity> {
        let dir = open_proc_dir_in(&self.root, pid)?;
        let name = read_comm(&dir)?;
        let argv = parse_cmdline(&read_proc_file(&dir, "cmdline", CMDLINE_MAX_BYTES)?);
        let stat = String::from_utf8(read_proc_file(&dir, "stat", PROC_LINE_MAX_BYTES)?).ok()?;
        Some(ProcIdentity {
            name,
            argv,
            start_ticks: parse_stat_field(&stat, 22)?,
            exe: rustix::fs::readlinkat(&dir, "exe", Vec::new())
                .ok()
                .and_then(|p| p.into_string().ok()),
        })
    }

    /// The processes in process group `pgid` (`stat` field 5), the leader (`pgid` itself)
    /// first, then the others by pid; at most [`MAX_GROUP_MEMBERS`]. Lists the whole tree, so
    /// call it when the foreground changes, not on every poll.
    #[must_use]
    pub fn group(&self, pgid: u32) -> Vec<u32> {
        let Ok(dir) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut members: Vec<u32> = dir
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
            .filter(|&pid| self.pgrp(pid) == Some(pgid))
            .collect();
        members.sort_unstable_by_key(|&pid| (pid != pgid, pid));
        members.truncate(MAX_GROUP_MEMBERS);
        members
    }

    fn pgrp(&self, pid: u32) -> Option<u32> {
        let dir = open_proc_dir_in(&self.root, pid)?;
        let stat = String::from_utf8(read_proc_file(&dir, "stat", PROC_LINE_MAX_BYTES)?).ok()?;
        parse_stat_field(&stat, 5)
    }

    /// The value of environment variable `name` in process `pid` as it started
    /// (`/proc/<pid>/environ`, first 256 KiB); `None` when it is not set, not UTF-8, or the file
    /// is unreadable (another user's process).
    #[must_use]
    pub fn env_var(&self, pid: u32, name: &str) -> Option<String> {
        let dir = open_proc_dir_in(&self.root, pid)?;
        let raw = read_proc_file(&dir, "environ", ENVIRON_MAX_BYTES)?;
        raw.split(|&b| b == 0)
            .find_map(|kv| kv.strip_prefix(name.as_bytes())?.strip_prefix(b"="))
            .and_then(|v| String::from_utf8(v.to_vec()).ok())
    }
}

/// Writes a fixture process `pid` under `root`.
#[cfg(test)]
fn write_fixture_process(
    root: &Path,
    pid: u32,
    fixture: &FixtureProcess<'_>,
) -> std::io::Result<()> {
    let dir = root.join(pid.to_string());
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("comm"), format!("{}\n", fixture.comm))?;
    let mut cmdline = Vec::new();
    for a in fixture.argv {
        cmdline.extend_from_slice(a.as_bytes());
        cmdline.push(0);
    }
    std::fs::write(dir.join("cmdline"), cmdline)?;
    // Fields 3 to 21 are placeholders but for field 5 (the process group).
    let mut fields = vec!["0".to_owned(); 19];
    fields[0] = "S".to_owned();
    fields[2] = fixture.pgrp.to_string();
    std::fs::write(
        dir.join("stat"),
        format!(
            "{pid} ({}) {} {} 0 0\n",
            fixture.comm,
            fields.join(" "),
            fixture.start_ticks
        ),
    )?;
    let mut environ = Vec::new();
    for (k, v) in fixture.env {
        environ.extend_from_slice(format!("{k}={v}").as_bytes());
        environ.push(0);
    }
    std::fs::write(dir.join("environ"), environ)?;
    if let Some(exe) = fixture.exe {
        std::os::unix::fs::symlink(exe, dir.join("exe"))?;
    }
    Ok(())
}

/// One process of a fixture `/proc` tree ([`write_fixture_process`]).
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default)]
struct FixtureProcess<'a> {
    /// `comm`.
    comm: &'a str,
    /// `cmdline`.
    argv: &'a [&'a str],
    /// `stat` field 5.
    pgrp: u32,
    /// `stat` field 22.
    start_ticks: u64,
    /// `environ`.
    env: &'a [(&'a str, &'a str)],
    /// Where `exe` points, if anywhere.
    exe: Option<&'a str>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn tree() -> (tempfile::TempDir, ProcFs) {
        let dir = tempfile::tempdir().expect("tempdir");
        let fs = ProcFs::at(dir.path());
        let p = |pid, f: FixtureProcess<'_>| {
            write_fixture_process(dir.path(), pid, &f).expect("fixture");
        };
        // npx: npm leads group 40; claude is its grandchild in the same group.
        p(
            40,
            FixtureProcess {
                comm: "npm exec @anthr",
                argv: &["npm exec @anthropic-ai/claude-code"],
                pgrp: 40,
                start_ticks: 100,
                ..FixtureProcess::default()
            },
        );
        p(
            41,
            FixtureProcess {
                comm: "sh",
                argv: &["sh", "-c", "claude"],
                pgrp: 40,
                start_ticks: 101,
                ..FixtureProcess::default()
            },
        );
        p(
            52,
            FixtureProcess {
                comm: "claude",
                argv: &["claude"],
                pgrp: 40,
                start_ticks: 102,
                env: &[("HOME", "/home/u"), ("CLAUDE_CONFIG_DIR", "/cfg")],
                exe: Some("/home/u/.local/share/claude/versions/2.1.341"),
            },
        );
        // The shell, in its own group.
        p(
            30,
            FixtureProcess {
                comm: "bash",
                argv: &["bash"],
                pgrp: 30,
                start_ticks: 90,
                ..FixtureProcess::default()
            },
        );
        (dir, fs)
    }

    #[test]
    fn a_group_lists_its_leader_first_then_the_rest() {
        let (_d, fs) = tree();
        assert_eq!(fs.group(40), [40, 41, 52]);
        assert_eq!(fs.group(30), [30]);
        assert_eq!(fs.group(99), Vec::<u32>::new());
        assert_eq!(ProcFs::at("/no/such/proc").group(1), Vec::<u32>::new());
    }

    #[test]
    fn identity_reads_name_argv_start_and_exe() {
        let (_d, fs) = tree();
        let id = fs.identity(52).expect("identity");
        assert_eq!(id.name, "claude");
        assert_eq!(id.argv, ["claude"]);
        assert_eq!(id.start_ticks, 102);
        assert_eq!(
            id.exe.as_deref(),
            Some("/home/u/.local/share/claude/versions/2.1.341")
        );
        // A name with spaces and no exe link.
        let npm = fs.identity(40).expect("identity");
        assert_eq!(npm.name, "npm exec @anthr");
        assert_eq!(npm.exe, None);
        assert_eq!(fs.identity(7), None);
    }

    #[test]
    fn env_var_finds_one_variable() {
        let (_d, fs) = tree();
        assert_eq!(fs.env_var(52, "CLAUDE_CONFIG_DIR").as_deref(), Some("/cfg"));
        assert_eq!(fs.env_var(52, "HOME").as_deref(), Some("/home/u"));
        // A prefix of another name is not that name.
        assert_eq!(fs.env_var(52, "HOM"), None);
        assert_eq!(fs.env_var(41, "HOME"), None);
        assert_eq!(fs.env_var(7, "HOME"), None);
    }

    #[test]
    fn the_system_tree_has_this_process_in_its_group() {
        let me = std::process::id();
        let fs = ProcFs::system();
        let id = fs.identity(me).expect("own identity");
        assert_eq!(Some(id.clone()), crate::proc_identity(me));
        assert!(id.exe.is_some());
        let stat = std::fs::read_to_string(format!("/proc/{me}/stat")).expect("stat");
        let pgrp = parse_stat_field(&stat, 5).expect("pgrp");
        assert!(fs.group(pgrp).contains(&me));
    }

    #[test]
    fn proc_identity_of_self() {
        let id = proc_identity(std::process::id()).expect("own identity");
        assert_ne!(id.name, "");
        let exe = std::env::current_exe().expect("exe");
        let exe_name = exe.file_name().expect("file name").to_string_lossy();
        assert!(
            id.argv.first().is_some_and(|a| a.ends_with(&*exe_name)),
            "argv {:?} vs {exe_name}",
            id.argv
        );
        assert!(id.start_ticks > 0);
    }

    #[test]
    fn proc_identity_parses_comm_with_parens_and_spaces() {
        let stat = "123 (a) b) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 424242 23 24";
        assert_eq!(parse_stat_field::<u64>(stat, 22), Some(424_242));
        assert_eq!(parse_stat_field::<u32>(stat, 5), Some(2));
        assert_eq!(parse_stat_field::<u64>("123 (a", 22), None);
        assert_eq!(parse_stat_field::<u64>("123 (a) S 1", 22), None);
    }

    #[test]
    fn parse_cmdline_splits_caps_and_decodes_lossily() {
        assert_eq!(parse_cmdline(b""), Vec::<String>::new());
        assert_eq!(parse_cmdline(b"a\0b c\0"), ["a", "b c"]);
        assert_eq!(parse_cmdline(b"a\0\0b"), ["a", "", "b"]);
        assert_eq!(parse_cmdline(b"x\xffy\0"), ["x\u{fffd}y"]);
        let many = "a\0".repeat(CMDLINE_MAX_ARGS + 50);
        assert_eq!(parse_cmdline(many.as_bytes()).len(), CMDLINE_MAX_ARGS);
    }

    #[test]
    fn proc_identity_of_missing_pid_is_none() {
        assert_eq!(proc_identity(u32::MAX - 1), None);
    }

    #[test]
    fn process_name_of_self() {
        // The kernel keeps the first 15 bytes of the executable's file name.
        let exe = std::env::current_exe().unwrap();
        let file = exe.file_name().unwrap().to_str().unwrap();
        let expected = &file.as_bytes()[..file.len().min(15)];
        let name = process_name(std::process::id()).unwrap();
        assert_eq!(name.as_bytes(), expected);
        assert_eq!(process_name(u32::MAX), None);
    }

    #[test]
    fn proc_cwd_of_self() {
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(proc_cwd(std::process::id()).as_deref(), cwd.to_str());
        assert_eq!(proc_cwd(u32::MAX), None);
    }

    /// A `sleep` child, killed and reaped on drop so a failing assertion leaves none behind.
    struct Sleeper(std::process::Child);
    impl Sleeper {
        fn in_dir(dir: &Path) -> Self {
            // `spawn` returns after the exec, so the child's folder is already `dir`.
            Self(
                std::process::Command::new("sleep")
                    .arg("30")
                    .current_dir(dir)
                    .spawn()
                    .expect("spawn sleep"),
            )
        }
        fn pid(&self) -> u32 {
            self.0.id()
        }
    }
    impl Drop for Sleeper {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn proc_cwd_of_a_removed_folder_is_none() {
        let dir = tempfile::tempdir().expect("tempdir");
        let gone = dir.path().join("gone");
        std::fs::create_dir(&gone).expect("mkdir");
        let child = Sleeper::in_dir(&gone);
        assert_eq!(proc_cwd(child.pid()).as_deref(), gone.to_str());
        std::fs::remove_dir(&gone).expect("rmdir");
        assert_eq!(proc_cwd(child.pid()), None);
    }

    #[test]
    fn proc_cwd_keeps_a_live_folder_named_deleted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let live = dir.path().join("x (deleted)");
        std::fs::create_dir(&live).expect("mkdir");
        let child = Sleeper::in_dir(&live);
        assert_eq!(proc_cwd(child.pid()).as_deref(), live.to_str());

        // A removed `y` whose text names a live `y (deleted)` beside it is still removed.
        let gone = dir.path().join("y");
        std::fs::create_dir(&gone).expect("mkdir");
        let removed = Sleeper::in_dir(&gone);
        std::fs::remove_dir(&gone).expect("rmdir");
        std::fs::create_dir(dir.path().join("y (deleted)")).expect("mkdir");
        assert_eq!(proc_cwd(removed.pid()), None);

        // A removed folder whose own name ends in ` (deleted)` reads `… (deleted) (deleted)`.
        drop(child);
        let again = Sleeper::in_dir(&live);
        std::fs::remove_dir(&live).expect("rmdir");
        assert_eq!(proc_cwd(again.pid()), None);
    }

    /// Restores mode 0700 on a folder on drop, so a failing test leaves a removable tempdir.
    struct Reopen<'a>(&'a Path);
    impl Drop for Reopen<'_> {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(0o700));
        }
    }

    #[test]
    fn proc_cwd_keeps_a_live_folder_named_deleted_that_its_path_cannot_reach() {
        if crate::own_euid() == 0 {
            eprintln!("skipped: root walks a mode-0 folder, so the path stays reachable");
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let locked = dir.path().join("locked");
        let live = locked.join("x (deleted)");
        std::fs::create_dir_all(&live).expect("mkdir");
        let child = Sleeper::in_dir(&live);
        // The path no longer resolves for anyone but root; the folder is still live.
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("chmod");
        let _reopen = Reopen(&locked);
        assert_eq!(proc_cwd(child.pid()).as_deref(), live.to_str());
    }
}
