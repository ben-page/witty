//! Night Owl, by Sarah Drasner (<https://github.com/sdras/night-owl-vscode-theme>, MIT).

use super::{Bundled, rgb};

pub(super) const NIGHT_OWL: Bundled = Bundled {
    name: "night-owl",
    label: "Night Owl",
    foreground: rgb(0xd6deeb),
    background: rgb(0x011627),
    cursor: rgb(0x80a4c2),
    selection: rgb(0x1d3b53),
    palette: [
        rgb(0x011627),
        rgb(0xef5350),
        rgb(0x22da6e),
        rgb(0xc5e478),
        rgb(0x82aaff),
        rgb(0xc792ea),
        rgb(0x21c7a8),
        rgb(0xffffff),
        rgb(0x575656),
        rgb(0xef5350),
        rgb(0x22da6e),
        rgb(0xffeb95),
        rgb(0x82aaff),
        rgb(0xc792ea),
        rgb(0x7fdbca),
        rgb(0xffffff),
    ],
};
