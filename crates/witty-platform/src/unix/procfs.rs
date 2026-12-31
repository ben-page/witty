//! Processes as `/proc` describes them (Linux): a process's working directory, name and identity, the members
//! of a process group, open files and one environment variable. Reads go through a [`ProcFs`] rooted at
//! `/proc` or at a fixture tree in tests.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::path::PathBuf;

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, StatxFlags};

use super::files::{directory_flags, open_search_dir_no_follow};

/// What the kernel appends to the link text of a removed file or folder.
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
/// the path is not UTF-8, or the folder was removed or cannot be shown to be live.
///
/// The kernel reports a removed folder as its old path followed by ` (deleted)`, and a live folder
/// may carry that name too. So for a text ending in ` (deleted)` the folder itself is asked, through
/// `/proc/<pid>/cwd` rather than by walking the path: a removed folder has no links left, a live one
/// keeps its text. A folder whose link count cannot be had (`statx` fails, or does not fill it in)
/// is not reported.
///
/// A mount whose server no longer answers does not hold this up: the kernel makes the text from what it
/// has in memory, and the link count is asked for with `AT_STATX_DONT_SYNC`, which takes the count the
/// kernel holds where a plain `stat` asks the server and waits. This was measured on a FUSE mount whose
/// server had stopped answering, and on no other kind. NFS has two limits, known from reading the kernel
/// source, not measured:
/// - A folder that another machine removed may still have its old count here, and then keeps its text.
/// - A folder removed from this machine is looked up again on the way to it, which can ask the server and
///   wait.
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
    let cwd = rustix::fs::statx(&dir, "cwd", AtFlags::STATX_DONT_SYNC, StatxFlags::NLINK).ok()?;
    has_links(cwd.stx_mask, cwd.stx_nlink).then_some(text)
}

/// Whether a `statx` answer, `mask` the fields it filled in, shows a folder with links left. A count it did not fill
/// in shows nothing.
fn has_links(mask: u32, nlink: u32) -> bool {
    StatxFlags::from_bits_retain(mask).contains(StatxFlags::NLINK) && nlink != 0
}

