//! The menu letters' hints, decided (spec "Hints"): which badge each top
//! menu title and each menu entry shows, and [`HintLight`], which lights the
//! bar's letters while a chord modifier is held alone.
//!
//! Pure: it reads egui's input types but draws nothing. The bar and menu
//! mode draw the badges (`bar`, `mode_view`).

use egui::{Event, Key, Modifiers};
use witty_config::MenuHints;

use super::mode::{ChordKeys, MenuBarMode};

/// How long a chord modifier is held alone before the bar's letters light,
/// in seconds: typing Ctrl+C does not flicker them.
pub const HINT_LIGHT_DELAY: f64 = 0.15;

/// What a title or entry shows before its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    /// Nothing, and no room for it.
    None,
    /// Nothing, its room kept: the text does not move when it shows.
    Space,
    /// The letter, faint: an outline and dim text.
    Faint,
    /// The letter, lit: filled, bordered and strong.
    Lit,
}

/// What decides the badges besides where menu mode is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HintFacts {
    /// Witty mode (the menu chords) is on.
    pub witty_mode: bool,
    /// `[menus] hints`.
    pub hints: MenuHints,
    /// A chord modifier has been held alone past the delay ([`HintLight::lit`]).
    pub held: bool,
}

/// The badge of the top menu at `index` with menu mode at `mode`. Menu mode
/// lights the bar, and an open menu its own title; the other titles are
/// faint (lit while held and no menu is open), hidden in place while Witty
/// mode is off (an open menu included), and absent with `hints = "never"`.
#[must_use]
pub fn title_badge(f: HintFacts, mode: &MenuBarMode, index: usize) -> Badge {
    let never = f.hints == MenuHints::Never;
    match mode {
        MenuBarMode::Bar => Badge::Lit,
        MenuBarMode::Open(path) if path.first() == Some(&index) => Badge::Lit,
        _ if never => Badge::None,
        _ if !f.witty_mode => Badge::Space,
        MenuBarMode::Off if f.held => Badge::Lit,
        MenuBarMode::Off | MenuBarMode::Open(_) => Badge::Faint,
    }
}

/// The badge of an entry in a menu opened `by_keyboard` (a chord, the Alt
/// tap, `menu_mode`) or with the mouse. A keyboard-opened menu lights its
/// entries' letters, a disabled one's faint; a mouse-opened one shows them
/// faint, hidden in place while Witty mode is off, absent with
/// `hints = "never"`.
#[must_use]
pub fn entry_badge(f: HintFacts, by_keyboard: bool, enabled: bool) -> Badge {
    match (by_keyboard, enabled) {
        (true, true) => Badge::Lit,
        (false, _) if f.hints == MenuHints::Never => Badge::None,
        (false, _) if !f.witty_mode => Badge::Space,
        (true, false) | (false, _) => Badge::Faint,
    }
}

/// Lights the bar's letters while a chord modifier is held alone: armed
/// when the modifiers change to exactly Ctrl (a chord modifier) or exactly
/// Alt (one), lit [`HINT_LIGHT_DELAY`] later. Any other modifier set puts it
/// out. A key press other than a modifier key, a pointer press or the
/// window's focus lost puts it out; one while Ctrl or Alt is down keeps it
/// out until Ctrl and Alt are released (a modifier report with neither) and
/// pressed again: the letters never come on mid-chord, nor on an Alt+Tab
/// back into the window. With neither down it blocks nothing, so a return
/// to the window needs no modifier report.
#[derive(Clone, Copy, Debug, Default)]
pub struct HintLight {
    /// The modifiers last reported.
    mods: Modifiers,
    /// While armed: when it lights (armed plus [`HINT_LIGHT_DELAY`]).
    lights_at: Option<f64>,
    /// Put out by a press or focus loss while Ctrl or Alt was down: no
    /// arming until both are reported up.
    blocked: bool,
}

