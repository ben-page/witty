//! The title bar where the compositor draws none, as GNOME's on Wayland: winit draws it, and this
//! supplies its colours and a picture of the window's title.
//!
//! The picture is laid out with the chrome's own fonts, so the title reads as the menu bar below it
//! does, and a character Inter lacks comes from the system's fonts as anywhere else in the chrome
//! (ADR-0041). Nothing here or in winit's title bar starts a process or reads a desktop setting.
//!
//! Elsewhere winit draws no title bar ([`winit::window::Window::title_bar_scale`] is `None`) and
//! [`TitleBarUi::update`] does nothing more.

use egui::{Color32, Context, FontId};
use winit::window::{TitleBar, TitleBarColors, TitleBarText, Window};

use crate::chrome::{self, ChromeColors};
use crate::galley_cache::{AtlasState, atlas_was_reset};
use crate::window_title::window_title;

/// The greatest size of the title's text, in points: the title bar's height does not follow the
/// interface's size.
const MAX_SIZE: f32 = 20.0;
/// How opaque the title is while the window has no focus.
const UNFOCUSED_TITLE: f32 = 0.6;

/// What the title bar shows was made from this.
struct Shown {
    /// The shown workspace's name.
    name: Option<String>,
    colors: ChromeColors,
    scale: u32,
    size: f32,
    /// Fonts that came since can have a character that was drawn as a box.
    atlas: AtlasState,
}

/// Keeps the title bar winit draws to the window's title and colours.
#[derive(Default)]
pub(crate) struct TitleBarUi {
    shown: Option<Shown>,
}

impl TitleBarUi {
    /// Once a frame, and as the window opens: gives `window` its title bar for the workspace named
    /// `name` if something changed. Call it after the pass's fonts are installed.
    pub(crate) fn update(
        &mut self,
        ctx: &Context,
        window: &Window,
        name: Option<&str>,
        colors: &ChromeColors,
    ) {
        let Some(scale) = window.title_bar_scale() else {
            self.shown = None;
            return;
        };
        if let Some(title_bar) = self.changed(ctx, scale, name, colors) {
            window.set_title_bar(title_bar);
        }
    }

    /// The title bar to show at `scale`, or `None` when it shows already.
    fn changed(
        &mut self,
        ctx: &Context,
        scale: u32,
        name: Option<&str>,
        colors: &ChromeColors,
    ) -> Option<TitleBar> {
        let atlas = AtlasState::of(ctx);
        let text = egui::TextStyle::Button.resolve(&ctx.global_style()).size;
        let size = (text * ctx.zoom_factor()).min(MAX_SIZE);
        if let Some(s) = &self.shown
            && s.name.as_deref() == name
            && s.colors == *colors
            && (s.scale, s.size.to_bits()) == (scale, size.to_bits())
            && !atlas_was_reset(Some(&s.atlas), &atlas)
        {
            return None;
        }
        let text = picture(ctx, window_title(name), colors.strong, size, scale);
        // Taken again: laying the title out can have brought fonts in.
        let atlas = AtlasState::of(ctx);
        self.shown = Some(Shown {
            name: name.map(str::to_owned),
            colors: *colors,
            scale,
            size,
            atlas,
        });
        Some(look(colors, text))
    }
}

/// The title bar in the chrome's `colors`: the menu bar's fill, so the two read as one.
fn look(colors: &ChromeColors, text: TitleBarText) -> TitleBar {
    let rgb = |c: Color32| [c.r(), c.g(), c.b()];
    let active = TitleBarColors {
        background: rgb(colors.menu_bar),
        edge: rgb(colors.divider),
        button: rgb(colors.button),
        button_hover: rgb(colors.button_hover),
        icon: rgb(colors.text),
        text_opacity: 1.0,
    };
    let inactive = TitleBarColors {
        icon: rgb(colors.dim),
        text_opacity: UNFOCUSED_TITLE,
        ..active
    };
    TitleBar {
        active,
        inactive,
        text: Some(text),
    }
}

/// `title` in one line of `size` points in `ink`, `scale` pixels to a point.
fn picture(ctx: &Context, title: String, ink: Color32, size: f32, scale: u32) -> TitleBarText {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a window's scale is a small number"
    )]
    let size = size * scale as f32;
    // Points of the pass's own scale that come out at `size` pixels.
    let ppp = ctx.pixels_per_point();
    let font: FontId = chrome::medium(size / ppp);
    let (galley, atlas) = ctx.fonts_mut(|f| {
        let galley = f.layout_no_wrap(title, font, Color32::WHITE);
        (galley, f.image())
    });
    let mut canvas = Picture::new(galley.size() * ppp);
    for row in &galley.rows {
        for glyph in &row.glyphs {
            let uv = glyph.uv_rect;
            let at = ((row.pos + glyph.pos.to_vec2() + uv.offset) * ppp).round();
            let tint = if glyph.is_color { Color32::WHITE } else { ink };
            canvas.draw(&atlas, uv.min, uv.max, at, tint);
        }
    }
    TitleBarText {
        width: canvas.width,
        height: canvas.height,
        scale,
        pixels: canvas.pixels.into(),
    }
}

