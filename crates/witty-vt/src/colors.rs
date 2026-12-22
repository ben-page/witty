//! Host colors, shared by both screens.

/// Base colors and appearance supplied by the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalColors {
    /// Default text.
    pub foreground: [u8; 3],
    /// Default background.
    pub background: [u8; 3],
    /// Cursor.
    pub cursor: [u8; 3],
    /// Selection background.
    pub selection: [u8; 3],
    /// ANSI colors in numerical order.
    pub palette: [[u8; 3]; 16],
    /// Whether the configured appearance is light.
    pub light: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Colors {
    pub(crate) overrides: ColorOverrides,
    pub(crate) base: Option<TerminalColors>,
}

impl Colors {
    pub(crate) fn report(&self) -> &'static [u8] {
        if self.base.is_some_and(|b| b.light) {
            b"\x1b[?997;2n"
        } else {
            b"\x1b[?997;1n"
        }
    }
}

/// Terminal-wide OSC overrides. A palette has at most 256 entries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ColorOverrides {
    /// OSC 10–12 in order. A reset slot follows the host's current setting.
    pub dynamic: [Option<[u8; 3]>; 3],
    /// Overridden indexed colors.
    pub indexed: std::collections::BTreeMap<u8, [u8; 3]>,
}

impl ColorOverrides {
    pub(crate) fn write(&self, out: &mut Vec<u8>) {
        use std::io::Write as _;
        for (&i, [r, g, b]) in &self.indexed {
            let _ = write!(out, "\x1b]4;{i};#{r:02x}{g:02x}{b:02x}\x1b\\");
        }
        for (code, color) in (10..=12).zip(self.dynamic) {
            if let Some([r, g, b]) = color {
                let _ = write!(out, "\x1b]{code};#{r:02x}{g:02x}{b:02x}\x1b\\");
            }
        }
    }
}

impl Colors {
    pub(crate) fn dynamic(&self, slot: usize) -> [u8; 3] {
        self.overrides.dynamic[slot].unwrap_or_else(|| {
            if let Some(base) = self.base {
                [base.foreground, base.background, base.cursor][slot]
            } else {
                [[229; 3], [0; 3], [229; 3]][slot]
            }
        })
    }

    pub(crate) fn indexed(&self, index: u8) -> [u8; 3] {
        if let Some(&color) = self.overrides.indexed.get(&index) {
            return color;
        }
        match index {
            0..=15 => self.base.map_or_else(
                || ANSI[usize::from(index)],
                |base| base.palette[usize::from(index)],
            ),
            16..=231 => {
                let n = index - 16;
                [n / 36, n / 6 % 6, n % 6].map(|i| if i == 0 { 0 } else { 55 + 40 * i })
            }
            _ => [8 + (index - 232) * 10; 3],
        }
    }
}

// xterm defaults for embedders that have not supplied a palette.
const ANSI: [[u8; 3]; 16] = [
    [0, 0, 0],
    [205, 0, 0],
    [0, 205, 0],
    [205, 205, 0],
    [0, 0, 238],
    [205, 0, 205],
    [0, 205, 205],
    [229, 229, 229],
    [127, 127, 127],
    [255, 0, 0],
    [0, 255, 0],
    [255, 255, 0],
    [92, 92, 255],
    [255, 0, 255],
    [0, 255, 255],
    [255, 255, 255],
];
