//! A Git context menu taller than the window opens at its top.

use egui::{PointerButton, vec2};

use super::popup;
use crate::test_frame::{HeadlessUi, assert_reopens_at_its_top};

#[test]
fn a_long_context_menu_reopens_at_its_top() {
    let c = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
    let mut h = HeadlessUi::new(vec2(600.0, 200.0));
    let opener = ("Row", PointerButton::Secondary);
    assert_reopens_at_its_top(&mut h, opener, "Entry 0", |ui| {
        let row = ui.button("Row");
        popup(&row, &c, |ui| {
            for i in 0..40 {
                let _ = ui.button(format!("Entry {i}"));
            }
        });
    });
}
