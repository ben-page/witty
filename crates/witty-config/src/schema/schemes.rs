//! Named color schemes selectable with `[colors] scheme = "<name>"`.
//!
//! Each of the other projects' schemes is in the child module named after it, whose doc names its
//! source and licence; the licence texts are in `packaging/licenses/schemes/`. The Crisp values are
//! from <https://github.com/ben-page/zellij-theme-crisp> (CC0). `crisp-dark` is the default
//! ([`ColorScheme::default`]); `witty-dark` is Witty's v0 look.

#![expect(
    clippy::unreadable_literal,
    reason = "a colour is written as its six hex digits, as its source writes it"
)]

use crate::schema::settings::{ColorScheme, Rgb};

mod ayu;
mod catppuccin;
mod dracula;
mod everforest;
mod github;
mod gruvbox;
mod kanagawa;
mod monokai;
mod night_owl;
mod nord;
mod one_dark;
mod one_light;
mod rose_pine;
mod solarized;
mod tokyo_night;

/// One scheme as it is bundled.
struct Bundled {
    /// Its name in the settings file.
    name: &'static str,
    /// Its name in the Settings dialog.
    label: &'static str,
    foreground: Rgb,
    background: Rgb,
    cursor: Rgb,
    selection: Rgb,
    palette: [Rgb; 16],
}

/// The colour `0xrrggbb`.
const fn rgb(hex: u32) -> Rgb {
    let [_, r, g, b] = hex.to_be_bytes();
    Rgb(r, g, b)
}

/// Every scheme, in display order: Witty's own, then the others by name.
const ALL: [&Bundled; 33] = [
    &CRISP_DARK,
    &CRISP_LIGHT,
    &WITTY_DARK,
    &ayu::AYU_DARK,
    &ayu::AYU_MIRAGE,
    &ayu::AYU_LIGHT,
    &catppuccin::CATPPUCCIN_LATTE,
    &catppuccin::CATPPUCCIN_FRAPPE,
    &catppuccin::CATPPUCCIN_MACCHIATO,
    &catppuccin::CATPPUCCIN_MOCHA,
    &dracula::DRACULA,
    &everforest::EVERFOREST_DARK,
    &everforest::EVERFOREST_LIGHT,
    &github::GITHUB_DARK,
    &github::GITHUB_LIGHT,
    &gruvbox::GRUVBOX_DARK,
    &gruvbox::GRUVBOX_LIGHT,
    &kanagawa::KANAGAWA_WAVE,
    &kanagawa::KANAGAWA_LOTUS,
    &monokai::MONOKAI,
    &night_owl::NIGHT_OWL,
    &nord::NORD,
    &one_dark::ONE_DARK,
    &one_light::ONE_LIGHT,
    &rose_pine::ROSE_PINE,
    &rose_pine::ROSE_PINE_MOON,
    &rose_pine::ROSE_PINE_DAWN,
    &solarized::SOLARIZED_DARK,
    &solarized::SOLARIZED_LIGHT,
    &tokyo_night::TOKYO_NIGHT,
    &tokyo_night::TOKYO_NIGHT_STORM,
    &tokyo_night::TOKYO_NIGHT_MOON,
    &tokyo_night::TOKYO_NIGHT_DAY,
];

/// Every scheme name [`scheme`] accepts, in display order.
pub const SCHEME_NAMES: &[&str] = &{
    let mut names = [""; ALL.len()];
    let mut i = 0;
    while i < ALL.len() {
        names[i] = ALL[i].name;
        i += 1;
    }
    names
};

/// Every scheme as `(name, label)`, in display order: the Settings dialog's choices.
pub(crate) const SCHEME_CHOICES: &[(&str, &str)] = &{
    let mut choices = [("", ""); ALL.len()];
    let mut i = 0;
    while i < ALL.len() {
        choices[i] = (ALL[i].name, ALL[i].label);
        i += 1;
    }
    choices
};

/// The Crisp dark scheme's sixteen ANSI colors: the default scheme's palette
/// ([`ColorScheme::default`]).
pub(crate) const CRISP_DARK_PALETTE: [Rgb; 16] = CRISP_DARK.palette;

