//! Everforest, medium contrast, by sainnhe (<https://github.com/sainnhe/everforest>, MIT). It repeats its eight
//! colours as the bright ones.

use super::{Bundled, rgb};

pub(super) const EVERFOREST_DARK: Bundled = Bundled {
    name: "everforest-dark",
    label: "Everforest Dark",
    foreground: rgb(0xd3c6aa),
    background: rgb(0x2d353b),
    cursor: rgb(0xd3c6aa),
    selection: rgb(0x543a48),
    palette: [
        rgb(0x475258),
        rgb(0xe67e80),
        rgb(0xa7c080),
        rgb(0xdbbc7f),
        rgb(0x7fbbb3),
        rgb(0xd699b6),
        rgb(0x83c092),
        rgb(0xd3c6aa),
        rgb(0x475258),
        rgb(0xe67e80),
        rgb(0xa7c080),
        rgb(0xdbbc7f),
        rgb(0x7fbbb3),
        rgb(0xd699b6),
        rgb(0x83c092),
        rgb(0xd3c6aa),
    ],
};

pub(super) const EVERFOREST_LIGHT: Bundled = Bundled {
    name: "everforest-light",
    label: "Everforest Light",
    foreground: rgb(0x5c6a72),
    background: rgb(0xfdf6e3),
    cursor: rgb(0x5c6a72),
    selection: rgb(0xeaedc8),
    palette: [
        rgb(0x5c6a72),
        rgb(0xf85552),
        rgb(0x8da101),
        rgb(0xdfa000),
        rgb(0x3a94c5),
        rgb(0xdf69ba),
        rgb(0x35a77c),
        rgb(0xe6e2cc),
        rgb(0x5c6a72),
        rgb(0xf85552),
        rgb(0x8da101),
        rgb(0xdfa000),
        rgb(0x3a94c5),
        rgb(0xdf69ba),
        rgb(0x35a77c),
        rgb(0xe6e2cc),
    ],
};