/// Whether process `pid` is in this process's mount namespace, so that a path names the same file in both. False when
/// either namespace cannot be read: the process is gone or has ended, or belongs to another user. Reads two links of
/// `/proc`; touches no mount.
///
/// It says nothing about one folder: where the folder's mount was lazily unmounted or mounted over, the text of
/// [`proc_cwd`] may name another folder or none, in the same namespace too.
#[must_use]
pub fn shares_mounts(pid: u32) -> bool {
    let namespace =
        |process: &str| rustix::fs::readlink(format!("/proc/{process}/ns/mnt"), Vec::new()).ok();
    namespace(&pid.to_string()).is_some_and(|theirs| namespace("self") == Some(theirs))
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
pub(super) const CMDLINE_MAX_BYTES: usize = 64 * 1024;
/// Most arguments kept from the command line.
pub(super) const CMDLINE_MAX_ARGS: usize = 256;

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

/// Most descriptor links read per foreground process.
const MAX_FDS_READ: usize = 1024;
/// Most regular file paths kept per foreground process.
const MAX_OPEN_FILES: usize = 16;

/// Most bytes of `/proc/<pid>/environ` read.
const ENVIRON_MAX_BYTES: u64 = 256 * 1024;
/// Ticks of a process's start time in a second (`USER_HZ`): Linux shows programs this on every machine Witty runs on.
const TICKS_PER_SEC: u64 = 100;
/// Most bytes of `/proc/<pid>/cgroup` read: a line for each hierarchy, each at most a path long.
const CGROUP_MAX_BYTES: u64 = 64 * 1024;
/// Most members of a process group, and most children of a process, returned; a pipeline, a launcher chain or a shell's
/// jobs are a handful.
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
        let argv = parse_cmdline(&read_proc_file(&dir, "cmdline", CMDLINE_MAX_BYTES as u64)?);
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

    /// The processes of every process group (`stat` field 5), by the group's id: the leader (the
    /// process with that id) first, then the others by pid; at most [`MAX_GROUP_MEMBERS`] of each.
    /// Opens a folder and reads a file for every process of the tree, so call it when something
    /// changed, not on every poll.
    #[must_use]
    pub fn groups(&self) -> HashMap<u32, Vec<u32>> {
        let Ok(dir) = std::fs::read_dir(&self.root) else {
            return HashMap::new();
        };
        let mut groups: HashMap<u32, Vec<u32>> = HashMap::new();
        let pids = dir
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok());
        for pid in pids {
            if let Some(pgid) = self.pgrp(pid) {
                groups.entry(pgid).or_default().push(pid);
            }
        }
        for (pgid, members) in &mut groups {
            members.sort_unstable_by_key(|pid| (pid != pgid, *pid));
            members.truncate(MAX_GROUP_MEMBERS);
        }
        groups
    }

    /// The child processes of process `pid`, those of each of its threads (`task/<tid>/children`);
    /// at most [`MAX_GROUP_MEMBERS`]. Empty once the process is gone, and on a kernel built without
    /// `CONFIG_PROC_CHILDREN`. Reads one folder and one file per thread, so it is cheap enough to
    /// poll.
    #[must_use]
    pub fn children(&self, pid: u32) -> Vec<u32> {
        let tasks = self.root.join(pid.to_string()).join("task");
        let (Some(dir), Ok(threads)) =
            (open_proc_dir_in(&self.root, pid), std::fs::read_dir(tasks))
        else {
            return Vec::new();
        };
        threads
            .filter_map(Result::ok)
            .filter_map(|thread| {
                let name = format!("task/{}/children", thread.file_name().to_str()?);
                String::from_utf8(read_proc_file(&dir, &name, PROC_LINE_MAX_BYTES)?).ok()
            })
            .flat_map(|children| {
                let pids = children.split_ascii_whitespace();
                pids.filter_map(|p| p.parse().ok()).collect::<Vec<u32>>()
            })
            // Far fewer than one read of a file holds, so a pid cut short at its end is not taken.
            .take(MAX_GROUP_MEMBERS)
            .collect()
    }

    /// The machine's start (`sys/kernel/random/boot_id`), and the time since then in the ticks of
    /// [`ProcIdentity::start_ticks`] (`uptime`). `None` if either is unreadable or malformed.
    #[must_use]
    pub fn moment(&self) -> Option<(String, u64)> {
        let read = |name: &str| {
            let file = File::open(self.root.join(name)).ok()?;
            let mut text = String::new();
            file.take(PROC_LINE_MAX_BYTES)
                .read_to_string(&mut text)
                .ok()?;
            Some(text)
        };
        let boot = read("sys/kernel/random/boot_id")?.trim().to_owned();
        let uptime = read("uptime")?;
        let (secs, hundredths) = uptime.split_whitespace().next()?.split_once('.')?;
        // Two digits, so hundredths, and there are as many ticks in a second.
        let part: u64 = hundredths.parse().ok().filter(|p| *p < TICKS_PER_SEC)?;
        let ticks = secs
            .parse::<u64>()
            .ok()?
            .checked_mul(TICKS_PER_SEC)?
            .checked_add(part)?;
        (!boot.is_empty()).then_some((boot, ticks))
    }

    fn pgrp(&self, pid: u32) -> Option<u32> {
        self.stat_field(pid, 5)
    }

    fn stat_field(&self, pid: u32, n: usize) -> Option<u32> {
        let dir = open_proc_dir_in(&self.root, pid)?;
        let stat = String::from_utf8(read_proc_file(&dir, "stat", PROC_LINE_MAX_BYTES)?).ok()?;
        parse_stat_field(&stat, n)
    }

    /// The parent of process `pid` (`stat` field 4); 0 for one with no parent in this pid namespace.
    /// `None` once the process is gone. A process whose parent exits gets another one, so the answer
    /// can be out of date at once.
    #[must_use]
    pub fn parent(&self, pid: u32) -> Option<u32> {
        self.stat_field(pid, 4)
    }

    /// The cgroup of process `pid` in the unified hierarchy (cgroup v2): the path of the `0::` line of
    /// `/proc/<pid>/cgroup`, from the hierarchy's root. `None` once the process is gone, and where
    /// only cgroup v1 is mounted.
    #[must_use]
    pub fn cgroup(&self, pid: u32) -> Option<String> {
        let dir = open_proc_dir_in(&self.root, pid)?;
        let raw = String::from_utf8(read_proc_file(&dir, "cgroup", CGROUP_MAX_BYTES)?).ok()?;
        raw.lines()
            .find_map(|line| line.strip_prefix("0::"))
            .map(str::to_owned)
    }

    /// At most 16 open regular files directly in `dirs`, from the first 1024 descriptors.
    /// Skips deleted or unreadable paths and symlinks anywhere in a target's path.
    #[must_use]
    pub fn open_files(&self, pid: u32, dirs: &[PathBuf]) -> Vec<String> {
        if dirs.is_empty() {
            return Vec::new();
        }
        let Some(targets) = self.fd_targets(pid) else {
            return Vec::new();
        };
        targets
            .filter_map(|target| {
                let target = target?.into_string().ok()?;
                let path = Path::new(&target);
                let parent = path.parent()?;
                if !path.is_absolute()
                    || target.ends_with(DELETED_SUFFIX)
                    || !dirs.iter().any(|dir| dir == parent)
                {
                    return None;
                }
                let dir = open_search_dir_no_follow(parent).ok()?;
                let stat =
                    rustix::fs::statat(&dir, path.file_name()?, AtFlags::SYMLINK_NOFOLLOW).ok()?;
                (FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile).then_some(target)
            })
            .take(MAX_OPEN_FILES)
            .collect()
    }

    /// Read links relative to the same open folder throughout, even if the pid is reused.
    /// One item per descriptor, including `None` for a failed read.
    fn fd_targets(&self, pid: u32) -> Option<impl Iterator<Item = Option<std::ffi::CString>>> {
        let path = self.root.join(pid.to_string()).join("fd");
        let dir = rustix::fs::open(path, directory_flags(), Mode::empty()).ok()?;
        Some(
            Dir::read_from(&dir)
                .ok()?
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_bytes().iter().all(u8::is_ascii_digit))
                .take(MAX_FDS_READ)
                .map(move |entry| rustix::fs::readlinkat(&dir, entry.file_name(), Vec::new()).ok()),
        )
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
mod children_tests;
#[cfg(test)]
mod cwd_tests;

