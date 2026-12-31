//! GitHub, from github-nvim-theme by projekt0n (<https://github.com/projekt0n/github-nvim-theme>, MIT), which
//! takes the colours from GitHub's Primer.

use super::{Bundled, rgb};

pub(super) const GITHUB_DARK: Bundled = Bundled {
    name: "github-dark",
    label: "GitHub Dark",
    foreground: rgb(0xe6edf3),
    background: rgb(0x0d1117),
    cursor: rgb(0x2f81f7),
    selection: rgb(0x142744),
    palette: [
        rgb(0x484f58),
        rgb(0xff7b72),
        rgb(0x3fb950),
        rgb(0xd29922),
        rgb(0x58a6ff),
        rgb(0xbc8cff),
        rgb(0x39c5cf),
        rgb(0xb1bac4),
        rgb(0x6e7681),
        rgb(0xffa198),
        rgb(0x56d364),
        rgb(0xe3b341),
        rgb(0x79c0ff),
        rgb(0xd2a8ff),
        rgb(0x56d4dd),
        rgb(0xffffff),
    ],
};

pub(super) const GITHUB_LIGHT: Bundled = Bundled {
    name: "github-light",
    label: "GitHub Light",
    foreground: rgb(0x1f2328),
    background: rgb(0xffffff),
    cursor: rgb(0x0969da),
    selection: rgb(0xcee1f8),
    palette: [
        rgb(0x24292f),
        rgb(0xcf222e),
        rgb(0x116329),
        rgb(0x4d2d00),
        rgb(0x0969da),
        rgb(0x8250df),
        rgb(0x1b7c83),
        rgb(0x6e7781),
        rgb(0x57606a),
        rgb(0xa40e26),
        rgb(0x1a7f37),
        rgb(0x633c01),
        rgb(0x218bff),
        rgb(0xa475f9),
        rgb(0x3192aa),
        rgb(0x8c959f),
    ],
};