/// A transparent picture, its pixels red, green, blue and alpha, premultiplied.
struct Picture {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Picture {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the cast saturates, and a title's size is far below the bound"
    )]
    fn new(size: egui::Vec2) -> Self {
        let (width, height) = (size.x.ceil() as u32, size.y.ceil() as u32);
        let pixels = vec![0; width as usize * height as usize * 4];
        Self {
            width,
            height,
            pixels,
        }
    }

    /// Draws the glyph `min..max` of `atlas` at `at`, tinted; what falls outside is left out.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a glyph's place in the title"
    )]
    fn draw(
        &mut self,
        atlas: &egui::ColorImage,
        min: [u16; 2],
        max: [u16; 2],
        at: egui::Pos2,
        tint: Color32,
    ) {
        for v in min[1]..max[1] {
            for u in min[0]..max[0] {
                let x = at.x as i64 + i64::from(u - min[0]);
                let y = at.y as i64 + i64::from(v - min[1]);
                let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
                    continue;
                };
                if x >= self.width || y >= self.height {
                    continue;
                }
                let ink = atlas[(usize::from(u), usize::from(v))] * tint;
                let i = (y as usize * self.width as usize + x as usize) * 4;
                let under = Color32::from_rgba_premultiplied(
                    self.pixels[i],
                    self.pixels[i + 1],
                    self.pixels[i + 2],
                    self.pixels[i + 3],
                );
                self.pixels[i..i + 4].copy_from_slice(&under.blend(ink).to_array());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use witty_config::ColorScheme;

    fn colors() -> ChromeColors {
        chrome::chrome_colors(&ColorScheme::default())
    }

    fn context() -> Context {
        let mut ui = crate::test_frame::HeadlessUi::new(egui::vec2(600.0, 400.0));
        ui.frame(Vec::new(), |_| {});
        ui.ctx
    }

    fn inked(text: &TitleBarText) -> usize {
        text.pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 0)
            .count()
    }

    #[test]
    fn the_title_is_drawn_in_the_chromes_ink() {
        let ctx = context();
        let ink = Color32::from_rgb(200, 30, 60);
        let text = picture(&ctx, "api | Witty".to_owned(), ink, 14.0, 1);
        assert_eq!(
            text.pixels.len(),
            text.width as usize * text.height as usize * 4
        );
        assert!(inked(&text) > 50, "{} pixels", inked(&text));
        // The bar between the names is solid somewhere.
        let solid = text
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| *p == ink.to_array());
        assert!(solid, "no pixel in the ink");
    }

    #[test]
    fn a_picture_at_twice_the_scale_is_twice_the_size() {
        let ctx = context();
        let one = picture(&ctx, "api | Witty".to_owned(), Color32::WHITE, 14.0, 1);
        let two = picture(&ctx, "api | Witty".to_owned(), Color32::WHITE, 14.0, 2);
        assert!(
            two.width.abs_diff(one.width * 2) <= 4,
            "{} {}",
            one.width,
            two.width
        );
        assert!(two.height.abs_diff(one.height * 2) <= 2);
    }

    #[test]
    fn the_title_bar_changes_only_with_what_it_shows() {
        let ctx = context();
        let mut ui = TitleBarUi::default();
        let dark = colors();
        let mut light = dark;
        light.menu_bar = Color32::WHITE;
        let mut shows = |name, scale, colors: &ChromeColors| {
            ui.changed(&ctx, scale, name, colors)
                .map(|bar| bar.active.background)
        };
        let fill = |c: Color32| Some([c.r(), c.g(), c.b()]);
        assert_eq!(shows(None, 1, &dark), fill(dark.menu_bar), "opens");
        assert_eq!(shows(None, 1, &dark), None, "unchanged");
        assert!(shows(Some("api"), 1, &dark).is_some(), "named");
        assert_eq!(shows(Some("api"), 1, &dark), None, "unchanged");
        assert!(shows(Some("web"), 1, &dark).is_some(), "renamed");
        assert_eq!(shows(Some("web"), 1, &light), fill(Color32::WHITE), "light");
        assert!(shows(Some("web"), 2, &light).is_some(), "another scale");
        assert_eq!(shows(Some("web"), 2, &light), None, "unchanged");
    }
}