#[cfg(test)]
mod tests {
    use super::*;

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
        let groups = HashMap::from([(40, vec![40, 41, 52]), (30, vec![30])]);
        assert_eq!(fs.groups(), groups);
        assert_eq!(ProcFs::at("/no/such/proc").groups(), HashMap::new());
    }

    #[test]
    fn parent_reads_stat_field_4() {
        let (dir, fs) = tree();
        let fields = "S 40 41 42 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 103 0 0";
        std::fs::write(
            dir.path().join("52/stat"),
            format!("52 (a) S 7 (b) {fields}\n"),
        )
        .unwrap();
        assert_eq!(fs.parent(52), Some(40));
        assert_eq!(fs.parent(7), None, "no such process");
        std::fs::write(dir.path().join("52/stat"), "52 (a) S").unwrap();
        assert_eq!(fs.parent(52), None, "cut short");
        assert_eq!(
            ProcFs::system().parent(std::process::id()),
            Some(std::os::unix::process::parent_id())
        );
    }

    #[test]
    fn a_moment_is_on_the_clock_of_the_start_times() {
        let (dir, fs) = tree();
        assert_eq!(fs.moment(), None);
        let random = dir.path().join("sys/kernel/random");
        std::fs::create_dir_all(&random).unwrap();
        std::fs::write(random.join("boot_id"), "0b-1c\n").unwrap();
        let uptime = dir.path().join("uptime");
        std::fs::write(&uptime, "350735.47 234388.90\n").unwrap();
        assert_eq!(fs.moment(), Some(("0b-1c".to_owned(), 35_073_547)));
        for bad in ["", "350735", "350735.470 1.00", "x.47", "-1.00"] {
            std::fs::write(&uptime, bad).unwrap();
            assert_eq!(fs.moment(), None, "{bad:?}");
        }

        // A process that starts between two moments has its start between them.
        let system = ProcFs::system();
        let (boot, before) = system.moment().unwrap();
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let started = system.identity(child.id()).unwrap().start_ticks;
        let (same, after) = system.moment().unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(boot, same);
        assert!(
            (before..=after).contains(&started),
            "{before} {started} {after}"
        );
    }

    #[test]
    fn cgroup_is_the_path_of_the_unified_line() {
        let (dir, fs) = tree();
        let file = dir.path().join("52/cgroup");
        let path = "/user.slice/user@1000.service/app.slice/a b:c.scope";
        std::fs::write(
            &file,
            format!("4:memory:/old\n1:name=systemd:/x\n0::{path}\n"),
        )
        .unwrap();
        assert_eq!(fs.cgroup(52).as_deref(), Some(path));
        std::fs::write(&file, "4:memory:/old\n10::/x\n").unwrap();
        assert_eq!(fs.cgroup(52), None, "cgroup v1 only");
        assert_eq!(fs.cgroup(7), None, "no such process");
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
    fn open_files_keeps_only_present_regular_files_in_the_dirs() {
        use std::os::unix::fs::symlink;

        let (temp, fs) = tree();
        let root = temp.path().canonicalize().unwrap();
        let fds = root.join("52/fd");
        let dir = root.join("agent/presence");
        let alias = root.join("alias");
        std::fs::create_dir(&fds).unwrap();
        std::fs::create_dir_all(dir.join("child")).unwrap();
        for name in ["present", "gone (deleted)", "child/nested"] {
            File::create(dir.join(name)).unwrap();
        }
        symlink(dir.join("present"), dir.join("link")).unwrap();
        symlink(root.join("agent"), &alias).unwrap();
        for (n, target) in [
            dir.join("present"),
            dir.join("child"),
            dir.join("child/nested"),
            dir.join("gone (deleted)"),
            dir.join("missing"),
            dir.join("link"),
            alias.join("presence/present"),
            root.join("52/comm"),
            PathBuf::from("socket:[1]"),
            PathBuf::from("pipe:[1]"),
        ]
        .iter()
        .enumerate()
        {
            symlink(target, fds.join(n.to_string())).unwrap();
        }
        let dirs = [dir.clone(), alias.join("presence")];
        assert_eq!(
            fs.open_files(52, &dirs),
            [dir.join("present").to_str().unwrap()]
        );
        assert_eq!(fs.open_files(7, &dirs), Vec::<String>::new());
        assert_eq!(fs.open_files(52, &[]), Vec::<String>::new());
    }

    #[test]
    fn open_files_checks_a_known_name_in_a_search_only_folder() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let (temp, fs) = tree();
        let root = temp.path().canonicalize().unwrap();
        let fds = root.join("52/fd");
        let dir = root.join("presence");
        let file = dir.join("session.lock");
        std::fs::create_dir(&fds).unwrap();
        std::fs::create_dir(&dir).unwrap();
        File::create(&file).unwrap();
        symlink(&file, fds.join("3")).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o300)).unwrap();
        let files = fs.open_files(52, std::slice::from_ref(&dir));
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(files, [file.to_str().unwrap()]);
    }

    #[test]
    fn open_files_stops_at_the_descriptor_cap() {
        let (temp, fs) = tree();
        let root = temp.path().canonicalize().unwrap();
        let fds = root.join("52/fd");
        std::fs::create_dir(&fds).unwrap();
        for n in 0..2000 {
            let entry = fds.join(n.to_string());
            if n % 2 == 0 {
                // A failed readlink costs one descriptor too.
                File::create(entry).unwrap();
                continue;
            }
            let file = root.join(format!("{n}.lock"));
            File::create(&file).unwrap();
            std::os::unix::fs::symlink(file, entry).unwrap();
        }
        // Every 1024 entries contain at least 24 regular files, regardless of directory order.
        // Count attempts separately so the smaller result cap cannot hide excess reads.
        assert_eq!(fs.fd_targets(52).unwrap().count(), MAX_FDS_READ);
        assert_eq!(fs.open_files(52, &[root]).len(), MAX_OPEN_FILES);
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
        assert!(fs.groups()[&pgrp].contains(&me));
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
}
