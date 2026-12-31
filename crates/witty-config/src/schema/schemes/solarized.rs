//! Solarized, by Ethan Schoonover (<https://github.com/altercation/solarized>, MIT). Both variants share one
//! palette.

use super::{Bundled, rgb};

pub(super) const SOLARIZED_DARK: Bundled = Bundled {
    name: "solarized-dark",
    label: "Solarized Dark",
    foreground: rgb(0x839496),
    background: rgb(0x002b36),
    cursor: rgb(0x93a1a1),
    selection: rgb(0x073642),
    palette: [
        rgb(0x073642),
        rgb(0xdc322f),
        rgb(0x859900),
        rgb(0xb58900),
        rgb(0x268bd2),
        rgb(0xd33682),
        rgb(0x2aa198),
        rgb(0xeee8d5),
        rgb(0x002b36),
        rgb(0xcb4b16),
        rgb(0x586e75),
        rgb(0x657b83),
        rgb(0x839496),
        rgb(0x6c71c4),
        rgb(0x93a1a1),
        rgb(0xfdf6e3),
    ],
};

pub(super) const SOLARIZED_LIGHT: Bundled = Bundled {
    name: "solarized-light",
    label: "Solarized Light",
    foreground: rgb(0x657b83),
    background: rgb(0xfdf6e3),
    cursor: rgb(0x586e75),
    selection: rgb(0xeee8d5),
    palette: [
        rgb(0x073642),
        rgb(0xdc322f),
        rgb(0x859900),
        rgb(0xb58900),
        rgb(0x268bd2),
        rgb(0xd33682),
        rgb(0x2aa198),
        rgb(0xeee8d5),
        rgb(0x002b36),
        rgb(0xcb4b16),
        rgb(0x586e75),
        rgb(0x657b83),
        rgb(0x839496),
        rgb(0x6c71c4),
        rgb(0x93a1a1),
        rgb(0xfdf6e3),
    ],
};
