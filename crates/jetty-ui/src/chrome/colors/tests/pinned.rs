//! The bundled schemes' chrome colours, pinned: any change to a colour, or a
//! new field, shows in the snapshot.

use std::fmt::Write as _;

use super::*;

/// A value's `Debug` output as lines `field #rrggbb`, with `aa` after
/// the six digits where the colour is not opaque. A nested struct's fields are
/// named `outer.inner`. A field is read from the `Debug` output, so a new one
/// appears by itself.
fn lines(c: &impl std::fmt::Debug) -> Vec<String> {
    let mut path: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for line in format!("{c:#?}").lines().skip(1) {
        let line = line.trim();
        if line.starts_with('}') {
            path.pop();
            continue;
        }
        let Some((name, value)) = line.split_once(": ") else {
            continue;
        };
        let value = value.trim_end_matches(',');
        if value.ends_with('{') {
            path.push(name.to_owned());
        } else {
            let dotted = path
                .iter()
                .map(String::as_str)
                .chain([name])
                .collect::<Vec<_>>()
                .join(".");
            out.push(format!("{dotted} {}", value_text(value)));
        }
    }
    out
}

/// `Color32`'s `Debug` text, which is hex with underscores (`#2C_2C_2E_FF`),
/// as `#2c2c2e`; a colour with alpha shows it (`#00000080`). Any other value
/// as it is.
fn value_text(value: &str) -> String {
    let Some(hex) = value.strip_prefix('#') else {
        return value.to_owned();
    };
    let digits = hex.replace('_', "").to_lowercase();
    match digits.strip_suffix("ff") {
        Some(opaque) if digits.len() == 8 => format!("#{opaque}"),
        _ => format!("#{digits}"),
    }
}

#[test]
fn the_bundled_schemes_colours_are_pinned() {
    let mut out = String::new();
    for name in SCHEME_NAMES {
        let c = chrome_colors(&scheme(name).unwrap());
        for line in lines(&c) {
            writeln!(out, "{name} {line}").unwrap();
        }
    }
    insta::assert_snapshot!(out);
}

#[test]
fn the_pinned_lines_name_a_nested_colour_by_its_path() {
    #[derive(Debug)]
    #[allow(dead_code)] // read through `Debug` only
    struct Inner {
        edge: Color32,
    }
    #[derive(Debug)]
    #[allow(dead_code)]
    struct Outer {
        fill: Color32,
        dark: bool,
        nested: Inner,
        last: Color32,
    }
    let outer = Outer {
        fill: Color32::from_rgb(0x2c, 0x2c, 0x2e),
        dark: true,
        nested: Inner {
            edge: Color32::from_black_alpha(128),
        },
        last: Color32::from_rgb(1, 2, 3),
    };
    assert_eq!(
        lines(&outer),
        [
            "fill #2c2c2e",
            "dark true",
            "nested.edge #00000080",
            "last #010203"
        ]
    );
}
