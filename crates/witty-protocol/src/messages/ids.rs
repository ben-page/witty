//! Wire ids mirroring the `witty-core` ids (they convert in [`crate::convert`]).

use serde::{Deserialize, Serialize};

macro_rules! wire_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
        pub struct $name(pub u64);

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
