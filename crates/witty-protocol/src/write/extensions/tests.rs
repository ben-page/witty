//! Stable command bytes and invalid selection boundaries.

use super::*;
use crate::review::PathKey;
use witty_core::git::Failure;

struct Empty;
impl Selections for Empty {
    fn oid(&self, _: &Oid) -> Result<String, Failure> {
        Err(Failure::Invalid)
    }
    fn path(&self, _: PathKey) -> Result<Vec<u8>, Failure> {
        Err(Failure::Invalid)
    }
}

fn pinned<T>(value: &T, expected: &[u8])
where
    T: Serialize + for<'a> Deserialize<'a> + PartialEq + std::fmt::Debug,
{
    assert_eq!(postcard::to_stdvec(value).unwrap(), expected);
    assert_eq!(&postcard::from_bytes::<T>(expected).unwrap(), value);
}

#[test]
fn commands_are_bounded_and_stable() {
    let name = || Name::cut("a");
    let path = || Path::cut("p");
    pinned(&Request::Parent, &[0]);
    pinned(&Request::Submodule(4, Module::Init), &[1, 4, 0]);
    pinned(&Module::Update, &[1]);
    pinned(&Module::Sync, &[2]);
    pinned(&Request::Commit(Oid::cut("a")), &[2, 1, b'a']);
    pinned(&Request::Tag(1), &[3, 1]);
    pinned(&Request::Track(path()), &[4, 1, b'p']);
    pinned(&Request::Lfs(name(), Lfs::Fetch), &[5, 1, b'a', 0]);
    pinned(&Lfs::Pull, &[1]);
    pinned(&Lfs::Locks, &[2]);
    pinned(&Lfs::Lock(path()), &[3, 1, b'p']);
    pinned(&Lfs::Unlock(path()), &[4, 1, b'p']);
    pinned(&Request::InitFlow, &[6]);
    pinned(&Request::Start(Flow::Feature, name()), &[7, 0, 1, b'a']);
    pinned(&Request::Finish(Flow::Release, name()), &[8, 1, 1, b'a']);
    pinned(&Flow::Hotfix, &[2]);
    pinned(
        &Details::Parent(WirePath::new("/p")),
        &[0, 1, 2, b'/', b'p'],
    );
    pinned(
        &Details::Signature {
            at: Oid::cut("a"),
            status: WireText::cut("b"),
        },
        &[1, 1, b'a', 1, b'b'],
    );
    let bytes = postcard::to_stdvec(&(4u8, "a".repeat(MAX_PATH + 1))).unwrap();
    assert!(postcard::from_bytes::<Request>(&bytes).is_err());
}

#[test]
fn reject_unpublished_rows_commits_and_bad_arguments() {
    for req in [
        Request::Submodule(2, Module::Init),
        Request::Commit(Oid::cut("1".repeat(40))),
        Request::Tag(0),
        Request::Track(Path::cut("../outside")),
        Request::Start(Flow::Hotfix, Name::cut("-option")),
        Request::Lfs(Name::cut("origin"), Lfs::Lock(Path::cut(".git/config"))),
    ] {
        assert!(req.resolve(&Basis::default(), &Empty).is_err());
    }
    assert!(!format!("{:?}", Request::Track(Path::cut("private"))).contains("private"));
}
