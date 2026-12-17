//! Selected text bigger than one frame. A `SelectedText` over the protocol's
//! frame cap cannot be written. The window gets an empty answer and a notice.
//! The session writes each answer straight to the socket before building the next.
//! Only the requests count against the window's queue budget, so two large selections
//! cannot drop the window just because their answers are large.

use jetty_protocol::{MAX_SELECTED_TEXT, ServerMsg, WireText};

/// Largest selection answered in full: the wire's [`MAX_SELECTED_TEXT`], a frame's room less 1 MiB for the
/// message's own framing.
pub const MAX_SELECTION_BYTES: usize = MAX_SELECTED_TEXT;

/// What a client is told when its selection is over the limit.
const TOO_LARGE: &str = "The selection is larger than 63 MiB and was not copied.";

/// The answer to one selection: the `SelectedText` (empty when `text` is
/// longer than `limit` bytes, or than the wire carries) and, in that case, the `Notice` to show.
/// Every request is answered by exactly one `SelectedText`: the client
/// queues one copy target per request.
pub(crate) fn selected_text_reply(text: String, limit: usize) -> (ServerMsg, Option<ServerMsg>) {
    match WireText::try_new(text) {
        Ok(text) if text.len() <= limit => (ServerMsg::SelectedText { text }, None),
        _ => (
            ServerMsg::SelectedText {
                text: WireText::default(),
            },
            Some(ServerMsg::notice(TOO_LARGE)),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_of_the_limit_frames_under_the_frame_cap() {
        let (m, n) = selected_text_reply("x".repeat(MAX_SELECTION_BYTES), MAX_SELECTION_BYTES);
        assert_eq!(n, None);
        let mut sink = std::io::sink();
        jetty_protocol::write_msg(&mut sink, &m).expect("frames under MAX_SERVER_FRAME");
    }

    #[test]
    fn under_the_cap_answers_the_text() {
        let (m, n) = selected_text_reply("abc".into(), 3);
        assert_eq!(
            m,
            ServerMsg::SelectedText {
                text: jetty_protocol::WireText::cut("abc")
            }
        );
        assert_eq!(n, None);
    }

    #[test]
    fn over_the_cap_answers_empty_with_a_notice() {
        let (m, n) = selected_text_reply("abcd".into(), 3);
        assert_eq!(
            m,
            ServerMsg::SelectedText {
                text: jetty_protocol::WireText::default()
            }
        );
        assert_eq!(
            n,
            Some(ServerMsg::notice(
                "The selection is larger than 63 MiB and was not copied."
            ))
        );
    }
}
