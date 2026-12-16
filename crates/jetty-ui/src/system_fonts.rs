//! Fonts for the characters the chrome's fonts (Inter, egui's) lack: Chinese, Japanese, Korean,
//! Arabic and other scripts (#471). egui's system font provider finds them through the system's
//! own font fallback (fontconfig, DirectWrite, CoreText) by script and locale, maps the file it
//! finds, and is asked only for a character no installed font has. Two guards keep it from
//! taking the window down (ADR-0041):
//!
//! - [`SystemFonts`] starts it, and its scan of the system's fonts, on a background thread, and
//!   gives it to egui only once the scan is done: a lookup before then would block the UI thread
//!   until it is. Until then a missing character draws as a box; the window draws it again when
//!   the provider arrives.
//! - [`Guarded`] turns a panic in the provider (its scan's thread dying, a font it cannot read)
//!   into no font, so a box, and a warning, and asks the provider nothing after that.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, TryRecvError};
use egui::{FallbackRequest, FontFamily, FontInsert, FontProvider};

/// A font provider that a panic turns off: what panicked answers no font, and it is asked
/// nothing again.
pub(crate) struct Guarded<P> {
    inner: P,
    broken: AtomicBool,
}

impl<P> Guarded<P> {
    /// Guards `inner`.
    pub(crate) const fn new(inner: P) -> Self {
        Self {
            inner,
            broken: AtomicBool::new(false),
        }
    }

    /// Whether the provider panicked.
    pub(crate) fn is_broken(&self) -> bool {
        self.broken.load(Ordering::Relaxed)
    }

    /// `ask` of the provider, or `none` once it has panicked (this time or before).
    fn ask<T>(&self, none: T, ask: impl FnOnce(&P) -> T) -> T {
        if self.is_broken() {
            return none;
        }
        if let Ok(answer) = catch_unwind(AssertUnwindSafe(|| ask(&self.inner))) {
            answer
        } else {
            self.broken.store(true, Ordering::Relaxed);
            tracing::warn!(
                "the system font provider panicked; characters the chrome's fonts lack draw as boxes"
            );
            none
        }
    }
}

impl<P: FontProvider> FontProvider for Guarded<P> {
    fn fonts_for_family(&self, family: &FontFamily) -> Vec<FontInsert> {
        self.ask(Vec::new(), |p| p.fonts_for_family(family))
    }

    fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
        self.ask(None, |p| p.font_for(request))
    }
}

/// The system font provider on its way to egui: started on a background thread, given to egui
/// by [`SystemFonts::install_when_ready`] once its scan is done.
pub(crate) struct SystemFonts {
    /// The provider, once ready; `None` once given to egui, or when none comes.
    ready: Option<Receiver<Arc<dyn FontProvider>>>,
}

impl SystemFonts {
    /// Starts egui's system font provider on a background thread.
    pub(crate) fn start() -> Self {
        Self::start_with(egui_system_font_provider::SystemFontProvider::new)
    }

    /// No system fonts: what the chrome's fonts lack draws as boxes.
    #[cfg(test)]
    pub(crate) const fn none() -> Self {
        Self { ready: None }
    }

    /// `provider`, ready: the next [`Self::install_when_ready`] gives it to egui.
    #[cfg(test)]
    pub(crate) fn ready_with(provider: Arc<dyn FontProvider>) -> Self {
        let (tx, rx) = crossbeam_channel::bounded(1);
        tx.send(provider).expect("room for one");
        Self { ready: Some(rx) }
    }

