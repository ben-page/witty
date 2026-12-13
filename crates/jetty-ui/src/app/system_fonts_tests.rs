//! The system fonts in a window (#471): the window gives egui the system font provider once
//! it is ready, and eframe installs none of its own.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{FallbackRequest, FontInsert};

use super::ClientApp;
use super::test_support::term;
use crate::system_fonts::SystemFonts;
use crate::test_events::text;

#[test]
fn eframe_installs_no_system_font_provider_of_its_own() {
    // The window installs its own, guarded one (`SystemFonts`).
    let gpu = crate::gpu::GpuPower::resolve(None, jetty_config::PowerPreference::Low);
    assert!(!super::native_options(false, gpu).system_font_fallback);
}

#[test]
fn a_window_draws_with_the_system_fonts_once_they_are_ready() {
    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = Arc::clone(&asked);
    let provider = move |r: &FallbackRequest<'_>| -> Option<FontInsert> {
        seen.lock()
            .expect("not poisoned")
            .push(r.cluster.to_owned());
        None
    };
    let mut app = ClientApp::keyboard_on_1();
    app.system_fonts = SystemFonts::start_with(move || provider);
    app.open_search(term(1));
    // The search bar shows a character the chrome's fonts lack.
    app.frame(vec![text("中")]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !asked
        .lock()
        .expect("not poisoned")
        .iter()
        .any(|c| c == "中")
    {
        assert!(
            Instant::now() < deadline,
            "the provider was never asked for 中"
        );
        std::thread::sleep(Duration::from_millis(2));
        app.frame(Vec::new());
    }
    assert!(!app.system_fonts.pending(), "installed");
}
