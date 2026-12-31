//! Monokai, by Wimer Hazenberg, as Visual Studio Code ships it (<https://github.com/microsoft/vscode>, MIT).

use super::{Bundled, rgb};

pub(super) const MONOKAI: Bundled = Bundled {
    name: "monokai",
    label: "Monokai",
    foreground: rgb(0xf8f8f2),
    background: rgb(0x272822),
    cursor: rgb(0xf8f8f0),
    selection: rgb(0x575a5a),
    palette: [
        rgb(0x333333),
        rgb(0xc4265e),
        rgb(0x86b42b),
        rgb(0xb3b42b),
        rgb(0x6a7ec8),
        rgb(0x8c6bc8),
        rgb(0x56adbc),
        rgb(0xe3e3dd),
        rgb(0x666666),
        rgb(0xf92672),
        rgb(0xa6e22e),
        rgb(0xe2e22e),
        rgb(0x819aff),
        rgb(0xae81ff),
        rgb(0x66d9ef),
        rgb(0xf8f8f2),
    ],
};