impl HintLight {
    /// Feeds one input event at `now` (egui's clock, seconds).
    pub fn feed(&mut self, ev: &Event, now: f64, chords: ChordKeys) {
        match ev {
            Event::ModifiersChanged(m) => {
                if !m.ctrl && !m.alt {
                    self.blocked = false;
                }
                if *m != self.mods {
                    self.mods = *m;
                    self.lights_at = (!self.blocked && lone_chord_modifier(*m, chords))
                        .then_some(now + HINT_LIGHT_DELAY);
                }
            }
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } if !is_modifier_key(*key) => self.put_out(*modifiers),
            Event::PointerButton {
                pressed: true,
                modifiers,
                ..
            } => self.put_out(*modifiers),
            Event::WindowFocused(false) => self.put_out(Modifiers::NONE),
            _ => {}
        }
    }

    /// A press with `held` down, or focus loss: out, and blocked if Ctrl or
    /// Alt is down (in the last report or `held`); with neither, nothing is
    /// blocked.
    fn put_out(&mut self, held: Modifiers) {
        self.lights_at = None;
        self.blocked |= self.mods.ctrl || self.mods.alt || held.ctrl || held.alt;
    }

    /// Whether the letters are lit at `now`.
    #[must_use]
    pub fn lit(&self, now: f64) -> bool {
        self.lights_at.is_some_and(|at| now >= at)
    }

    /// While armed and not yet lit: the seconds from `now` until it lights,
    /// for the window to be drawn again then.
    #[must_use]
    pub fn wake_in(&self, now: f64) -> Option<f64> {
        let left = self.lights_at? - now;
        (left > 0.0).then_some(left)
    }
}

/// Exactly Ctrl with `chords.ctrl`, or exactly Alt with `chords.alt`. egui
/// sets `command` with Ctrl off the Mac; it is ignored.
fn lone_chord_modifier(m: Modifiers, chords: ChordKeys) -> bool {
    if m.shift || m.mac_cmd {
        return false;
    }
    match (m.ctrl, m.alt) {
        (true, false) => chords.ctrl,
        (false, true) => chords.alt && !m.command,
        _ => false,
    }
}

