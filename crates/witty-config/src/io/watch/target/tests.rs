//! Following the config file's link on real symlinks through a fake
//! directory watch, and the event filter on built events: no file watch and
//! no wait.

use notify::event::{AccessKind, AccessMode, ModifyKind};

use super::*;

/// A call the target watch made.
#[derive(Debug, PartialEq, Eq)]
enum Call {
    Watch(PathBuf),
    /// A watch that was asked for and refused.
    Refused(PathBuf),
    Unwatch(PathBuf),
}

/// A directory watch that records each call; with `refuse`, every watch
/// fails and is recorded as [`Call::Refused`].
#[derive(Default)]
pub(in crate::io::watch) struct Dirs {
    calls: Vec<Call>,
    refuse: bool,
}

impl DirWatch for Dirs {
    fn watch_dir(&mut self, dir: &Path) -> bool {
        if self.refuse {
            self.calls.push(Call::Refused(dir.to_owned()));
            return false;
        }
        self.calls.push(Call::Watch(dir.to_owned()));
        true
    }

    fn unwatch_dir(&mut self, dir: &Path) {
        self.calls.push(Call::Unwatch(dir.to_owned()));
    }
}

/// `A/config.toml`, the config file, with `B/real.toml` and `C/real.toml`
/// as targets for it.
struct Layout {
    _root: tempfile::TempDir,
    a: PathBuf,
    b: PathBuf,
    c: PathBuf,
    config: PathBuf,
}

fn layout() -> Layout {
    let root = tempfile::tempdir().unwrap();
    let (a, b, c) = (
        root.path().join("A"),
        root.path().join("B"),
        root.path().join("C"),
    );
    for d in [&a, &b, &c] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(b.join("real.toml"), "").unwrap();
    std::fs::write(c.join("real.toml"), "").unwrap();
    let config = a.join("config.toml");
    Layout {
        _root: root,
        a,
        b,
        c,
        config,
    }
}

/// Points the link at `at` to `target`, replacing any link there.
#[cfg(unix)]
fn link(target: &Path, at: &Path) {
    let _ = std::fs::remove_file(at);
    std::os::unix::fs::symlink(target, at).unwrap();
}

fn canon(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap()
}

/// The followed state of one config file: its target watch, the fake
/// directory watch, and the target's name the filter reads.
#[derive(Default)]
struct Follower {
    target: Target,
    dirs: Dirs,
    name: Mutex<Option<OsString>>,
}

impl Follower {
    /// Follows `path`, whose own directory is `own_dir`, and gives the calls
    /// it made (taking them, so the next follow starts empty).
    fn follow(&mut self, path: &Path, own_dir: &Path) -> Vec<Call> {
        self.target
            .follow(&mut self.dirs, path, own_dir, &self.name);
        std::mem::take(&mut self.dirs.calls)
    }

    fn name(&self) -> Option<OsString> {
        self.name.lock().unwrap().clone()
    }
}

#[test]
fn a_plain_file_needs_no_second_watch() {
    let l = layout();
    std::fs::write(&l.config, "").unwrap();
    let mut f = Follower::default();
    assert_eq!(f.follow(&l.config, &l.a), []);
    assert_eq!(f.name(), Some("config.toml".into()));
}

#[cfg(unix)]
#[test]
fn a_link_watches_its_targets_directory() {
    let l = layout();
    link(&l.b.join("real.toml"), &l.config);
    let mut f = Follower::default();
    assert_eq!(f.follow(&l.config, &l.a), [Call::Watch(canon(&l.b))]);
    assert_eq!(f.name(), Some("real.toml".into()));
}

#[cfg(unix)]
#[test]
fn a_retargeted_link_moves_the_watch() {
    let l = layout();
    link(&l.b.join("real.toml"), &l.config);
    let mut f = Follower::default();
    f.follow(&l.config, &l.a);
    link(&l.c.join("real.toml"), &l.config);
    assert_eq!(
        f.follow(&l.config, &l.a),
        [Call::Unwatch(canon(&l.b)), Call::Watch(canon(&l.c))]
    );
}

