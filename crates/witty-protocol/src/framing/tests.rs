use super::*;
use crate::{MAX_INPUT, ServerMsg, TerminalId};

/// Returns at most `chunk` bytes per read.
struct Chunked {
    data: Vec<u8>,
    at: usize,
    chunk: usize,
}

impl Read for Chunked {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let k = self.chunk.min(out.len()).min(self.data.len() - self.at);
        out[..k].copy_from_slice(&self.data[self.at..self.at + k]);
        self.at += k;
        Ok(k)
    }
}

fn reader(data: Vec<u8>, chunk: usize) -> FrameReader<Chunked> {
    FrameReader::new(Chunked { data, at: 0, chunk })
}

fn text(n: u8) -> ClientMsg {
    ClientMsg::Text {
        term: TerminalId(7),
        text: crate::WireText::try_new(char::from(b'a' + n % 26).to_string().repeat(300))
            .expect("within the cap"),
    }
}

fn framed(msgs: &[ClientMsg]) -> Vec<u8> {
    let mut out = Vec::new();
    for m in msgs {
        write_msg(&mut out, m).unwrap();
    }
    out
}

/// `body` behind its length prefix.
fn frame_of(body: &[u8]) -> Vec<u8> {
    let mut out = u32::try_from(body.len()).unwrap().to_le_bytes().to_vec();
    out.extend_from_slice(body);
    out
}

/// The variant index `msg` encodes with (one byte: every index is under 128).
fn index(msg: &ClientMsg) -> u8 {
    postcard::to_allocvec(msg).unwrap()[0]
}

/// A `Text` body whose text is `n` bytes: over the cap when `n > MAX_INPUT`.
fn text_body(n: usize) -> Vec<u8> {
    postcard::to_allocvec(&(index(&text(0)), 7u64, "x".repeat(n))).unwrap()
}

#[test]
fn reads_frames_split_across_reads() {
    let mut r = reader(framed(&[text(1), text(2)]), 1);
    assert_eq!(r.read_msg::<ClientMsg>().unwrap(), Some(text(1)));
    assert_eq!(r.read_msg::<ClientMsg>().unwrap(), Some(text(2)));
    assert_eq!(r.read_msg::<ClientMsg>().unwrap(), None);
}

#[test]
fn two_frames_in_one_read_both_returned() {
    let mut r = reader(framed(&[text(1), text(2)]), usize::MAX);
    assert_eq!(r.read_msg::<ClientMsg>().unwrap(), Some(text(1)));
    assert_eq!(r.read_msg::<ClientMsg>().unwrap(), Some(text(2)));
    assert_eq!(r.read_msg::<ClientMsg>().unwrap(), None);
}

#[test]
fn mapping_the_reader_preserves_the_limit_buffer_and_read_ahead() {
    let first = framed(&[text(1)]).len();
    let limit = first - HEADER;
    // Read ahead into the next header, into its body, or through the whole frame.
    for extra in [2, HEADER + 1, first] {
        let mut r = reader(framed(&[text(1), text(2)]), first + extra);
        r.set_limit(limit);
        assert_eq!(r.read_msg::<ClientMsg>().unwrap(), Some(text(1)));
        assert_eq!(r.get_ref().at, first + extra);
        let buffer = r.buf.as_ptr();
        let mut r = r.map_inner(|inner| inner.take(u64::MAX));
        assert_eq!(r.buf.as_ptr(), buffer);
        assert_eq!(r.limit, limit);
        assert_eq!(r.read_msg::<ClientMsg>().unwrap(), Some(text(2)));
        assert_eq!(r.read_msg::<ClientMsg>().unwrap(), None);
    }
}

#[test]
fn eof_mid_frame_is_error() {
    let mut data = framed(&[text(1)]);
    data.truncate(data.len() - 1);
    let err = reader(data, 16).read_msg::<ClientMsg>().unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
    // Also mid-header.
    let err = reader(vec![1, 0], 16).read_msg::<ClientMsg>().unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
}

#[test]
fn oversized_length_rejected() {
    let len = u32::try_from(MAX_SERVER_FRAME + 1).unwrap();
    let mut r = reader(len.to_le_bytes().to_vec(), 16);
    let err = r.read_msg::<ClientMsg>().unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    assert!(
        cap_refusal(&err).is_none(),
        "an oversized frame is not a cap refusal"
    );
    assert!(
        r.buf.len() <= INITIAL_CAP,
        "must not allocate for the claimed size"
    );
}

