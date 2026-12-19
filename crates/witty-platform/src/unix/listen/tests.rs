use super::bind_or_replace_stale;
use crate::PlatformError;
use std::io::ErrorKind;
use std::path::Path;

fn check_error(error: PlatformError, expected: &Path, stage: &str, kind: ErrorKind) {
    let PlatformError::Io {
        context,
        path,
        source,
    } = error
    else {
        panic!("unexpected error {error}");
    };
    assert_eq!(path, expected);
    assert_eq!(context, stage);
    assert_eq!(source.kind(), kind);
}

#[test]
fn unrelated_bind_error_does_not_probe() {
    let dir = tempfile::tempdir().unwrap();
    let path = &dir.path().join("socket");
    let result = bind_or_replace_stale(
        path,
        |_| Err::<(), _>(ErrorKind::PermissionDenied.into()),
        |_| -> std::io::Result<()> { panic!("unexpected probe") },
    );
    check_error(
        result.unwrap_err(),
        path,
        "bind",
        ErrorKind::PermissionDenied,
    );
}

#[test]
fn an_inconclusive_probe_leaves_the_path_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("socket");
    std::fs::write(&path, b"keep").unwrap();
    for kind in [ErrorKind::PermissionDenied, ErrorKind::TimedOut] {
        let result = bind_or_replace_stale(
            &path,
            |_| Err::<(), _>(ErrorKind::AddrInUse.into()),
            |_| Err::<(), _>(kind.into()),
        );
        check_error(result.unwrap_err(), &path, "probe", kind);
        assert_eq!(std::fs::read(&path).unwrap(), b"keep");
    }
}

#[test]
fn a_missing_path_at_removal_fails_without_rebinding() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("socket");
    let mut binds = 0;
    let result = bind_or_replace_stale(
        &path,
        |_| {
            binds += 1;
            Err::<(), _>(ErrorKind::AddrInUse.into())
        },
        |_| Err::<(), _>(ErrorKind::NotFound.into()),
    );
    assert_eq!(binds, 1);
    check_error(
        result.unwrap_err(),
        &path,
        "remove stale",
        ErrorKind::NotFound,
    );
}

#[test]
fn a_second_collision_after_removal_is_a_bind_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("socket");
    for kind in [ErrorKind::ConnectionRefused, ErrorKind::NotFound] {
        std::fs::write(&path, b"stale").unwrap();
        let mut binds = 0;
        let result = bind_or_replace_stale(
            &path,
            |target| {
                binds += 1;
                assert!(binds <= 2);
                assert_eq!(target, path);
                assert_eq!(target.exists(), binds == 1);
                Err::<(), _>(ErrorKind::AddrInUse.into())
            },
            |target| {
                assert_eq!(target, path);
                assert!(target.exists());
                Err::<(), _>(kind.into())
            },
        );
        assert_eq!(binds, 2);
        check_error(result.unwrap_err(), &path, "bind", ErrorKind::AddrInUse);
    }
}
