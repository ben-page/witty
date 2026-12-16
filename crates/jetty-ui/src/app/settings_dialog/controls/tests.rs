//! The settings dialog's use of the segmented control (a choice's value for its
//! index) and the flag boxes, which the keyboard visits left to right in the
//! control column's right-to-left layout.

use jetty_config::{SettingValue, Settings};

use super::{flags_value, segmented};
use crate::chrome::{ChromeColors, chrome_colors};
use crate::test_events::click_at;
use crate::test_frame::Control;

/// Three choices, `(value, display name)`.
const CHOICES: [(&str, &str); 3] = [("a", "Alpha"), ("b", "Beta"), ("c", "Gamma")];

/// The dialog's colours over the default scheme.
fn chrome() -> ChromeColors {
    chrome_colors(&Settings::default().colors)
}

#[test]
fn a_clicked_segment_gives_its_choices_value() {
    let chrome = chrome();
    let off = Some(("c", "Not now"));
    let mut c = Control::new(move |ui| segmented(ui, &CHOICES, "a", off, &chrome));
    for (name, value) in [("Alpha", Some("a")), ("Beta", Some("b")), ("Gamma", None)] {
        let at = c.frame(Vec::new()).0.text_rect(name).center();
        c.frame(vec![egui::Event::PointerMoved(at)]);
        assert_eq!(c.frame(click_at(at)).1, value, "{name}");
    }
    // The value `now` is the one selected.
    let out = c.frame(Vec::new()).0;
    assert_eq!(out.text_color("Alpha"), chrome.accent_text);
    assert_ne!(out.text_color("Beta"), chrome.accent_text);
}

#[test]
fn flags_take_the_focus_left_to_right() {
    let chrome = chrome();
    let mut c = Control::new(move |ui| flags_value(ui, &CHOICES, &[], &chrome));
    let on = |v: &str| Some(SettingValue::List(vec![v.to_owned()]));
    assert_eq!(c.tab_and_space(), on("a"), "the first Tab: the first flag");
    // Space ticked it in the control's caller only: the second flag alone.
    assert_eq!(c.tab_and_space(), on("b"), "the second Tab: the second");
}
