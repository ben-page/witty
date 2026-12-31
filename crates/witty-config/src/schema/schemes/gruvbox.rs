//! Gruvbox, medium contrast, by Pavel Pertsev (<https://github.com/morhetz/gruvbox>, MIT/X11).

use super::{Bundled, rgb};

pub(super) const GRUVBOX_DARK: Bundled = Bundled {
    name: "gruvbox-dark",
    label: "Gruvbox Dark",
    foreground: rgb(0xebdbb2),
    background: rgb(0x282828),
    cursor: rgb(0xebdbb2),
    selection: rgb(0x504945),
    palette: [
        rgb(0x282828),
        rgb(0xcc241d),
        rgb(0x98971a),
        rgb(0xd79921),
        rgb(0x458588),
        rgb(0xb16286),
        rgb(0x689d6a),
        rgb(0xa89984),
        rgb(0x928374),
        rgb(0xfb4934),
        rgb(0xb8bb26),
        rgb(0xfabd2f),
        rgb(0x83a598),
        rgb(0xd3869b),
        rgb(0x8ec07c),
        rgb(0xebdbb2),
    ],
};

pub(super) const GRUVBOX_LIGHT: Bundled = Bundled {
    name: "gruvbox-light",
    label: "Gruvbox Light",
    foreground: rgb(0x3c3836),
    background: rgb(0xfbf1c7),
    cursor: rgb(0x3c3836),
    selection: rgb(0xd5c4a1),
    palette: [
        rgb(0xfbf1c7),
        rgb(0xcc241d),
        rgb(0x98971a),
        rgb(0xd79921),
        rgb(0x458588),
        rgb(0xb16286),
        rgb(0x689d6a),
        rgb(0x7c6f64),
        rgb(0x928374),
        rgb(0x9d0006),
        rgb(0x79740e),
        rgb(0xb57614),
        rgb(0x076678),
        rgb(0x8f3f71),
        rgb(0x427b58),
        rgb(0x3c3836),
    ],
};
