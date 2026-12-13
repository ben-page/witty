//! Where a requested paste goes, and for how long it may arrive. The window
//! asks the platform for the clipboard (`Effect::RequestPaste`). eframe
//! takes the request at the end of the frame that asked, reads the
//! clipboard while painting the next drawn frame, and gives its text to the
//! drawn frame after that, or nothing (an empty clipboard, an image). A pin
//! lasts until then, so a later paste nobody asked for is dropped.
//!
//! Logic only: `OverviewState` keeps one, and the preview reads and spends
//! its own pins.

use jetty_protocol::TerminalId;

/// The drawn frames after the asking one that can carry the answer: the
/// second is the one it comes in.
const ANSWER_FRAMES: u8 = 2;

/// What a requested paste is for: its text goes there only if it still is
/// when the clipboard answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PasteFor {
    /// The previewed terminal it was asked for in.
    Preview(TerminalId),
    /// The search box: the text goes into it wherever the keyboard is by
    /// then, never to a terminal.
    Search,
}

/// The pin of the last paste request, while its answer may still arrive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct PastePin {
    /// What the paste is for; `None` with nothing asked for.
    to: Option<PasteFor>,
    /// The drawn frames begun since the request.
    age: u8,
    /// egui's number of the frame whose keys began last: the passes of one
    /// frame share it.
    frame: Option<u64>,
}

impl PastePin {
    /// Pins the answer to the request made now to `to`.
    pub(super) fn ask(&mut self, to: PasteFor) {
        self.to = Some(to);
        self.age = 0;
    }

    /// What the paste is for, while it may arrive.
    #[must_use]
    pub(super) fn to(&self) -> Option<PasteFor> {
        self.to
    }

    /// The paste arrived, or will be dropped: the pin is spent.
    pub(super) fn clear(&mut self) {
        self.to = None;
    }

    /// A drawn frame's keys begin, egui's frame `frame`: once per frame,
    /// whatever its passes. A pin whose answer could have come by now ends.
    pub(super) fn new_frame(&mut self, frame: u64) {
        if self.frame == Some(frame) {
            return;
        }
        self.frame = Some(frame);
        if self.to.is_some() {
            self.age = self.age.saturating_add(1);
            if self.age > ANSWER_FRAMES {
                self.to = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_lasts_until_the_frame_its_answer_comes_in() {
        let mut pin = PastePin::default();
        pin.new_frame(10);
        pin.ask(PasteFor::Search);
        // The asking frame's second pass is the same frame.
        pin.new_frame(10);
        pin.new_frame(11);
        pin.new_frame(11);
        pin.new_frame(12);
        assert_eq!(pin.to(), Some(PasteFor::Search), "the answer's frame");
        pin.new_frame(13);
        assert_eq!(pin.to(), None, "no answer can come now");
        // Asked again before the answer: the new request's pin, counted anew.
        pin.ask(PasteFor::Search);
        pin.new_frame(14);
        pin.ask(PasteFor::Preview(TerminalId::from(3)));
        pin.new_frame(15);
        pin.new_frame(16);
        assert_eq!(pin.to(), Some(PasteFor::Preview(TerminalId::from(3))));
        pin.clear();
        assert_eq!(pin.to(), None);
    }
}
