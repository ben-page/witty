//! One Dark, by Joshua Dick after Atom's (<https://github.com/joshdick/onedark.vim>, MIT). The selection is its
//! lighter grey: its own is made for dark text on it.

use super::{Bundled, rgb};

pub(super) const ONE_DARK: Bundled = Bundled {
    name: "one-dark",
    label: "One Dark",
    foreground: rgb(0xabb2bf),
    background: rgb(0x282c34),
    cursor: rgb(0x5c6370),
    selection: rgb(0x3e4452),
    palette: [
        rgb(0x2c323c),
        rgb(0xe06c75),
        rgb(0x98c379),
        rgb(0xe5c07b),
        rgb(0x61afef),
        rgb(0xc678dd),
        rgb(0x56b6c2),
        rgb(0x5c6370),
        rgb(0x3e4452),
        rgb(0xe06c75),
        rgb(0x98c379),
        rgb(0xe5c07b),
        rgb(0x61afef),
        rgb(0xc678dd),
        rgb(0x56b6c2),
        rgb(0xabb2bf),
    ],
};