#[cfg(unix)]
#[test]
fn a_link_into_its_own_directory_drops_the_second_watch() {
    let l = layout();
    link(&l.c.join("real.toml"), &l.config);
    let mut f = Follower::default();
    f.follow(&l.config, &l.a);
    std::fs::write(l.a.join("other.toml"), "").unwrap();
    link(&l.a.join("other.toml"), &l.config);
    assert_eq!(f.follow(&l.config, &l.a), [Call::Unwatch(canon(&l.c))]);
    assert_eq!(f.name(), Some("other.toml".into()));
}

#[cfg(unix)]
#[test]
fn a_dangling_link_drops_the_watch_and_the_name() {
    let l = layout();
    link(&l.b.join("real.toml"), &l.config);
    let mut f = Follower::default();
    f.follow(&l.config, &l.a);
    std::fs::remove_file(l.b.join("real.toml")).unwrap();
    assert_eq!(f.follow(&l.config, &l.a), [Call::Unwatch(canon(&l.b))]);
    assert_eq!(f.name(), None);
}

#[cfg(unix)]
#[test]
fn following_an_unchanged_link_does_nothing() {
    let l = layout();
    link(&l.b.join("real.toml"), &l.config);
    let mut f = Follower::default();
    f.follow(&l.config, &l.a);
    assert_eq!(f.follow(&l.config, &l.a), []);
    assert_eq!(f.name(), Some("real.toml".into()));
}

#[cfg(unix)]
#[test]
fn a_refused_watch_is_retried_on_the_next_follow() {
    let l = layout();
    link(&l.b.join("real.toml"), &l.config);
    let mut f = Follower::default();
    f.dirs.refuse = true;
    assert_eq!(f.follow(&l.config, &l.a), [Call::Refused(canon(&l.b))]);
    assert_eq!(f.target.dir, None, "a refused watch records no dir");
    f.dirs.refuse = false;
    assert_eq!(f.follow(&l.config, &l.a), [Call::Watch(canon(&l.b))]);
}

#[cfg(unix)]
#[test]
fn an_own_dir_reached_through_a_symlinked_directory_is_still_own() {
    // `L` is a link to `B`, and `L/config.toml` a link to `B/real.toml`:
    // the target's directory is the config file's own.
    let l = layout();
    let own = l.a.join("L");
    link(&l.b, &own);
    link(&l.b.join("real.toml"), &l.b.join("config.toml"));
    let mut f = Follower::default();
    assert_eq!(f.follow(&own.join("config.toml"), &own), []);
    assert_eq!(f.name(), Some("real.toml".into()));
}

/// An event of `kind` on `paths`.
fn event(kind: EventKind, paths: &[&Path]) -> notify::Event {
    paths
        .iter()
        .fold(notify::Event::new(kind), |e, p| e.add_path(p.to_path_buf()))
}

#[test]
fn only_the_file_and_its_target_concern_the_watch() {
    let l = layout();
    let modify = EventKind::Modify(ModifyKind::Any);
    let name = OsStr::new("config.toml");
    let real = Some(OsStr::new("real.toml"));
    let on = |kind, path: &Path, target| concerns(&event(kind, &[path]), name, target);

    // Reading the file changes nothing.
    let reading = EventKind::Access(AccessKind::Close(AccessMode::Read));
    assert!(!on(reading, &l.config, None));
    assert!(!on(modify, &l.a.join("other.toml"), None));
    assert!(!on(modify, &l.a.join("config.toml.bak"), None));
    // The settings writer's lock file.
    let lock = crate::io::lock_path(&l.config).unwrap();
    assert!(!on(modify, &lock, None));
    // A symlinked config file: its lock sits in the target's directory.
    #[cfg(unix)]
    {
        link(&l.b.join("real.toml"), &l.config);
        let lock = crate::io::lock_path(&l.config).unwrap();
        assert_eq!(lock, canon(&l.b).join(".real.toml.witty-lock"));
        assert!(!on(modify, &lock, real));
    }
    assert!(!concerns(&event(modify, &[]), name, real));
    // Once the link dangles, its old target is just another file.
    assert!(!on(modify, &l.b.join("real.toml"), None));

    assert!(on(modify, &l.config, None));
    assert!(on(modify, &l.b.join("real.toml"), real));
    let both = event(modify, &[&l.a.join("other.toml"), &l.config]);
    assert!(concerns(&both, name, None));
}
