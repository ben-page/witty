//! The mount table port: where the calling process's filesystems are mounted. The context host's prober uses it to
//! refuse every path on a mount whose call is stuck. The types name no OS; an adapter reads the table.

use crate::PlatformError;

/// The mounts a process sees.
pub trait MountTable: Send + Sync {
    /// The mount points the calling process sees: absolute, UTF-8, with no NUL (a newline is a legal path byte), in
    /// any order, duplicates allowed (stacked mounts). A mount point that is not UTF-8 is left out: every path a
    /// caller holds is a `String`, so none lies under it.
    ///
    /// # Errors
    ///
    /// When the table cannot be read whole; never a partial list, since a missing mount would attribute its paths
    /// to the parent mount.
    ///
    /// May block like a `/proc` read, so a caller that must not stall bounds it. Callable from any thread.
    fn mount_points(&self) -> Result<Vec<String>, PlatformError>;
}

/// A table for a platform with no source: it knows no mount.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoMountTable;

impl MountTable for NoMountTable {
    fn mount_points(&self) -> Result<Vec<String>, PlatformError> {
        Ok(Vec::new())
    }
}

/// The contract suite for [`MountTable`], for the adapters' own tests. Compiled under `cfg(test)` and the
/// `conformance` feature.
#[cfg(any(test, feature = "conformance"))]
pub(crate) mod conformance {
    use super::MountTable;

    /// Checks `table` against the [`MountTable`] contract: on `Ok`, every point starts with `/`, holds no NUL, and
    /// has no trailing `/` except `/` itself. An `Err` passes (the contract allows it).
    ///
    /// # Panics
    ///
    /// When a returned point breaks the contract.
    pub fn mount_table_conformance(table: &dyn MountTable) {
        let Ok(points) = table.mount_points() else {
            return;
        };
        for point in &points {
            assert!(point.starts_with('/'), "{point:?} is not absolute");
            assert!(!point.contains('\0'), "{point:?} holds a NUL");
            assert!(
                point == "/" || !point.ends_with('/'),
                "{point:?} ends in a slash"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conformance::mount_table_conformance;

    #[test]
    fn no_mount_table_passes_conformance() {
        mount_table_conformance(&NoMountTable);
        assert!(NoMountTable.mount_points().is_ok_and(|p| p.is_empty()));
    }

    struct Fake(&'static str);

    impl MountTable for Fake {
        fn mount_points(&self) -> Result<Vec<String>, PlatformError> {
            Ok(vec![self.0.to_owned()])
        }
    }

    #[test]
    #[should_panic(expected = "is not absolute")]
    fn conformance_rejects_a_relative_point() {
        mount_table_conformance(&Fake("rel"));
    }

    #[test]
    #[should_panic(expected = "ends in a slash")]
    fn conformance_rejects_a_trailing_slash() {
        mount_table_conformance(&Fake("/a/"));
    }

    #[test]
    fn conformance_accepts_root_and_a_newline_point() {
        mount_table_conformance(&Fake("/"));
        mount_table_conformance(&Fake("/a\nb"));
    }
}