    /// Makes the provider with `make` on a background thread and asks it once there, which
    /// waits for its scan, then hands it over. A provider that panics while it is made or
    /// asked is never handed over; nor is one whose thread cannot start.
    pub(crate) fn start_with<P: FontProvider + 'static>(
        make: impl FnOnce() -> P + Send + 'static,
    ) -> Self {
        let (tx, rx) = crossbeam_channel::bounded(1);
        let spawned = std::thread::Builder::new()
            .name("jetty-system-fonts".to_owned())
            .spawn(move || {
                let provider = Guarded::new(make());
                // Any lookup waits for the scan. "a" is in the chrome's own fonts, so egui never
                // asks for it; the answer is dropped.
                let warm = FallbackRequest {
                    cluster: "a",
                    family: &FontFamily::Proportional,
                };
                drop(provider.font_for(&warm));
                if !provider.is_broken() {
                    let provider: Arc<dyn FontProvider> = Arc::new(provider);
                    // The window may be gone: nothing to do then.
                    drop(tx.send(provider));
                }
            });
        if let Err(e) = &spawned {
            tracing::warn!(error = %e, "no thread for the system fonts; characters the chrome's fonts lack draw as boxes");
        }
        Self {
            ready: spawned.is_ok().then_some(rx),
        }
    }

    /// Once a frame: gives egui the provider once it is ready (true then; it applies at once if
    /// this pass has laid out no text, else from the next, which egui asks for). Never blocks.
    pub(crate) fn install_when_ready(&mut self, ctx: &egui::Context) -> bool {
        let Some(rx) = &self.ready else {
            return false;
        };
        match rx.try_recv() {
            Ok(provider) => {
                ctx.add_font_provider(provider);
                self.ready = None;
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                self.ready = None;
                false
            }
        }
    }

    /// Whether a provider may still come: its scan is running, or it is done and the provider not
    /// yet given to egui.
    #[cfg(test)]
    pub(crate) const fn pending(&self) -> bool {
        self.ready.is_some()
    }

    /// Waits up to `limit` for the scan, then gives egui the provider if one came: true once none
    /// is pending (given to egui, or none can come). Blocks: never call it from a frame. For the
    /// benches' headless window, which waits in its setup.
    pub(crate) fn settle_within(&mut self, ctx: &egui::Context, limit: Duration) -> bool {
        let Some(rx) = &self.ready else {
            return true;
        };
        match rx.recv_timeout(limit) {
            Ok(provider) => {
                ctx.add_font_provider(provider);
                self.ready = None;
                true
            }
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => {
                self.ready = None;
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Instant;

    use super::*;

    /// What a [`Fake`] does when asked.
    #[derive(Clone, Copy)]
    enum Does {
        Answer,
        Panic,
    }

    /// A provider that records what it is asked, answers no font or panics, and before a
    /// lookup may wait for a gate (a scan still running) until the gate's sender is dropped.
    struct Fake {
        does: Does,
        asked: Arc<Mutex<Vec<String>>>,
        gate: Option<Receiver<()>>,
    }

    impl Fake {
        fn new(does: Does) -> (Self, Arc<Mutex<Vec<String>>>) {
            let asked = Arc::new(Mutex::new(Vec::new()));
            let fake = Self {
                does,
                asked: Arc::clone(&asked),
                gate: None,
            };
            (fake, asked)
        }
    }

    impl FontProvider for Fake {
        fn fonts_for_family(&self, _family: &FontFamily) -> Vec<FontInsert> {
            self.asked
                .lock()
                .expect("not poisoned")
                .push("family".to_owned());
            match self.does {
                Does::Answer => Vec::new(),
                Does::Panic => panic!("a broken font"),
            }
        }

        fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
            if let Some(gate) = &self.gate {
                // Returns once the sender is dropped.
                gate.recv().ok();
            }
            self.asked
                .lock()
                .expect("not poisoned")
                .push(request.cluster.to_owned());
            match self.does {
                Does::Answer => None,
                Does::Panic => panic!("a broken font"),
            }
        }
    }

    fn request(cluster: &str) -> FallbackRequest<'_> {
        FallbackRequest {
            cluster,
            family: &FontFamily::Proportional,
        }
    }

    /// Polls until the provider is installed or none can come; the number of polls it took.
    fn poll_until_settled(fonts: &mut SystemFonts, ctx: &egui::Context) -> (bool, usize) {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut polls = 0;
        while Instant::now() < deadline {
            polls += 1;
            if fonts.install_when_ready(ctx) {
                return (true, polls);
            }
            if !fonts.pending() {
                return (false, polls);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("the provider neither came nor gave up");
    }

    /// A frame that draws `text`.
    fn draw(ctx: &egui::Context, text: &str) {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.label(text);
        });
        // No renderer takes them.
        out.textures_delta.clear();
    }

    #[test]
    fn a_working_provider_answers_through_the_guard() {
        let (fake, asked) = Fake::new(Does::Answer);
        let guarded = Guarded::new(fake);
        assert!(guarded.font_for(&request("中")).is_none());
        assert!(guarded.fonts_for_family(&FontFamily::Monospace).is_empty());
        assert!(!guarded.is_broken());
        assert_eq!(*asked.lock().expect("not poisoned"), ["中", "family"]);
    }

    #[test]
    fn a_provider_that_panics_gives_no_font_and_is_asked_no_more() {
        let (fake, asked) = Fake::new(Does::Panic);
        let guarded = Guarded::new(fake);
        assert!(
            guarded.font_for(&request("中")).is_none(),
            "no font, no panic"
        );
        assert!(guarded.is_broken());
        assert!(guarded.font_for(&request("日")).is_none());
        assert!(
            guarded
                .fonts_for_family(&FontFamily::Proportional)
                .is_empty()
        );
        assert_eq!(
            *asked.lock().expect("not poisoned"),
            ["中"],
            "asked nothing after it panicked"
        );
    }

    #[test]
    fn the_provider_reaches_egui_only_once_its_scan_is_done() {
        let ctx = egui::Context::default();
        let (mut fake, asked) = Fake::new(Does::Answer);
        let (open, gate) = crossbeam_channel::bounded::<()>(0);
        fake.gate = Some(gate);
        let mut fonts = SystemFonts::start_with(move || fake);
        // The scan is running: a frame neither waits for it nor installs anything.
        let started = Instant::now();
        assert!(!fonts.install_when_ready(&ctx));
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "it did not wait"
        );
        assert!(fonts.pending());
        draw(&ctx, "中");
        assert!(
            asked.lock().expect("not poisoned").is_empty(),
            "egui asked no provider while the scan ran"
        );
        // The scan ends: the warm-up lookup ran on the background thread, then the provider is
        // installed, once.
        drop(open);
        assert!(poll_until_settled(&mut fonts, &ctx).0);
        assert_eq!(*asked.lock().expect("not poisoned"), ["a"]);
        assert!(!fonts.pending());
        assert!(!fonts.install_when_ready(&ctx), "installed once");
        // egui asks it for what its own fonts lack.
        draw(&ctx, "x");
        draw(&ctx, "中");
        assert!(
            asked
                .lock()
                .expect("not poisoned")
                .iter()
                .any(|c| c == "中"),
            "{:?}",
            asked.lock().expect("not poisoned")
        );
    }

    #[test]
    fn a_provider_whose_scan_panics_never_reaches_egui() {
        let ctx = egui::Context::default();
        let (fake, asked) = Fake::new(Does::Panic);
        let mut fonts = SystemFonts::start_with(move || fake);
        assert!(!poll_until_settled(&mut fonts, &ctx).0);
        assert_eq!(*asked.lock().expect("not poisoned"), ["a"]);
        // What the chrome's fonts lack draws as a box.
        draw(&ctx, "中");
    }

    #[test]
    fn a_provider_that_cannot_be_made_never_reaches_egui() {
        let ctx = egui::Context::default();
        let mut fonts = SystemFonts::start_with(|| -> Fake { panic!("no thread for the scan") });
        assert!(!poll_until_settled(&mut fonts, &ctx).0);
        draw(&ctx, "中");
    }

    #[test]
    fn settling_waits_for_the_scan_within_its_limit_and_gives_egui_the_provider() {
        let ctx = egui::Context::default();
        let (mut fake, asked) = Fake::new(Does::Answer);
        let (open, gate) = crossbeam_channel::bounded::<()>(0);
        fake.gate = Some(gate);
        let mut fonts = SystemFonts::start_with(move || fake);
        // The scan is still running: the limit runs out, and the provider may still come.
        assert!(!fonts.settle_within(&ctx, Duration::from_millis(20)));
        assert!(fonts.pending());
        // The scan ends: settling takes the provider and gives it to egui.
        drop(open);
        assert!(fonts.settle_within(&ctx, Duration::from_secs(10)));
        assert!(!fonts.pending());
        assert!(!fonts.install_when_ready(&ctx), "already given to egui");
        draw(&ctx, "中");
        assert!(
            asked
                .lock()
                .expect("not poisoned")
                .iter()
                .any(|c| c == "中"),
            "egui asks the provider it was given"
        );
    }

    #[test]
    fn settling_ends_when_no_provider_can_come() {
        let ctx = egui::Context::default();
        let mut fonts = SystemFonts::start_with(|| -> Fake { panic!("no thread for the scan") });
        assert!(fonts.settle_within(&ctx, Duration::from_secs(10)));
        assert!(!fonts.pending());
        let mut none = SystemFonts::none();
        assert!(none.settle_within(&ctx, Duration::ZERO));
    }

    #[test]
    fn no_system_fonts_installs_nothing() {
        let ctx = egui::Context::default();
        let mut fonts = SystemFonts::none();
        assert!(!fonts.pending());
        assert!(!fonts.install_when_ready(&ctx));
    }
}
