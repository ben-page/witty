//! Kanagawa, by Tommaso Laurenzi (<https://github.com/rebelot/kanagawa.nvim>, MIT).

use super::{Bundled, rgb};

pub(super) const KANAGAWA_WAVE: Bundled = Bundled {
    name: "kanagawa-wave",
    label: "Kanagawa Wave",
    foreground: rgb(0xdcd7ba),
    background: rgb(0x1f1f28),
    cursor: rgb(0xc8c093),
    selection: rgb(0x2d4f67),
    palette: [
        rgb(0x16161d),
        rgb(0xc34043),
        rgb(0x76946a),
        rgb(0xc0a36e),
        rgb(0x7e9cd8),
        rgb(0x957fb8),
        rgb(0x6a9589),
        rgb(0xc8c093),
        rgb(0x727169),
        rgb(0xe82424),
        rgb(0x98bb6c),
        rgb(0xe6c384),
        rgb(0x7fb4ca),
        rgb(0x938aa9),
        rgb(0x7aa89f),
        rgb(0xdcd7ba),
    ],
};

pub(super) const KANAGAWA_LOTUS: Bundled = Bundled {
    name: "kanagawa-lotus",
    label: "Kanagawa Lotus",
    foreground: rgb(0x545464),
    background: rgb(0xf2ecbc),
    cursor: rgb(0x43436c),
    selection: rgb(0xc9cbd1),
    palette: [
        rgb(0x1f1f28),
        rgb(0xc84053),
        rgb(0x6f894e),
        rgb(0x77713f),
        rgb(0x4d699b),
        rgb(0xb35b79),
        rgb(0x597b75),
        rgb(0x545464),
        rgb(0x8a8980),
        rgb(0xd7474b),
        rgb(0x6e915f),
        rgb(0x836f4a),
        rgb(0x6693bf),
        rgb(0x624c83),
        rgb(0x5e857a),
        rgb(0x43436c),
    ],
};
