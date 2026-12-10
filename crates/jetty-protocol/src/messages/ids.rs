//! Wire ids mirroring the `jetty-core` ids.

use serde::{Deserialize, Serialize};

macro_rules! wire_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
        #[non_exhaustive]
        pub struct $name(pub u64);

        impl From<jetty_core::$name> for $name {
            fn from(id: jetty_core::$name) -> Self {
                Self(id.get())
            }
        }

        impl From<$name> for jetty_core::$name {
            fn from(id: $name) -> Self {
                Self::from(id.0)
            }
        }

        impl From<u64> for $name {
            fn from(raw: u64) -> Self {
                Self(raw)
            }
        }
    };
}

wire_id!(
    /// Wire form of a window id.
    WindowId
);
wire_id!(
    /// Wire form of a workspace id.
    WorkspaceId
);
wire_id!(
    /// Wire form of a tab id.
    TabId
);
wire_id!(
    /// Wire form of a terminal id.
    TerminalId
);
wire_id!(
    /// Wire form of a session id.
    SessionId
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SplitDir;

    #[test]
    fn ids_convert_both_ways() {
        let core = jetty_core::TerminalId::from(42);
        let wire = TerminalId::from(core);
        assert_eq!(wire, TerminalId(42));
        assert_eq!(jetty_core::TerminalId::from(wire), core);
        assert_eq!(
            jetty_core::SplitDir::from(SplitDir::from(jetty_core::SplitDir::Down)),
            jetty_core::SplitDir::Down
        );
    }
}