#[test]
fn a_reader_reads_within_the_limit_it_is_given() {
    let one = framed(&[text(1)]);
    let body = one.len() - HEADER;
    // At the limit it reads; one byte under, the frame is refused before its body is read.
    let mut at = FrameReader::with_limit(one.as_slice(), body);
    assert_eq!(at.read_msg::<ClientMsg>().unwrap(), Some(text(1)));
    let mut under = FrameReader::with_limit(one.as_slice(), body - 1);
    let err = under.read_msg::<ClientMsg>().unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    assert_eq!(
        under.buf.len(),
        INITIAL_CAP,
        "nothing allocated for the body"
    );
    // A raised limit applies to the next frame.
    let two = framed(&[text(1), text(2)]);
    let mut r = FrameReader::with_limit(two.as_slice(), body);
    assert_eq!(r.read_msg::<ClientMsg>().unwrap(), Some(text(1)));
    r.set_limit(body - 1);
    assert!(r.read_msg::<ClientMsg>().is_err());
    assert_eq!(
        FrameReader::new(&[][..]).limit,
        MAX_SERVER_FRAME,
        "a new reader reads the largest frame either direction carries"
    );
}

#[test]
fn frame_larger_than_initial_buffer_roundtrips() {
    let big = ClientMsg::Text {
        term: TerminalId(1),
        text: crate::WireText::try_new("9".repeat(3 * INITIAL_CAP)).expect("within the cap"),
    };
    let mut r = reader(framed(&[big.clone(), text(1)]), 1000);
    assert_eq!(r.read_msg::<ClientMsg>().unwrap(), Some(big));
    assert_eq!(r.read_msg::<ClientMsg>().unwrap(), Some(text(1)));
}

#[test]
fn undecodable_body_is_invalid_data() {
    let mut data = 1u32.to_le_bytes().to_vec();
    data.push(0xff);
    let err = reader(data, 16).read_msg::<ClientMsg>().unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    assert!(cap_refusal(&err).is_none());
}

#[test]
fn a_cap_refusal_is_told_apart_and_the_stream_stays_in_step() {
    // An over-cap text, a malformed body (an unknown variant), then a message that must still read.
    let mut data = frame_of(&text_body(MAX_INPUT + 1));
    data.extend(frame_of(&[0x7f]));
    data.extend(framed(&[text(3)]));
    let mut r = reader(data, 4096);
    let err = r.read_msg::<ClientMsg>().unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    assert_eq!(
        cap_refusal(&err),
        Some(&CapError::TooLarge {
            field: "text",
            limit: MAX_INPUT,
            actual: MAX_INPUT + 1,
        })
    );
    assert_eq!(
        err.to_string(),
        format!(
            "Text: text is {}, over the limit of {MAX_INPUT}",
            MAX_INPUT + 1
        ),
        "the refusal names the message"
    );
    let err = r.read_msg::<ClientMsg>().unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    assert!(
        cap_refusal(&err).is_none(),
        "an unknown variant is malformed"
    );
    assert_eq!(r.read_msg::<ClientMsg>().unwrap(), Some(text(3)));
    assert_eq!(r.read_msg::<ClientMsg>().unwrap(), None);
}

#[test]
fn a_text_at_the_cap_reads() {
    let mut r = reader(frame_of(&text_body(MAX_INPUT)), usize::MAX);
    let msg = r.read_msg::<ClientMsg>().unwrap();
    assert!(matches!(msg, Some(ClientMsg::Text { text, .. }) if text.len() == MAX_INPUT));
}

#[test]
fn a_refusal_left_by_another_decode_is_not_reported() {
    // A refusal outside the reader (a decode of its own on this thread) is forgotten before the next frame.
    assert!(postcard::from_bytes::<ClientMsg>(&text_body(MAX_INPUT + 1)).is_err());
    let err = reader(frame_of(&[0x7f]), 16)
        .read_msg::<ClientMsg>()
        .unwrap_err();
    assert!(cap_refusal(&err).is_none());
}

/// The body of a `Launch` up to its command: the variant index, then an empty profile.
fn launch_head() -> Vec<u8> {
    let launch = ClientMsg::Launch {
        spec: crate::LaunchSpec::default(),
        place: crate::LaunchPlace::NewTab,
    };
    vec![index(&launch), 0x00]
}