/// A modifier key's own press (egui sends one): it changes the modifiers,
/// which [`HintLight::feed`] reads instead.
fn is_modifier_key(key: Key) -> bool {
    matches!(
        key,
        Key::ShiftLeft
            | Key::ShiftRight
            | Key::ControlLeft
            | Key::ControlRight
            | Key::AltLeft
            | Key::AltRight
            | Key::SuperLeft
            | Key::SuperRight
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_events::{press, press_with};
    use egui::{Event, Key, Modifiers, PointerButton, Pos2};
    use witty_config::MenuHints;

    const BOTH: ChordKeys = ChordKeys {
        ctrl: true,
        alt: true,
    };

    fn facts(witty_mode: bool, hints: MenuHints, held: bool) -> HintFacts {
        HintFacts {
            witty_mode,
            hints,
            held,
        }
    }

    /// The four columns of the table: `Off`, `Bar`, `Open` with title 0
    /// (this title), and `Open` with title 1 (another).
    fn row(f: HintFacts) -> [Badge; 4] {
        let open = MenuBarMode::Open(vec![1]);
        [
            title_badge(f, &MenuBarMode::Off, 0),
            title_badge(f, &MenuBarMode::Bar, 0),
            title_badge(f, &open, 1),
            title_badge(f, &open, 0),
        ]
    }

    #[test]
    fn title_badges_follow_the_table() {
        use Badge::{Faint, Lit, None, Space};
        let always = MenuHints::Always;
        let never = MenuHints::Never;
        assert_eq!(row(facts(true, always, false)), [Faint, Lit, Lit, Faint]);
        assert_eq!(row(facts(true, always, true)), [Lit, Lit, Lit, Faint]);
        // Witty mode off, held or not, and beside an open menu too: hidden in
        // place, so letters lit by a held Ctrl go out at once when another
        // window turns it off.
        assert_eq!(row(facts(false, always, false)), [Space, Lit, Lit, Space]);
        assert_eq!(row(facts(false, always, true)), [Space, Lit, Lit, Space]);
        for (on, held) in [(true, false), (true, true), (false, false), (false, true)] {
            assert_eq!(
                row(facts(on, never, held)),
                [None, Lit, Lit, None],
                "never, on {on}, held {held}"
            );
        }
    }

    #[test]
    fn entry_badges_follow_the_table() {
        use Badge::{Faint, Lit, None, Space};
        for hints in [MenuHints::Always, MenuHints::Never] {
            for on in [true, false] {
                let f = facts(on, hints, false);
                assert_eq!(entry_badge(f, true, true), Lit, "{hints:?} on {on}");
                assert_eq!(entry_badge(f, true, false), Faint, "{hints:?} on {on}");
            }
        }
        for enabled in [true, false] {
            let mouse = |on, hints| entry_badge(facts(on, hints, false), false, enabled);
            assert_eq!(mouse(true, MenuHints::Always), Faint);
            assert_eq!(mouse(false, MenuHints::Always), Space);
            assert_eq!(mouse(true, MenuHints::Never), None);
            assert_eq!(mouse(false, MenuHints::Never), None);
        }
        // Holding a chord modifier does not light a mouse-opened menu.
        assert_eq!(
            entry_badge(facts(true, MenuHints::Always, true), false, true),
            Faint
        );
    }

    fn ctrl() -> Event {
        Event::ModifiersChanged(Modifiers::CTRL)
    }

    fn released() -> Event {
        Event::ModifiersChanged(Modifiers::NONE)
    }

    #[test]
    fn ctrl_alone_lights_after_the_delay() {
        let mut light = HintLight::default();
        assert!(!light.lit(0.0));
        assert_eq!(light.wake_in(0.0), Option::None);
        light.feed(&ctrl(), 0.0, BOTH);
        assert!(!light.lit(0.14));
        assert!(light.lit(HINT_LIGHT_DELAY));
        let wake = light.wake_in(0.1).expect("a wake before it lights");
        assert!((wake - 0.05).abs() < 1e-9, "wake in {wake}");
        // Lit: nothing more to wake for.
        assert_eq!(light.wake_in(0.2), Option::None);
        // The Ctrl key's own press (egui sends it as a key) leaves it lit,
        // and so does the same modifier set reported again.
        light.feed(&press_with(Key::ControlLeft, Modifiers::CTRL), 0.3, BOTH);
        light.feed(&ctrl(), 0.3, BOTH);
        assert!(light.lit(0.3));
        // Released: out at once.
        light.feed(&released(), 0.4, BOTH);
        assert!(!light.lit(0.4));
        assert_eq!(light.wake_in(0.4), Option::None);
        // Alt alone lights too.
        light.feed(&Event::ModifiersChanged(Modifiers::ALT), 1.0, BOTH);
        assert!(light.lit(1.0 + HINT_LIGHT_DELAY));
    }

    #[test]
    fn a_key_while_held_puts_it_out_until_release() {
        let mut light = HintLight::default();
        light.feed(&ctrl(), 0.0, BOTH);
        light.feed(&press_with(Key::C, Modifiers::CTRL), 0.05, BOTH);
        assert!(!light.lit(1.0), "Ctrl+C typed: no letters");
        assert_eq!(light.wake_in(0.5), Option::None);
        // The release of C and its repeats do not re-arm it.
        light.feed(&ctrl(), 1.0, BOTH);
        assert!(!light.lit(2.0), "still the same hold");
        // Ctrl released and pressed again: armed afresh.
        light.feed(&released(), 2.0, BOTH);
        light.feed(&ctrl(), 3.0, BOTH);
        assert!(light.lit(3.0 + HINT_LIGHT_DELAY));
        // A key lit or not puts it out.
        light.feed(&press(Key::T), 4.0, BOTH);
        assert!(!light.lit(4.0));
    }

    #[test]
    fn other_modifiers_and_unconfigured_alt_do_not_light() {
        let mut light = HintLight::default();
        light.feed(
            &Event::ModifiersChanged(Modifiers::CTRL | Modifiers::SHIFT),
            0.0,
            BOTH,
        );
        assert!(!light.lit(1.0), "Ctrl+Shift");
        light.feed(
            &Event::ModifiersChanged(Modifiers::ALT | Modifiers::CTRL),
            1.0,
            BOTH,
        );
        assert!(!light.lit(2.0), "Ctrl+Alt");
        let ctrl_only = ChordKeys {
            ctrl: true,
            alt: false,
        };
        light.feed(&Event::ModifiersChanged(Modifiers::ALT), 2.0, ctrl_only);
        assert!(!light.lit(3.0), "Alt is no chord modifier");
        assert_eq!(light.wake_in(2.0), Option::None);
        light.feed(&ctrl(), 3.0, ChordKeys::NONE);
        assert!(!light.lit(4.0), "no chord modifiers");
        // Ctrl held, then Shift joins: out.
        light.feed(&ctrl(), 5.0, BOTH);
        light.feed(
            &Event::ModifiersChanged(Modifiers::CTRL | Modifiers::SHIFT),
            5.05,
            BOTH,
        );
        assert!(!light.lit(6.0), "Shift joined");
    }

    #[test]
    fn focus_loss_and_a_pointer_press_put_it_out_until_release() {
        let mut light = HintLight::default();
        light.feed(&ctrl(), 0.0, BOTH);
        assert!(light.lit(1.0));
        light.feed(&Event::WindowFocused(false), 1.0, BOTH);
        assert!(!light.lit(2.0), "focus lost");
        // Back with Ctrl reported down (another set than the window last saw).
        light.feed(&Event::ModifiersChanged(Modifiers::ALT), 3.0, BOTH);
        light.feed(&ctrl(), 3.0, BOTH);
        assert!(!light.lit(4.0), "no release since the focus left");
        light.feed(&released(), 4.0, BOTH);
        light.feed(&ctrl(), 5.0, BOTH);
        assert!(light.lit(6.0), "released and pressed again");
        let button = |pressed| Event::PointerButton {
            pos: Pos2::ZERO,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::CTRL,
        };
        light.feed(&button(true), 6.0, BOTH);
        assert!(!light.lit(7.0), "a Ctrl+click");
        // The button's release does not re-arm it.
        light.feed(&button(false), 7.0, BOTH);
        assert!(!light.lit(8.0));
    }

    #[test]
    fn alt_tab_back_into_the_window_does_not_light() {
        let mut light = HintLight::default();
        // Alt+Tab away: Alt is down when the focus leaves.
        light.feed(&Event::ModifiersChanged(Modifiers::ALT), 0.0, BOTH);
        light.feed(&press_with(Key::Tab, Modifiers::ALT), 0.05, BOTH);
        light.feed(&Event::WindowFocused(false), 0.05, BOTH);
        // Alt+Tab back, Alt still down.
        light.feed(&Event::WindowFocused(true), 1.0, BOTH);
        light.feed(&Event::ModifiersChanged(Modifiers::ALT), 1.0, BOTH);
        assert!(!light.lit(2.0));
        assert_eq!(light.wake_in(1.0), Option::None);
    }

    #[test]
    fn focus_lost_with_nothing_held_blocks_nothing() {
        let mut light = HintLight::default();
        light.feed(&ctrl(), 0.0, BOTH);
        light.feed(&released(), 0.05, BOTH);
        light.feed(&Event::WindowFocused(false), 1.0, BOTH);
        // Back with no modifier report, then Ctrl held.
        light.feed(&Event::WindowFocused(true), 2.0, BOTH);
        light.feed(&ctrl(), 3.0, BOTH);
        assert!(light.lit(3.0 + HINT_LIGHT_DELAY));
    }

    #[test]
    fn a_modifier_added_and_dropped_after_a_key_does_not_relight() {
        let mut light = HintLight::default();
        let ctrl_shift = Event::ModifiersChanged(Modifiers::CTRL | Modifiers::SHIFT);
        light.feed(&ctrl(), 0.0, BOTH);
        light.feed(&ctrl_shift, 0.05, BOTH);
        light.feed(
            &press_with(Key::V, Modifiers::CTRL | Modifiers::SHIFT),
            0.1,
            BOTH,
        );
        light.feed(&ctrl(), 0.2, BOTH);
        assert!(!light.lit(1.0), "Ctrl+Shift+V typed, Ctrl never released");
        // A key typed with nothing held blocks nothing.
        light.feed(&released(), 2.0, BOTH);
        light.feed(&press(Key::A), 2.1, BOTH);
        light.feed(&ctrl(), 3.0, BOTH);
        assert!(light.lit(3.0 + HINT_LIGHT_DELAY));
    }
}
