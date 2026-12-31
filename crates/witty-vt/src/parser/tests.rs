use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Event {
    PrintAscii(Vec<u8>),
    Print(char),
    Execute(u8),
    Esc(String, char),
    Csi(Header),
    Osc(Vec<u8>, bool),
    Graphics(Vec<u8>),
    Hook(Header),
    Put(u8),
    Unhook(StringEnd),
}

/// A CSI sequence or DCS header as the performer saw it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Header {
    marker: Option<char>,
    params: Vec<Vec<u16>>,
    intermediates: String,
    final_byte: char,
}

impl Header {
    fn of(seq: &Sequence<'_>) -> Self {
        Self {
            marker: seq.marker.map(char::from),
            params: seq.params.iter().map(|p| p.values().to_vec()).collect(),
            intermediates: seq.intermediates.iter().copied().map(char::from).collect(),
            final_byte: char::from(seq.final_byte),
        }
    }
}

fn header(
    marker: Option<char>,
    params: &[&[u16]],
    intermediates: &str,
    final_byte: char,
) -> Header {
    Header {
        marker,
        params: params.iter().map(|p| p.to_vec()).collect(),
        intermediates: intermediates.to_owned(),
        final_byte,
    }
}

#[derive(Default)]
struct Log(Vec<Event>);

impl Perform for Log {
    fn print(&mut self, c: char) {
        self.0.push(Event::Print(c));
    }
    fn print_ascii(&mut self, run: &[u8]) {
        assert_ne!(run.len(), 0);
        assert!(run.iter().all(|b| (0x20..=0x7E).contains(b)));
        match self.0.last_mut() {
            Some(Event::PrintAscii(previous)) => previous.extend_from_slice(run),
            _ => self.0.push(Event::PrintAscii(run.to_vec())),
        }
    }
    fn execute(&mut self, byte: u8) {
        self.0.push(Event::Execute(byte));
    }
    fn esc_dispatch(&mut self, intermediates: &[u8], byte: u8) {
        let inter = intermediates.iter().copied().map(char::from).collect();
        self.0.push(Event::Esc(inter, char::from(byte)));
    }
    fn csi_dispatch(&mut self, seq: &Sequence<'_>) {
        self.0.push(Event::Csi(Header::of(seq)));
    }
    fn osc_dispatch(&mut self, data: &[u8], truncated: bool, _: bool) {
        self.0.push(Event::Osc(data.to_vec(), truncated));
    }
    fn graphics(&mut self, data: &[u8]) {
        self.0.push(Event::Graphics(data.to_vec()));
    }
    fn dcs_hook(&mut self, seq: &Sequence<'_>) {
        self.0.push(Event::Hook(Header::of(seq)));
    }
    fn dcs_put(&mut self, byte: u8) {
        self.0.push(Event::Put(byte));
    }
    fn dcs_unhook(&mut self, end: StringEnd) {
        self.0.push(Event::Unhook(end));
    }
}

/// `PrintAscii` entries merged, so a bulk run and byte-wise prints compare equal.
fn log(bytes: &[u8]) -> Vec<Event> {
    let mut log = Log::default();
    Parser::new().advance(bytes, &mut log);
    log.0
}

fn ascii(text: &str) -> Event {
    Event::PrintAscii(text.as_bytes().to_vec())
}

fn esc(intermediates: &str, byte: char) -> Event {
    Event::Esc(intermediates.to_owned(), byte)
}

fn osc(data: &str) -> Event {
    Event::Osc(data.as_bytes().to_vec(), false)
}

/// Counts `print_ascii` calls.
struct Count<'a>(&'a mut i32);

