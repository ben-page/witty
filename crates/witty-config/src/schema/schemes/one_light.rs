//! One Light, from Atom's syntax theme (<https://github.com/atom/one-light-syntax>, MIT). It has no terminal
//! colours: these are its syntax hues by name and its greys.

use super::{Bundled, rgb};

pub(super) const ONE_LIGHT: Bundled = Bundled {
    name: "one-light",
    label: "One Light",
    foreground: rgb(0x383a42),
    background: rgb(0xfafafa),
    cursor: rgb(0x526fff),
    selection: rgb(0xe5e5e6),
    palette: [
        rgb(0x383a42),
        rgb(0xe45649),
        rgb(0x50a14f),
        rgb(0xc18401),
        rgb(0x4078f2),
        rgb(0xa626a4),
        rgb(0x0184bc),
        rgb(0xa0a1a7),
        rgb(0x696c77),
        rgb(0xe45649),
        rgb(0x50a14f),
        rgb(0xc18401),
        rgb(0x4078f2),
        rgb(0xa626a4),
        rgb(0x0184bc),
        rgb(0xfafafa),
    ],
};
