//! Tests of a process's children.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

use super::{MAX_GROUP_MEMBERS, ProcFs};

/// Thread `tid` of process `pid` under `root` has the children `children`, as the kernel writes them.
fn write_thread(root: &Path, pid: u32, tid: u32, children: &[u32]) {
    let dir = root.join(format!("{pid}/task/{tid}"));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let pids: Vec<String> = children.iter().map(u32::to_string).collect();
    std::fs::write(dir.join("children"), pids.join(" ") + " ").expect("children");
}

#[test]
fn the_children_of_every_thread_are_listed() {
    let dir = tempfile::tempdir().expect("tempdir");
    write_thread(dir.path(), 70, 70, &[71, 72]);
    write_thread(dir.path(), 70, 75, &[4_194_304]);
    write_thread(dir.path(), 80, 80, &[]);
    let fs = ProcFs::at(dir.path());
    let mut children = fs.children(70);
    children.sort_unstable();
    assert_eq!(children, [71, 72, 4_194_304]);
    assert_eq!(fs.children(80), Vec::<u32>::new());
    assert_eq!(fs.children(99), Vec::<u32>::new(), "no such process");
}

#[test]
fn the_children_are_capped() {
    let dir = tempfile::tempdir().expect("tempdir");
    // More than one read takes, so the last one read is cut short: it must not be returned as another pid.
    let many: Vec<u32> = (1_000_000..1_001_000).collect();
    write_thread(dir.path(), 70, 70, &many);
    let children = ProcFs::at(dir.path()).children(70);
    assert_eq!(children, many[..MAX_GROUP_MEMBERS]);
}

#[test]
fn a_shells_background_job_is_its_child() {
    // It ends its job, then itself, once its input closes, which a failing assertion does too.
    let mut sh = Command::new("sh")
        .args(["-c", "sleep 60 & echo $!; read _; kill $!"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn sh");
    let mut job = String::new();
    BufReader::new(sh.stdout.take().expect("stdout"))
        .read_line(&mut job)
        .expect("the job's pid");
    let job: u32 = job.trim().parse().expect("a pid");
    assert_eq!(ProcFs::system().children(sh.id()), [job]);
    drop(sh.stdin.take());
    sh.wait().expect("sh ends");
}