impl Perform for Count<'_> {
    fn print(&mut self, _: char) {}
    fn print_ascii(&mut self, _: &[u8]) {
        *self.0 += 1;
    }
    fn execute(&mut self, _: u8) {}
    fn esc_dispatch(&mut self, _: &[u8], _: u8) {}
    fn csi_dispatch(&mut self, _: &Sequence<'_>) {}
    fn osc_dispatch(&mut self, _: &[u8], _: bool, _: bool) {}
    fn graphics(&mut self, _: &[u8]) {}
    fn dcs_hook(&mut self, _: &Sequence<'_>) {}
    fn dcs_put(&mut self, _: u8) {}
    fn dcs_unhook(&mut self, _: StringEnd) {}
}

#[test]
fn prints_ascii_in_bulk() {
    let mut calls = 0;
    Parser::new().advance(b"hello", &mut Count(&mut calls));
    assert_eq!(calls, 1, "one run, not one call per byte");
    assert_eq!(log(b"hello"), [ascii("hello")]);
}

#[test]
fn c0_executes_inside_csi_without_ending_it() {
    assert_eq!(
        log(b"\x1b[1\n2A"),
        [
            Event::Execute(0x0A),
            Event::Csi(header(None, &[&[12]], "", 'A'))
        ]
    );
}

#[test]
fn marker_intermediates_and_final() {
    assert_eq!(
        log(b"\x1b[?25$p"),
        [Event::Csi(header(Some('?'), &[&[25]], "$", 'p'))]
    );
}

#[test]
fn private_marker_after_a_parameter_ignores_the_sequence() {
    assert_eq!(log(b"\x1b[2?5h\x1b[2;?5hx"), [ascii("x")]);
}

#[test]
fn three_intermediates_ignore_the_sequence() {
    assert_eq!(log(b"\x1b[1 !\"qx"), [ascii("x")]);
    assert_eq!(log(b"\x1b !\"qx"), [ascii("x")]);
    assert_eq!(log(b"\x1bP1 !\"qdata\x1b\\x"), [esc("", '\\'), ascii("x")]);
}

#[test]
fn parameters_past_32_are_dropped_and_the_sequence_dispatches() {
    let mut input = b"\x1b[".to_vec();
    input.extend_from_slice(&b"1;".repeat(33));
    input.extend_from_slice(b"2004h");
    let events = log(&input);
    assert_eq!(events.len(), 1);
    let Event::Csi(seq) = &events[0] else {
        panic!("expected a CSI, got {events:?}");
    };
    assert_eq!(seq.params.len(), 32);
    assert_eq!(seq.final_byte, 'h');
}

#[test]
fn esc_dispatch_with_an_intermediate() {
    assert_eq!(log(b"\x1b(0"), [esc("(", '0')]);
}

#[test]
fn osc_ends_at_bel_and_at_st() {
    assert_eq!(log(b"\x1b]0;t\x07"), [osc("0;t")]);
    assert_eq!(log(b"\x1b]0;t\x1b\\"), [osc("0;t")]);
}

#[test]
fn can_and_sub_cancel_without_dispatch() {
    assert_eq!(log(b"\x1b[2\x18"), [Event::Execute(0x18)]);
    assert_eq!(log(b"\x1b]0;t\x1a"), [Event::Execute(0x1A)]);
    assert_eq!(
        log(b"\x1bP=1s\x18"),
        [
            Event::Hook(header(Some('='), &[&[1]], "", 's')),
            Event::Unhook(StringEnd::Aborted),
            Event::Execute(0x18),
        ]
    );
}

#[test]
fn esc_inside_osc_ends_it() {
    assert_eq!(log(b"\x1b]0;t\x1b7"), [esc("", '7')]);
}

#[test]
fn osc_over_the_cap_is_truncated_and_flagged() {
    let mut input = b"\x1b]0;".to_vec();
    input.extend(std::iter::repeat_n(b'a', MAX_OSC_BYTES));
    input.push(0x07);
    let events = log(&input);
    assert_eq!(events.len(), 1);
    let Event::Osc(data, truncated) = &events[0] else {
        panic!("expected an OSC, got a different event");
    };
    assert_eq!(data.len(), MAX_OSC_BYTES);
    assert!(data.starts_with(b"0;aaa"));
    assert!(truncated);
}

#[test]
fn dcs_hook_put_unhook() {
    let hook = Event::Hook(header(Some('='), &[&[1]], "", 's'));
    assert_eq!(log(b"\x1bP=1s\x1b\\"), [hook, Event::Unhook(StringEnd::St)]);
    assert_eq!(
        log(b"\x1bPqa\x07b\x1b\\"),
        [
            Event::Hook(header(None, &[], "", 'q')),
            Event::Put(b'a'),
            Event::Put(0x07),
            Event::Execute(0x07),
            Event::Put(b'b'),
            Event::Unhook(StringEnd::St),
        ]
    );
}

#[test]
fn esc_inside_dcs_aborts_it_unless_it_is_an_st() {
    assert_eq!(
        log(b"\x1bPqa\x1b7"),
        [
            Event::Hook(header(None, &[], "", 'q')),
            Event::Put(b'a'),
            Event::Unhook(StringEnd::Aborted),
            esc("", '7'),
        ]
    );
}

#[test]
fn bel_inside_an_ignored_dcs_executes() {
    assert_eq!(
        log(b"\x1bP!!!!q\x07x\x1b\\"),
        [Event::Execute(0x07), esc("", '\\')]
    );
}

#[test]
fn apc_pm_sos_are_consumed_to_st() {
    // They end at ESC, so the ST's `\` is an ESC dispatch that dispatch routes to nothing.
    assert_eq!(
        log(b"\x1b_x\x07y\x1b\\a\x1b^p\x1b\\b\x1bXs\x1b\\c"),
        [
            Event::Execute(0x07),
            esc("", '\\'),
            ascii("a"),
            esc("", '\\'),
            ascii("b"),
            esc("", '\\'),
            ascii("c"),
        ]
    );
}

#[test]
fn del_is_ignored_everywhere() {
    assert_eq!(log(b"a\x7fb"), [ascii("ab")]);
    assert_eq!(
        log(b"\x1b[2\x7fJ"),
        [Event::Csi(header(None, &[&[2]], "", 'J'))]
    );
}

#[test]
fn utf8_in_ground() {
    assert_eq!(
        log("é中".as_bytes()),
        [Event::Print('é'), Event::Print('中')]
    );
    assert_eq!(log(b"\xff"), [Event::Print('\u{FFFD}')]);
}

#[test]
fn control_interrupting_utf8_yields_one_replacement() {
    assert_eq!(
        log(b"\xe4\r"),
        [Event::Print('\u{FFFD}'), Event::Execute(0x0D)]
    );
    assert_eq!(
        log(b"\xe4\x1b[A"),
        [
            Event::Print('\u{FFFD}'),
            Event::Csi(header(None, &[], "", 'A'))
        ]
    );
    assert_eq!(
        log(b"\xe4a"),
        [Event::Print('\u{FFFD}'), ascii("a")],
        "an ASCII byte after a partial sequence is printed as ASCII"
    );
}

#[test]
fn utf8_inside_osc_is_data() {
    assert_eq!(log("\x1b]2;é\x07".as_bytes()), [osc("2;é")]);
}

#[test]
fn split_at_every_offset_matches_one_feed() {
    let input: &[u8] = b"ab\xc3\xa9\xf0\x9f\x98\x80\x1b[38:2::1:2:3m\x1b]2;t\x1b\\\x1bP=1s\x1b\\\x1b_x\x1b\\\x1b[2\x18x\xe4\xb8\xad\x1b\xc3\xa9abc\x1b \xc3\xa9\x1b[1\xe4\xb8\xadm\x1bP1\xc3\xa9qd\x1b\\e";
    let whole = log(input);
    assert!(whole.len() > 10, "{whole:?}");
    for at in 0..=input.len() {
        let mut parser = Parser::new();
        let mut split = Log::default();
        parser.advance(&input[..at], &mut split);
        parser.advance(&input[at..], &mut split);
        assert_eq!(split.0, whole, "split at {at}");
    }
    let mut parser = Parser::new();
    let mut bytewise = Log::default();
    for byte in input {
        parser.advance(std::slice::from_ref(byte), &mut bytewise);
    }
    assert_eq!(bytewise.0, whole);
}

#[test]
fn esc_then_a_non_ascii_byte_prints_it() {
    assert_eq!(
        log(b"\x1b\xc3\xa9abc"),
        [Event::Print('\u{e9}'), ascii("abc")]
    );
}

#[test]
fn esc_with_an_intermediate_then_a_non_ascii_byte_prints_it() {
    assert_eq!(
        log(b"\x1b \xc3\xa9abc"),
        [Event::Print('\u{e9}'), ascii("abc")]
    );
    assert_eq!(
        log(b"\x1b(\x80abc"),
        [Event::Print(char::REPLACEMENT_CHARACTER), ascii("abc")]
    );
}

#[test]
fn a_csi_header_abandons_at_a_byte_at_or_above_0x80() {
    // CsiEntry, CsiParam, CsiIntermediate and CsiIgnore: no dispatch, and the byte starts the text.
    for input in [
        &b"\x1b[\xc3\xa9mabc"[..],
        b"\x1b[1\xc3\xa9mabc",
        b"\x1b[1 \xc3\xa9mabc",
        b"\x1b[1?\xc3\xa9mabc",
    ] {
        assert_eq!(
            log(input),
            [Event::Print('\u{e9}'), ascii("mabc")],
            "{input:?}"
        );
    }
}

#[test]
fn a_dcs_header_with_a_byte_at_or_above_0x80_is_consumed_to_its_st() {
    // DcsEntry, DcsParam and DcsIntermediate: nothing is hooked, and the string is swallowed up to ST.
    for input in [
        &b"\x1bP\xc3\xa9qdata\x1b\\abc"[..],
        b"\x1bP1\xc3\xa9qdata\x1b\\abc",
        b"\x1bP1$\xc3\xa9qdata\x1b\\abc",
    ] {
        assert_eq!(log(input), [esc("", '\\'), ascii("abc")], "{input:?}");
    }
}

#[test]
fn esc_then_a_lone_continuation_byte_is_one_replacement() {
    assert_eq!(
        log(b"\x1b\x80abc"),
        [Event::Print(char::REPLACEMENT_CHARACTER), ascii("abc")]
    );
}

#[test]
fn esc_then_a_four_byte_character_prints_it() {
    assert_eq!(
        log(b"\x1b\xf0\x9f\x98\x80abc"),
        [Event::Print('\u{1F600}'), ascii("abc")]
    );
}

#[test]
fn esc_then_a_cut_character_then_esc_replaces_and_restarts() {
    assert_eq!(
        log(b"\x1b\xc3\x1b7"),
        [Event::Print(char::REPLACEMENT_CHARACTER), esc("", '7')]
    );
}

#[test]
fn esc_ending_an_osc_or_dcs_then_a_non_ascii_byte_prints_it() {
    assert_eq!(
        log(b"\x1b]0;t\x1b\xc3\xa9abc"),
        [Event::Print('\u{e9}'), ascii("abc")]
    );
    assert_eq!(
        log(b"\x1bPqa\x1b\xc3\xa9abc"),
        [
            Event::Hook(header(None, &[], "", 'q')),
            Event::Put(b'a'),
            Event::Unhook(StringEnd::Aborted),
            Event::Print('\u{e9}'),
            ascii("abc"),
        ]
    );
}

#[test]
fn hostile_input_is_bounded() {
    let mut input = b"\x1b[".to_vec();
    input.extend_from_slice(&b";".repeat(100_000));
    input.push(b'm');
    let events = log(&input);
    assert_eq!(events.len(), 1);
    let Event::Csi(seq) = &events[0] else {
        panic!("expected a CSI");
    };
    assert_eq!(seq.params.len(), 32);

    let long = format!("\x1b[{}m", "1".repeat(40));
    assert_eq!(
        log(long.as_bytes()),
        [Event::Csi(header(None, &[&[65535]], "", 'm'))]
    );

    let mut parser = Parser::new();
    let mut huge = b"\x1b]0;".to_vec();
    huge.extend(std::iter::repeat_n(b'a', 10 << 20));
    huge.push(0x07);
    let mut sink = Log::default();
    parser.advance(&huge, &mut sink);
    assert!(matches!(sink.0.as_slice(), [Event::Osc(data, true)] if data.len() == MAX_OSC_BYTES));
    assert!(parser.osc.capacity() <= 4096, "{}", parser.osc.capacity());
}

#[test]
fn invalid_utf8_runs_take_linear_time() {
    const LEN: usize = 10 << 20;
    let mut sink = Log::default();
    let mut parser = Parser::new();
    parser.advance(&vec![0xFF; LEN], &mut sink);
    assert_eq!(sink.0.len(), LEN);

    let mut sink = Log::default();
    let mut parser = Parser::new();
    parser.advance(&b"a\xff".repeat(LEN / 2), &mut sink);
    assert!(sink.0.len() >= LEN / 2);
}

/// Inputs that leave the parser in each state the table can rest in, with something held there where it can be.
fn unfinished() -> Vec<(Vec<u8>, table::State)> {
    use table::State as S;
    let full = "1;".repeat(params::MAX_PARAMS);
    let mut truncated = b"\x1b]2;".to_vec();
    truncated.resize(2 + MAX_OSC_BYTES + 5, b'a');
    let mut at_cap = b"\x1b]2;".to_vec();
    at_cap.resize(2 + MAX_OSC_BYTES, b'a');
    let fixtures: Vec<(&[u8], S)> = vec![
        (b"", S::Ground),
        (b"abc", S::Ground),
        (b"\xc3", S::Ground),
        (b"\xe4", S::Ground),
        (b"\xe4\xb8", S::Ground),
        (b"\xe0\xa0", S::Ground),
        (b"\xed\x9f", S::Ground),
        (b"\xf0", S::Ground),
        (b"\xf0\x9f", S::Ground),
        (b"\xf0\x9f\x98", S::Ground),
        (b"\xf4\x8f\xbf", S::Ground),
        (b"\x1b\xe4\xb8", S::Ground),
        (b"\x1b[1\xe4", S::Ground),
        (b"\x1b[1;2m", S::Ground),
        (b"\x1b", S::Escape),
        (b"\x1b[1;2\x1b", S::Escape),
        (b"\x1b]2;t\x1b\x1b", S::Escape),
        (b"\x1b(", S::EscapeIntermediate),
        (b"\x1b((", S::EscapeIntermediate),
        (b"\x1b(((", S::EscapeIntermediate),
        (b"\x1b", S::Escape),
        (b"\x1b[", S::CsiEntry),
        (b"\x1b[\n", S::CsiEntry),
        (b"\x1b[1;", S::CsiParam),
        (b"\x1b[?", S::CsiParam),
        (b"\x1b[>4;", S::CsiParam),
        (b"\x1b[0", S::CsiParam),
        (b"\x1b[38:2::1:2", S::CsiParam),
        (b"\x1b[38:", S::CsiParam),
        (b"\x1b[99999", S::CsiParam),
        (b"\x1b[!", S::CsiIntermediate),
        (b"\x1b[2 ", S::CsiIntermediate),
        (b"\x1b[?1;2$", S::CsiIntermediate),
        (b"\x1b[1;   ", S::CsiIntermediate),
        (b"\x1b[1?", S::CsiIgnore),
        (b"\x1b[ 1", S::CsiIgnore),
        (b"\x1bP", S::DcsEntry),
        (b"\x1bP=", S::DcsParam),
        (b"\x1bP=1", S::DcsParam),
        (b"\x1bP1;2:3;", S::DcsParam),
        (b"\x1bP$", S::DcsIntermediate),
        (b"\x1bP=1 ", S::DcsIntermediate),
        (b"\x1bP1   ", S::DcsIntermediate),
        (b"\x1bP=1s", S::DcsPassthrough),
        (b"\x1bP=2sdata", S::DcsPassthrough),
        (b"\x1bP1;2;s", S::DcsPassthrough),
        (b"\x1bP>1:5;2$tdata\x07", S::DcsPassthrough),
        (b"\x1bPq#0", S::DcsPassthrough),
        (b"\x1bP=1?", S::DcsIgnore),
        (b"\x1bP1   s", S::DcsIgnore),
        (b"\x1bP\xe4", S::DcsIgnore),
        (b"\x1b]", S::OscString),
        (b"\x1b]2;par", S::OscString),
        (b"\x1b]2;t\xc3\x7f", S::OscString),
        (b"\x1b]2;title\x1b", S::OscEsc),
        (b"\x1b]52;c;\x01", S::OscString),
        (b"\x1b]05\x012;c;\x1b", S::OscEsc),
        (b"\x1bP=1sdata\x1b", S::DcsEsc),
        (b"\x1bPq\x1b", S::DcsEsc),
        (b"\x1bX", S::SosPmApcString),
        (b"\x1b^ab", S::SosPmApcString),
        (b"\x1b_abc", S::SosPmApcString),
    ];
    let mut fixtures: Vec<(Vec<u8>, S)> = fixtures
        .into_iter()
        .map(|(input, state)| (input.to_vec(), state))
        .collect();
    for params in [
        full.clone(),
        format!("{full}5"),
        format!("{full};;"),
        "1:".repeat(40),
    ] {
        fixtures.push((format!("\x1b[{params}").into_bytes(), S::CsiParam));
    }
    fixtures.push((format!("\x1bP{full}5").into_bytes(), S::DcsParam));
    fixtures.push((truncated.clone(), S::OscString));
    fixtures.push((at_cap, S::OscString));
    truncated.push(ESC);
    fixtures.push((truncated, S::OscEsc));
    fixtures
}

/// Feeds `bytes` to a fresh parser and returns it.
fn parsed(bytes: &[u8]) -> Parser {
    let mut parser = Parser::new();
    parser.advance(bytes, &mut Log::default());
    parser
}

#[test]
fn filtered_controls_cannot_form_a_clipboard_clear() {
    for input in [b"\x1b]52;c;\x01".as_slice(), b"\x1b]05\x012;c;"] {
        assert!(parsed(input).osc.is_truncated());
    }
}

fn pending(parser: &Parser) -> Vec<u8> {
    let mut out = Vec::new();
    parser.pending_bytes(&mut out, &[]);
    out
}

/// What of `parser` the rest of its sequence can still read: the decoder at Ground, the intermediates in an ESC
/// sequence, the whole header in a CSI or DCS one, the buffer in an OSC string; nothing in an ignore state.
fn held(parser: &Parser) -> String {
    use table::State as S;
    match parser.state {
        S::Ground => format!("{:?}", parser.utf8),
        S::Escape | S::EscapeIntermediate => format!("{:?}", parser.intermediates),
        S::CsiEntry
        | S::CsiParam
        | S::CsiIntermediate
        | S::DcsEntry
        | S::DcsParam
        | S::DcsIntermediate => {
            format!(
                "{:?} {:?} {:?}",
                parser.params, parser.marker, parser.intermediates
            )
        }
        // The header was dispatched: its parameters are finished and read no more.
        S::DcsPassthrough | S::DcsEsc => format!(
            "{:?} {:?} {:?} {}",
            parser.params.iter().collect::<Vec<_>>(),
            parser.marker,
            parser.intermediates,
            char::from(parser.dcs_final)
        ),
        S::OscString | S::OscEsc => format!(
            "{} bytes {:?}, truncated {}",
            parser.osc.data().len(),
            parser.osc.data().get(..64),
            parser.osc.is_truncated()
        ),
        S::CsiIgnore | S::DcsIgnore | S::SosPmApcString => String::new(),
    }
}

#[test]
fn pending_bytes_bring_a_fresh_parser_to_every_state() {
    let fixtures = unfinished();
    let mut states: Vec<table::State> = Vec::new();
    for (input, state) in &fixtures {
        let source = parsed(input);
        let shown = input.get(..40).unwrap_or(input).escape_ascii();
        assert_eq!(source.state, *state, "the fixture {shown}");
        let written = pending(&source);
        let target = parsed(&written);
        assert_eq!(target.state, source.state, "{shown}");
        assert_eq!(held(&target), held(&source), "{shown}");
        assert_eq!(pending(&target), written, "{shown}");
        if !states.contains(state) {
            states.push(*state);
        }
    }
    assert_eq!(states.len(), 16, "every state is covered: {states:?}");
}

#[test]
fn the_rest_of_a_sequence_finishes_it_the_same_after_pending_bytes() {
    let rests: [&[u8]; 16] = [
        b"",
        b"m",
        b"5;2:3mX",
        b":3mX",
        b" qX",
        b"<5mX",
        b"0X",
        b"s\x1b\\X",
        b"data\x1b\\X",
        b"\x1b\\X",
        b"\\X",
        b"\x07X",
        b"\xad\x80X",
        b"\x18X",
        b"\x1bXa\x1b\\b",
        b"\x1b[mX",
    ];
    for (input, _) in unfinished() {
        let written = pending(&parsed(&input));
        for rest in rests {
            let mut source = parsed(&input);
            let mut target = parsed(&written);
            let (mut want, mut got) = (Log::default(), Log::default());
            source.advance(rest, &mut want);
            target.advance(rest, &mut got);
            let shown = input.get(..40).unwrap_or(&input).escape_ascii();
            assert_eq!(got.0, want.0, "{shown} then {}", rest.escape_ascii());
            assert_eq!(
                pending(&target),
                pending(&source),
                "{shown} then {}",
                rest.escape_ascii()
            );
        }
    }
}

#[test]
fn graphics_apc_is_atomic_across_every_split() {
    let body = "a=q,i=13,s=1,v=1,f=24;AQID";
    let input = format!("\x1b_G{body}\x1b\\X");
    for offset in 0..=input.len() {
        let mut parser = Parser::new();
        let mut log = Log::default();
        let (head, tail) = input.as_bytes().split_at(offset);
        parser.advance(head, &mut log);
        parser.advance(tail, &mut log);
        assert_eq!(
            log.0,
            [Event::Graphics(body.as_bytes().to_vec()), ascii("X")]
        );
    }
}

#[test]
fn graphics_requires_the_apc_introducer_and_st() {
    for head in ["\x1b^G", "\x1bXG", "\x1b_xG", "\x1b_Gbad\x1b_G"] {
        let events = log(format!("{head}broken\x1b[5nX").as_bytes());
        assert_eq!(
            events,
            [Event::Csi(header(None, &[&[5]], "", 'n')), ascii("X")]
        );
    }
    for cancel in [0x18, 0x1a] {
        assert_eq!(
            log(&[ESC, b'_', b'G', b'a', cancel, b'X']),
            [Event::Execute(cancel), ascii("X")]
        );
    }
    let large = format!("\x1b_G{}\x1b\\X", "A".repeat(8193));
    assert_eq!(log(large.as_bytes()), [ascii("X")]);
}

#[test]
fn graphics_control_bytes_cannot_join_two_fragments() {
    for control in [0x07, 0x7f] {
        let input = [ESC, b'_', b'G', b'a', control, b'b', ESC, b'\\', b'Z'];
        let mut expected = Vec::new();
        if control == BEL {
            expected.push(Event::Execute(BEL));
        }
        expected.push(ascii("Z"));
        assert_eq!(log(&input), expected);
    }
}

#[test]
fn pending_graphics_esc_survives_handoff() {
    for prefix in [
        "\x1b_Gi=1;AQID",
        "\x1b_Gi=1;AQID\x1b",
        "\x1b_",
        "\x1b_?",
        "\x1b^",
    ] {
        for suffix in ["\\X", "Gq=1;AQID\x1b\\X", "\x1b[5nX", "\x18X", "\x1aX"] {
            let mut parser = parsed(prefix.as_bytes());
            let mut handed = parsed(&pending(&parser));
            let (mut original, mut target) = (Log::default(), Log::default());
            parser.advance(suffix.as_bytes(), &mut original);
            handed.advance(suffix.as_bytes(), &mut target);
            assert_eq!(original.0, target.0, "{prefix:?} + {suffix:?}");
        }
    }
}

#[test]
fn clipboard_and_inline_file_budgets_do_not_overlap() {
    let max = MAX_OSC_BYTES.div_ceil(3) * 4;
    for (prefix, limit) in [
        ("52;c;", max + 5),
        ("52;;", max + 4),
        ("52;p;", MAX_OSC_BYTES),
        ("1337;FilePart=", MAX_OSC_BYTES),
        ("1337;File=inline=0:", MAX_OSC_BYTES),
        ("1337;File=inline=1:", max + 6),
    ] {
        let mut osc = osc::OscBuffer::new();
        for &byte in prefix.as_bytes() {
            osc.push(byte);
        }
        for _ in prefix.len()..limit {
            osc.push(b'A');
        }
        assert!(!osc.is_truncated(), "{prefix}");
        osc.push(b'A');
        assert_eq!(
            osc.is_truncated(),
            prefix != "1337;File=inline=1:",
            "{prefix}"
        );
    }
}

#[test]
fn st_ends_a_valid_clipboard_value_and_filtered_controls_invalidate_images() {
    assert_eq!(log(b"\x1b]52;c;YQ==\x1b\\"), [osc("52;c;YQ==")]);
    assert!(parsed(b"\x1b]1337;FilePart=A\x01A").osc.is_truncated());
}

#[test]
fn handoff_keeps_dcs_queries_but_drops_graphics_before_a_pending_escape() {
    for (input, dcs) in [
        (b"\x1bP$qm\x1b".as_slice(), b"m".as_slice()),
        (b"\x1bP+q436f\x1b", b"436f"),
    ] {
        let mut bytes = Vec::new();
        parsed(input).handoff(&mut bytes, dcs);
        assert_eq!(bytes, input);
    }
    for head in [b"\x1bPq".as_slice(), b"\x1b_G", b"\x1b]1337;FilePart="] {
        let mut bytes = Vec::new();
        parsed(&[head, b"ABC\x1b"].concat()).handoff(&mut bytes, &[]);
        assert!(!bytes.windows(3).any(|part| part == b"ABC"));
        let mut log = Log::default();
        parsed(&bytes).advance(b"\\X", &mut log);
        if head.starts_with(b"\x1b]") {
            assert_eq!(log.0, [osc("?"), ascii("X")]);
        } else {
            assert_eq!(log.0, [ascii("X")]);
        }
    }
}
