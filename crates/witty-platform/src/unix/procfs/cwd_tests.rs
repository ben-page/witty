//! Tests of a process's folder.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use rustix::fs::StatxFlags;

use super::{has_links, proc_cwd, shares_mounts};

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
    let dir = tempfile::tempdir().expect("tempdir");
    let locked = dir.path().join("locked");
    let live = locked.join("x (deleted)");
    std::fs::create_dir_all(&live).expect("mkdir");
    let child = Sleeper::in_dir(&live);
    // Check the permission assumption even for a non-root user with extra capabilities.
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    let _reopen = Reopen(&locked);
    assert_eq!(
        std::fs::metadata(&live)
            .expect_err("needs a user who cannot walk a mode-0 folder")
            .kind(),
        std::io::ErrorKind::PermissionDenied
    );
    assert_eq!(proc_cwd(child.pid()).as_deref(), live.to_str());
}

#[test]
fn only_a_link_count_the_kernel_filled_in_shows_a_live_folder() {
    let filled = (StatxFlags::NLINK | StatxFlags::TYPE).bits();
    assert!(has_links(filled, 1));
    assert!(!has_links(filled, 0));
    assert!(!has_links(StatxFlags::TYPE.bits(), 1));
}

#[test]
fn shares_mounts_is_true_for_a_child_and_false_for_no_process() {
    let child = Sleeper::in_dir(Path::new("/"));
    assert!(shares_mounts(std::process::id()));
    assert!(shares_mounts(child.pid()));
    assert!(!shares_mounts(u32::MAX));
}
