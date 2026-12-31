//! Typed identifiers and their generator.

macro_rules! id_type {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(u64);

        impl $name {
            /// The raw value, for adapters (wire, logs) that need a plain integer.
            #[must_use]
            pub fn get(self) -> u64 {
                self.0
            }
        }

        impl From<u64> for $name {
            fn from(raw: u64) -> Self {
                Self(raw)
            }
        }
    };
}

id_type!(
    /// Identifies a window.
    WindowId
);
id_type!(
    /// Identifies a workspace.
    WorkspaceId
);
id_type!(
    /// Identifies a tab.
    TabId
);
id_type!(
    /// Identifies a terminal.
    TerminalId
);
id_type!(
    /// Identifies a session.
    SessionId
);
id_type!(
    /// Identifies a request to tell an agent that messages wait for it. A later one is greater.
    WakeId
);

/// The first id no loaded record may carry: stored ids at or above it are
/// damaged and dropped, so the generator starts below it.
pub const ID_LIMIT: u64 = 1 << 62;

/// Generates ids, starting at 1. One generator is shared by all id types;
/// ids are never reused.
///
/// Invariant: `next` is at most `ID_LIMIT` plus the ids issued since
/// creation, because [`IdGen::starting_after`], [`IdGen::skip_past`] and
/// [`IdGen::leave_room`] clamp to the limit. Issuing 2^62 ids is unreachable,
/// so the increment in [`IdGen::next`] never overflows.
#[derive(Debug)]
pub struct IdGen {
    next: u64,
}

impl IdGen {
    /// Creates a generator whose first id is 1.
    #[must_use]
    pub fn new() -> Self {
        Self { next: 1 }
    }

    /// Creates a generator whose first id is `last + 1`, so ids loaded from
    /// storage (up to `last`) are never reissued. A `last` at or above
    /// `ID_LIMIT` is clamped to just below it.
    #[must_use]
    pub fn starting_after(last: u64) -> Self {
        Self {
            next: last.min(ID_LIMIT - 1) + 1,
        }
    }

    /// Makes sure no id up to `last` is issued from now on: the next is past both it and every id issued
    /// before. A `last` at or above `ID_LIMIT` is clamped to just below it, as in
    /// [`starting_after`](Self::starting_after).
    pub fn skip_past(&mut self, last: u64) {
        self.next = self.next.max(last.min(ID_LIMIT - 1) + 1);
    }

    /// Leaves the next `n` ids unissued: the next one issued is `n` further on, or `ID_LIMIT` where that would be
    /// past it (the same id as before if the generator is there already).
    pub fn leave_room(&mut self, n: u64) {
        self.skip_past(self.passed().saturating_add(n));
    }

    /// The largest id issued or skipped so far; 0 before the first.
    pub(crate) fn passed(&self) -> u64 {
        self.next - 1
    }

    /// Returns the next id as the requested type.
    #[allow(clippy::should_implement_trait)] // not an Iterator: generic over the id type
    pub fn next<T: From<u64>>(&mut self) -> T {
        let id = self.next;
        // Cannot overflow: see the invariant on `IdGen`.
        self.next += 1;
        T::from(id)
    }
}

impl Default for IdGen {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_increasing() {
        let mut g = IdGen::new();
        let a: TerminalId = g.next();
        let b: TerminalId = g.next();
        let c: TerminalId = g.next();
        assert_eq!([a.get(), b.get(), c.get()], [1, 2, 3]);
        assert!(a < b && b < c);
    }

    #[test]
    fn starting_after_skips_loaded_ids() {
        let mut g = IdGen::starting_after(10);
        let s: SessionId = g.next();
        assert_eq!(s.get(), 11);
        assert_eq!(IdGen::starting_after(0).next::<TabId>().get(), 1);
    }

    #[test]
    fn skip_past_never_goes_back() {
        let mut g = IdGen::starting_after(10);
        g.skip_past(40);
        assert_eq!(g.next::<TerminalId>().get(), 41);
        g.skip_past(5);
        assert_eq!(g.next::<TerminalId>().get(), 42, "an id already passed");
        g.skip_past(u64::MAX);
        assert_eq!(g.next::<TerminalId>().get(), ID_LIMIT);
    }

    #[test]
    fn room_left_is_never_issued() {
        let mut g = IdGen::starting_after(10);
        g.leave_room(5);
        assert_eq!(g.next::<TerminalId>().get(), 16, "11 to 15 are left");
        g.leave_room(0);
        assert_eq!(g.next::<TerminalId>().get(), 17);
    }

    #[test]
    fn room_left_near_the_limit_is_clamped() {
        for n in [4, u64::MAX] {
            let mut g = IdGen::starting_after(ID_LIMIT - 3);
            g.leave_room(n);
            assert_eq!(g.next::<TerminalId>().get(), ID_LIMIT, "room {n}");
            g.leave_room(n);
            assert_eq!(g.next::<TerminalId>().get(), ID_LIMIT + 1, "never back");
        }
    }

    #[test]
    fn starting_after_clamps_below_the_limit() {
        for last in [ID_LIMIT, u64::MAX - 1, u64::MAX] {
            let mut g = IdGen::starting_after(last);
            assert_eq!(g.next::<SessionId>().get(), ID_LIMIT);
        }
    }

    #[test]
    fn distinct_id_types_do_not_mix() {
        fn window(id: WindowId) -> u64 {
            id.get()
        }
        fn tab(id: TabId) -> u64 {
            id.get()
        }
        let mut g = IdGen::new();
        let w: WindowId = g.next();
        let t: TabId = g.next();
        assert_ne!(window(w), tab(t));
    }
}