#[test]
fn a_claimed_count_over_the_cap_is_refused_early() {
    use crate::MAX_ARGS;
    // A hand-built frame claiming `u32::MAX` arguments, and nothing after the claim. postcard gives no length
    // hint for a claim over the bytes left, so the list counts while it reads and the frame ends first:
    // malformed (the server drops the client), with nothing reserved for the claim and the read buffer as it was.
    // (Had the frame held `MAX_ARGS + 1` arguments after such a claim, the count would have refused the extra one:
    // a cap refusal, not a malformed frame.)
    let mut body = launch_head();
    body.extend([0xff, 0xff, 0xff, 0xff, 0x0f]);
    let mut r = reader(frame_of(&body), usize::MAX);
    capped::RESERVED.set(None);
    let err = r.read_msg::<ClientMsg>().unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    assert!(
        cap_refusal(&err).is_none(),
        "a claim the frame cannot hold is malformed: {err}"
    );
    assert_eq!(
        capped::RESERVED.get(),
        Some(0),
        "nothing reserved for the claim"
    );
    assert_eq!(r.buf.len(), INITIAL_CAP);

    // A claim one over the cap whose (empty) arguments the frame does hold: refused by the claim before an
    // argument is read or room reserved, as a cap refusal (the server answers it with a notice).
    let mut body = launch_head();
    body.extend(postcard::to_allocvec(&vec![""; MAX_ARGS + 1]).unwrap());
    let mut r = reader(frame_of(&body), usize::MAX);
    capped::RESERVED.set(None);
    let err = r.read_msg::<ClientMsg>().unwrap_err();
    assert_eq!(
        cap_refusal(&err),
        Some(&CapError::TooLarge {
            field: "list",
            limit: MAX_ARGS,
            actual: MAX_ARGS + 1,
        })
    );
    assert_eq!(capped::RESERVED.get(), None, "refused before reserving");
    // At the cap, the claim is reserved: it is bounded by the cap.
    let mut body = launch_head();
    body.extend(postcard::to_allocvec(&vec![""; MAX_ARGS]).unwrap());
    body.extend([0x00, 0x00, 0x00, 0x00, 0x00]); // cwd Default, no env, no shell integration, no agent, NewTab
    capped::RESERVED.set(None);
    let msg = reader(frame_of(&body), usize::MAX)
        .read_msg::<ClientMsg>()
        .unwrap();
    assert!(matches!(msg, Some(ClientMsg::Launch { spec, .. }) if spec.command.len() == MAX_ARGS));
}

#[test]
fn the_message_name_comes_from_the_variant_index() {
    assert_eq!(message_name::<ClientMsg>(&[0x00]), Some("Hello"));
    assert_eq!(message_name::<ClientMsg>(&[index(&text(0))]), Some("Text"));
    assert_eq!(message_name::<ServerMsg>(&[0x00]), Some("Welcome"));
    assert_eq!(
        message_name::<ClientMsg>(&[0x7f]),
        None,
        "past the last variant"
    );
    assert_eq!(message_name::<ClientMsg>(&[]), None);
    assert_eq!(message_name::<u32>(&[0x00]), None, "not an enum");
}

#[test]
fn write_refuses_a_body_over_its_limit() {
    let mut out = Vec::new();
    let body = framed(&[text(1)]).len() - HEADER;
    write_frame(&mut out, &text(1), body).expect("at the limit");
    let written = out.len();
    let err = write_frame(&mut out, &text(1), body - 1).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    assert_eq!(out.len(), written, "nothing written");
}

#[test]
fn encoded_len_is_the_body_write_msg_writes() {
    use crate::{
        ActivityEntryView, ConsentView, MAX_ACTIVITY_ENTRIES, MAX_ACTIVITY_OUTPUT,
        MAX_CONSENT_TEXT, WireText, WireVec, WorkspaceSummary,
    };
    let consent = ConsentView {
        path: WireText::try_new("p".repeat(MAX_CONSENT_TEXT)).expect("within the cap"),
        addition: WireText::try_new("a".repeat(MAX_CONSENT_TEXT)).expect("within the cap"),
        ..ConsentView::default()
    };
    let msgs = [
        ServerMsg::notice("a notice"),
        ServerMsg::ActivityOutput {
            term: TerminalId(1),
            entry: 2,
            text: WireText::try_new("o".repeat(MAX_ACTIVITY_OUTPUT)).expect("within the cap"),
            truncated: true,
        },
        ServerMsg::ConsentRequest(consent),
        ServerMsg::Activity {
            term: TerminalId(1),
            reset: false,
            entries: WireVec::try_new(vec![ActivityEntryView::default(); MAX_ACTIVITY_ENTRIES])
                .expect("within the cap"),
        },
        ServerMsg::Workspaces(
            WireVec::try_new(vec![WorkspaceSummary::default(); 3]).expect("within the cap"),
        ),
        ServerMsg::Synced { id: u64::MAX },
    ];
    for msg in &msgs {
        let mut out = Vec::new();
        write_msg(&mut out, msg).expect("writes");
        assert_eq!(
            encoded_len(msg),
            Some(out.len() - HEADER),
            "{}",
            message_name::<ServerMsg>(&out[HEADER..]).unwrap_or("?")
        );
    }
}