/// Crisp Dark.
const CRISP_DARK: Bundled = Bundled {
    name: "crisp-dark",
    label: "Crisp Dark",
    foreground: rgb(0xdadada),
    background: rgb(0x1b1c1f),
    cursor: rgb(0xdadada),
    selection: rgb(0x213546),
    palette: [
        rgb(0x33353a),
        rgb(0xfe6f63),
        rgb(0x83ca40),
        rgb(0xdab05e),
        rgb(0x44aefe),
        rgb(0xba81e7),
        rgb(0x3dbbca),
        rgb(0xdadada),
        rgb(0x8b8d96),
        rgb(0xfe958a),
        rgb(0xa0da6f),
        rgb(0xeccc8d),
        rgb(0x7dc3fe),
        rgb(0xcda3ef),
        rgb(0x7dd1db),
        rgb(0xf2f1ec),
    ],
};

/// Crisp Light.
const CRISP_LIGHT: Bundled = Bundled {
    name: "crisp-light",
    label: "Crisp Light",
    foreground: rgb(0x1c1e22),
    background: rgb(0xeeeeeb),
    cursor: rgb(0x1c1e22),
    selection: rgb(0xbfd4e7),
    palette: [
        rgb(0x1c1e22),
        rgb(0xac2220),
        rgb(0x1d6717),
        rgb(0x705419),
        rgb(0x1654b7),
        rgb(0x8526bd),
        rgb(0x1b626b),
        rgb(0xc4c3bd),
        rgb(0x4e5157),
        rgb(0xc02826),
        rgb(0x23741c),
        rgb(0x80601d),
        rgb(0x1b5fcd),
        rgb(0x962bd5),
        rgb(0x216e78),
        rgb(0xffffff),
    ],
};

/// Witty Dark.
const WITTY_DARK: Bundled = Bundled {
    name: "witty-dark",
    label: "Witty Dark",
    foreground: rgb(0xd8d8d8),
    background: rgb(0x181818),
    cursor: rgb(0xd8d8d8),
    selection: rgb(0x373b41),
    palette: [
        rgb(0x1d1f21),
        rgb(0xcc6666),
        rgb(0xb5bd68),
        rgb(0xf0c674),
        rgb(0x81a2be),
        rgb(0xb294bb),
        rgb(0x8abeb7),
        rgb(0xc5c8c6),
        rgb(0x666666),
        rgb(0xd54e53),
        rgb(0xb9ca4a),
        rgb(0xe7c547),
        rgb(0x7aa6da),
        rgb(0xc397d8),
        rgb(0x70c0b1),
        rgb(0xeaeaea),
    ],
};

