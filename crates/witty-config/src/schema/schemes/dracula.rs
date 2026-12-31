//! Dracula (<https://github.com/dracula/alacritty>, MIT).

use super::{Bundled, rgb};

pub(super) const DRACULA: Bundled = Bundled {
    name: "dracula",
    label: "Dracula",
    foreground: rgb(0xf8f8f2),
    background: rgb(0x282a36),
    cursor: rgb(0xf8f8f2),
    selection: rgb(0x44475a),
    palette: [
        rgb(0x21222c),
        rgb(0xff5555),
        rgb(0x50fa7b),
        rgb(0xf1fa8c),
        rgb(0xbd93f9),
        rgb(0xff79c6),
        rgb(0x8be9fd),
        rgb(0xf8f8f2),
        rgb(0x6272a4),
        rgb(0xff6e6e),
        rgb(0x69ff94),
        rgb(0xffffa5),
        rgb(0xd6acff),
        rgb(0xff92df),
        rgb(0xa4ffff),
        rgb(0xffffff),
    ],
};
