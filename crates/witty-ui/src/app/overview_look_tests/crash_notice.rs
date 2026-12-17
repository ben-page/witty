//! The row that says crash protection is off shows its two lines inside its
//! rect.

use egui::Rect;
use witty_protocol::CrashProtectionOffView;

use super::super::overview_tests::{with_overview, witty_view};
use super::super::test_support::{AREA, FrameIn, text, window};
use super::{row_rect_in, styled};

/// Draws the Overview with crash protection `off` in a window of `screen`, in
/// the chrome's fonts, and returns whether each of the notice's two lines is
/// elided. Panics unless both are drawn inside the notice's row.
fn crash_notice_elided(off: CrashProtectionOffView, screen: Rect) -> [bool; 2] {
    let mut app = styled(with_overview());
    // The lines' widths are those of the font a window has.
    crate::chrome::install_fonts(&app.ctx);
    let mut view = witty_view(&app);
    view.crash_protection_off = Some(off);
    app.overview_view(view);
    app.frame(FrameIn::idle().screen(screen).after(0.1));
    let out = app.frame(FrameIn::idle().screen(screen).after(0.1));
    let row = row_rect_in(&app, screen, 0);
    off.lines().map(|line| {
        let (galley, at) = text(&out, line);
        assert!(row.contains_rect(at), "{line:?} at {at:?} in {row:?}");
        galley.elided
    })
}

#[test]
fn the_crash_notice_shows_both_lines() {
    for off in [
        CrashProtectionOffView::KeeperLost,
        CrashProtectionOffView::NoKeeper,
    ] {
        assert_eq!(crash_notice_elided(off, AREA), [false, false], "{off:?}");
    }
}

#[test]
fn a_narrow_list_cuts_the_crash_notice_inside_its_row() {
    for off in [
        CrashProtectionOffView::KeeperLost,
        CrashProtectionOffView::NoKeeper,
    ] {
        let [first, _] = crash_notice_elided(off, window(400.0, 800.0));
        assert!(first, "{off:?}: the first line is too long for the list");
    }
}
