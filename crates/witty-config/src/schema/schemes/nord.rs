//! Nord, by Sven Greb (<https://github.com/nordtheme/alacritty>, MIT).

use super::{Bundled, rgb};

pub(super) const NORD: Bundled = Bundled {
    name: "nord",
    label: "Nord",
    foreground: rgb(0xd8dee9),
    background: rgb(0x2e3440),
    cursor: rgb(0xd8dee9),
    selection: rgb(0x4c566a),
    palette: [
        rgb(0x3b4252),
        rgb(0xbf616a),
        rgb(0xa3be8c),
        rgb(0xebcb8b),
        rgb(0x81a1c1),
        rgb(0xb48ead),
        rgb(0x88c0d0),
        rgb(0xe5e9f0),
        rgb(0x4c566a),
        rgb(0xbf616a),
        rgb(0xa3be8c),
        rgb(0xebcb8b),
        rgb(0x81a1c1),
        rgb(0xb48ead),
        rgb(0x8fbcbb),
        rgb(0xeceff4),
    ],
};