/// Returns the scheme called `name`, or `None` if it is not in [`SCHEME_NAMES`].
#[must_use]
pub fn scheme(name: &str) -> Option<ColorScheme> {
    let s = ALL.iter().find(|s| s.name == name)?;
    Some(ColorScheme {
        name: s.name,
        foreground: s.foreground,
        background: s.background,
        cursor: s.cursor,
        selection: s.selection,
        palette: s.palette,
        ..ColorScheme::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// Many schemes repeat their normal colours as the bright ones, so eight is the least.
    #[test]
    fn every_scheme_is_named_once_and_has_eight_colours_or_more() {
        let names: HashSet<_> = SCHEME_NAMES.iter().collect();
        let labels: HashSet<_> = SCHEME_CHOICES.iter().map(|(_, label)| label).collect();
        assert_eq!((names.len(), labels.len()), (ALL.len(), ALL.len()));
        for name in SCHEME_NAMES {
            let s = scheme(name).unwrap_or_else(|| panic!("{name} missing"));
            assert_eq!(s.name(), *name);
            let distinct: HashSet<_> = s.palette.iter().collect();
            assert!(distinct.len() >= 8, "{name}: {} colours", distinct.len());
            assert_ne!(s.foreground, s.background, "{name} fg == bg");
            assert_ne!(s.selection, s.background, "{name}: the selection shows");
        }
    }

    #[test]
    fn the_others_are_listed_by_label_after_wittys_own() {
        let (own, others) = SCHEME_CHOICES.split_at(3);
        assert!(
            own.iter()
                .all(|(n, _)| n.starts_with("crisp") || n.starts_with("witty"))
        );
        let family = |l: &str| l.split(' ').next().unwrap_or_default().to_lowercase();
        let families: Vec<_> = others.iter().map(|(_, l)| family(l)).collect();
        assert!(families.is_sorted(), "{families:?}");
    }

    /// Parses `#rrggbb` text.
    fn h(text: &str) -> Rgb {
        Rgb::parse(text).unwrap()
    }

    fn pal(text: &str) -> [Rgb; 16] {
        let v: Vec<Rgb> = text.split_whitespace().map(h).collect();
        v.try_into().unwrap()
    }

    // The hex strings below come from the sources the module doc names, not from the tables.
    const SOLARIZED_PAL: &str = "#073642 #dc322f #859900 #b58900 #268bd2 #d33682 #2aa198 #eee8d5 #002b36 #cb4b16 #586e75 #657b83 #839496 #6c71c4 #93a1a1 #fdf6e3";
    const GRUVBOX_PAL: &str = "#282828 #cc241d #98971a #d79921 #458588 #b16286 #689d6a #a89984 #928374 #fb4934 #b8bb26 #fabd2f #83a598 #d3869b #8ec07c #ebdbb2";

    const CRISP_DARK_PAL: &str = "#33353a #fe6f63 #83ca40 #dab05e #44aefe #ba81e7 #3dbbca #dadada #8b8d96 #fe958a #a0da6f #eccc8d #7dc3fe #cda3ef #7dd1db #f2f1ec";
    const CRISP_LIGHT_PAL: &str = "#1c1e22 #ac2220 #1d6717 #705419 #1654b7 #8526bd #1b626b #c4c3bd #4e5157 #c02826 #23741c #80601d #1b5fcd #962bd5 #216e78 #ffffff";

    #[test]
    fn crisp_values_are_pinned() {
        let d = scheme("crisp-dark").unwrap();
        assert_eq!(
            (d.foreground, d.background, d.cursor, d.selection),
            (h("#dadada"), h("#1b1c1f"), h("#dadada"), h("#213546"))
        );
        assert_eq!(d.palette, pal(CRISP_DARK_PAL));
        let l = scheme("crisp-light").unwrap();
        assert_eq!(
            (l.foreground, l.background, l.cursor, l.selection),
            (h("#1c1e22"), h("#eeeeeb"), h("#1c1e22"), h("#bfd4e7"))
        );
        assert_eq!(l.palette, pal(CRISP_LIGHT_PAL));
    }

    #[test]
    fn witty_dark_keeps_its_v0_values() {
        let j = scheme("witty-dark").unwrap();
        assert_eq!((j.foreground, j.background), (h("#d8d8d8"), h("#181818")));
        assert_eq!((j.cursor, j.selection), (h("#d8d8d8"), h("#373b41")));
        assert_eq!(j.palette[0], h("#1d1f21"));
        assert_eq!(j.palette[15], h("#eaeaea"));
    }

    #[test]
    fn pinned_values() {
        let cases = [
            (
                "solarized-dark",
                "#839496",
                "#002b36",
                "#93a1a1",
                "#073642",
                SOLARIZED_PAL,
            ),
            (
                "solarized-light",
                "#657b83",
                "#fdf6e3",
                "#586e75",
                "#eee8d5",
                SOLARIZED_PAL,
            ),
            (
                "gruvbox-dark",
                "#ebdbb2",
                "#282828",
                "#ebdbb2",
                "#504945",
                GRUVBOX_PAL,
            ),
        ];
        for (name, fg, bg, cursor, sel, palette) in cases {
            let s = scheme(name).unwrap();
            assert_eq!(s.foreground, h(fg), "{name} foreground");
            assert_eq!(s.background, h(bg), "{name} background");
            assert_eq!(s.cursor, h(cursor), "{name} cursor");
            assert_eq!(s.selection, h(sel), "{name} selection");
            assert_eq!(s.palette, pal(palette), "{name} palette");
        }
        assert_eq!(scheme("nope"), None);
    }
}
