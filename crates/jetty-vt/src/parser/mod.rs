//! The byte parser: a table-driven state machine over UTF-8 text, control sequences and strings.

mod osc;
mod params;
mod table;
mod utf8;

pub(crate) use params::Params;

use utf8::{Utf8, Utf8Step};

#[cfg(test)]
mod tests;

/// The longest OSC string kept, in bytes; the rest is consumed and flagged.
pub(crate) const MAX_OSC_BYTES: usize = 1 << 20;

/// How a DCS string ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StringEnd {
    /// The string terminator.
    St,
    /// CAN, SUB or an ESC that did not start an ST.
    Aborted,
}

/// A CSI sequence or a DCS header.
#[derive(Debug)]
pub(crate) struct Sequence<'a> {
    pub(crate) params: &'a Params,
    /// `<`, `=`, `>` or `?` when the parameters started with one.
    pub(crate) marker: Option<u8>,
    /// At most two bytes in 0x20..=0x2F.
    pub(crate) intermediates: &'a [u8],
    pub(crate) final_byte: u8,
}

/// What the parser reports; implemented by the dispatcher.
pub(crate) trait Perform {
    /// A decoded non-ASCII character, or U+FFFD.
    fn print(&mut self, c: char);
    /// A run of bytes in 0x20..=0x7E; never empty.
    fn print_ascii(&mut self, run: &[u8]);
    /// A C0 control; CAN and SUB arrive here after they cancelled a sequence.
    fn execute(&mut self, byte: u8);
    fn esc_dispatch(&mut self, intermediates: &[u8], byte: u8);
    fn csi_dispatch(&mut self, seq: &Sequence<'_>);
    /// `data` is the whole string, number included; `truncated` when it passed [`MAX_OSC_BYTES`].
    fn osc_dispatch(&mut self, data: &[u8], truncated: bool);
    fn dcs_hook(&mut self, header: &Sequence<'_>);
    fn dcs_put(&mut self, byte: u8);
    fn dcs_unhook(&mut self, end: StringEnd);
}

/// The intermediate bytes of the sequence being read: two are kept, a third marks it ignorable.
#[derive(Debug)]
struct Intermediates {
    bytes: [u8; 2],
    len: u8,
    overflowed: bool,
}

impl Intermediates {
    const fn new() -> Self {
        Self {
            bytes: [0; 2],
            len: 0,
            overflowed: false,
        }
    }

    fn push(&mut self, byte: u8) {
        match self.bytes.get_mut(usize::from(self.len)) {
            Some(slot) => {
                *slot = byte;
                self.len += 1;
            }
            None => self.overflowed = true,
        }
    }

    fn as_slice(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }

    /// Appends the bytes that collect these intermediates: the two kept, and one more when a third overflowed them
    /// (which one does not matter: it is not kept).
    fn pending_bytes(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(self.as_slice());
        if self.overflowed {
            out.push(b' ');
        }
    }
}

/// Turns bytes into [`Perform`] calls. Feed it any chunking of the stream; it keeps its place between calls.
#[derive(Debug)]
pub(crate) struct Parser {
    state: table::State,
    utf8: Utf8,
    params: Params,
    marker: Option<u8>,
    intermediates: Intermediates,
    osc: osc::OscBuffer,
    /// The final byte of the DCS header that was hooked, so [`pending_bytes`](Self::pending_bytes) can write the
    /// header again; set once per DCS, read only when written.
    dcs_final: u8,
}

impl Parser {
    #[must_use]
    pub(crate) const fn new() -> Self {
        Self {
            state: table::State::Ground,
            utf8: Utf8::new(),
            params: Params::new(),
            marker: None,
            intermediates: Intermediates::new(),
            osc: osc::OscBuffer::new(),
            dcs_final: 0,
        }
    }

    /// Parses `bytes`, calling `performer` for each action.
    pub(crate) fn advance<P: Perform>(&mut self, bytes: &[u8], performer: &mut P) {
        let mut rest = bytes;
        while let Some((&byte, tail)) = rest.split_first() {
            if self.state == table::State::Ground && !self.utf8.is_pending() && is_text(byte) {
                rest = self.ground_run(rest, performer);
            } else {
                self.step(byte, performer);
                rest = tail;
            }
        }
    }

    /// Prints the text at the start of `bytes` (Ground, no partial UTF-8, `bytes[0]` is text) and returns the rest.
    ///
    /// The run up to the next control is decoded in one pass: valid text goes out whole, each invalid sequence
    /// becomes one U+FFFD, and a sequence cut off by the end of the run is left to the incremental decoder.
    fn ground_run<'b, P: Perform>(&mut self, bytes: &'b [u8], performer: &mut P) -> &'b [u8] {
        let end = bytes
            .iter()
            .position(|&b| !is_text(b))
            .unwrap_or(bytes.len());
        let (mut run, rest) = bytes.split_at(end);
        while !run.is_empty() {
            match std::str::from_utf8(run) {
                Ok(text) => {
                    print_text(text, performer);
                    break;
                }
                Err(error) => {
                    let (valid, tail) = run.split_at(error.valid_up_to());
                    if let Ok(text) = std::str::from_utf8(valid) {
                        print_text(text, performer);
                    }
                    let Some(len) = error.error_len() else {
                        for &byte in tail {
                            self.step(byte, performer);
                        }
                        break;
                    };
                    performer.print(char::REPLACEMENT_CHARACTER);
                    run = &tail[len..];
                }
            }
        }
        rest
    }

    /// Runs one byte through the table.
    fn step<P: Perform>(&mut self, byte: u8, performer: &mut P) {
        if self.state == table::State::Ground && self.utf8.is_pending() {
            if is_text(byte) {
                self.utf8_byte(byte, performer);
                return;
            }
            self.utf8.reset();
            performer.print(char::REPLACEMENT_CHARACTER);
        }
        loop {
            let transition = table::lookup(self.state, byte);
            let mut next = transition.next();
            let mut again = false;
            match transition.action() {
                table::Action::Ignore => {}
                table::Action::Execute => performer.execute(byte),
                table::Action::Utf8 => self.utf8_byte(byte, performer),
                table::Action::Collect => self.intermediates.push(byte),
                table::Action::Param => self.params.digit(byte - b'0'),
                table::Action::Separator => self.params.separator(),
                table::Action::SubSeparator => self.params.sub_separator(),
                table::Action::Marker => self.marker = Some(byte),
                table::Action::EscDispatch => {
                    if !self.intermediates.overflowed {
                        performer.esc_dispatch(self.intermediates.as_slice(), byte);
                    }
                }
                table::Action::CsiDispatch => {
                    self.params.finish();
                    if !self.intermediates.overflowed {
                        performer.csi_dispatch(&self.sequence(byte));
                    }
                }
                table::Action::Hook => {
                    self.params.finish();
                    self.dcs_final = byte;
                    if self.intermediates.overflowed {
                        next = table::State::DcsIgnore;
                    } else {
                        performer.dcs_hook(&self.sequence(byte));
                    }
                }
                table::Action::Put => {
                    if self.state == table::State::OscString {
                        self.osc.push(byte);
                    } else {
                        performer.dcs_put(byte);
                        // As in xterm, a BEL inside a DCS is data for the consumer and also rings the bell.
                        if byte == BEL {
                            performer.execute(byte);
                        }
                    }
                }
                table::Action::EndString => self.end_string(StringEnd::St, performer),
                table::Action::Cancel => {
                    self.end_string(StringEnd::Aborted, performer);
                    performer.execute(byte);
                }
                table::Action::Reread => {
                    self.end_string(StringEnd::Aborted, performer);
                    again = true;
                }
            }
            if next != self.state || byte == ESC {
                self.enter(next);
            }
            self.state = next;
            if !again {
                return;
            }
        }
    }

    fn sequence(&self, final_byte: u8) -> Sequence<'_> {
        Sequence {
            params: &self.params,
            marker: self.marker,
            intermediates: self.intermediates.as_slice(),
            final_byte,
        }
    }

    /// Finishes the string being read, if any: an OSC is dispatched on [`StringEnd::St`] and dropped otherwise; a
    /// hooked DCS is unhooked.
    fn end_string<P: Perform>(&mut self, end: StringEnd, performer: &mut P) {
        match self.state {
            table::State::OscString | table::State::OscEsc => {
                if end == StringEnd::St {
                    performer.osc_dispatch(self.osc.data(), self.osc.is_truncated());
                }
                self.osc.finish();
            }
            table::State::DcsPassthrough | table::State::DcsEsc => performer.dcs_unhook(end),
            _ => {}
        }
    }

    /// What entering `state` resets.
    fn enter(&mut self, state: table::State) {
        match state {
            table::State::Escape | table::State::CsiEntry | table::State::DcsEntry => {
                self.params.clear();
                self.marker = None;
                self.intermediates = Intermediates::new();
            }
            table::State::OscString => self.osc.clear(),
            _ => {}
        }
    }

    fn utf8_byte<P: Perform>(&mut self, byte: u8, performer: &mut P) {
        let mut step = self.utf8.push(byte);
        if step == Utf8Step::InvalidRetry {
            performer.print(char::REPLACEMENT_CHARACTER);
            step = self.utf8.push(byte);
        }
        match step {
            Utf8Step::Char(c) if c.is_ascii() => performer.print_ascii(std::slice::from_ref(&byte)),
            Utf8Step::Char(c) => performer.print(c),
            Utf8Step::Invalid | Utf8Step::InvalidRetry => {
                performer.print(char::REPLACEMENT_CHARACTER);
            }
            Utf8Step::Pending => {}
        }
    }
}

impl Parser {
    /// Appends the bytes that bring a fresh parser to this one's place, so the rest of a sequence, string or
    /// character it has begun finishes there as here; nothing at rest. It reads what the parser holds already (the
    /// partial character, an ESC sequence's intermediates, a CSI or DCS header, an OSC string), and runs only when
    /// called.
    ///
    /// The ignore states and SOS, PM and APC hold nothing, so any bytes the table sends there will do. A hooked DCS
    /// writes its header, whose final byte hooks the same row; its data was discarded. An OSC cut at
    /// [`MAX_OSC_BYTES`] writes the bytes kept and one more, which is dropped and cuts the target's too.
    pub(crate) fn pending_bytes(&self, out: &mut Vec<u8>) {
        use table::State as S;
        match self.state {
            S::Ground => self.utf8.pending_bytes(out),
            S::Escape | S::EscapeIntermediate => {
                out.push(ESC);
                self.intermediates.pending_bytes(out);
            }
            S::CsiEntry | S::CsiParam | S::CsiIntermediate => self.header_bytes(b'[', out),
            // A marker after a parameter.
            S::CsiIgnore => out.extend_from_slice(b"\x1b[0?"),
            S::DcsEntry | S::DcsParam | S::DcsIntermediate => self.header_bytes(b'P', out),
            S::DcsPassthrough | S::DcsEsc => {
                self.header_bytes(b'P', out);
                out.push(self.dcs_final);
            }
            S::DcsIgnore => out.extend_from_slice(b"\x1bP0?"),
            S::OscString | S::OscEsc => {
                out.extend_from_slice(b"\x1b]");
                out.extend_from_slice(self.osc.data());
                if self.osc.is_truncated() {
                    out.push(b' ');
                }
            }
            S::SosPmApcString => out.extend_from_slice(b"\x1b_"),
        }
        if matches!(self.state, S::OscEsc | S::DcsEsc) {
            out.push(ESC);
        }
    }

    /// Appends `ESC introducer`, then the marker, parameters and intermediates collected so far.
    fn header_bytes(&self, introducer: u8, out: &mut Vec<u8>) {
        out.extend_from_slice(&[ESC, introducer]);
        out.extend(self.marker);
        self.params.pending_bytes(out);
        self.intermediates.pending_bytes(out);
    }
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
impl Parser {
    /// The bytes of the sequence, string or character not finished, as a state round trip compares them.
    pub(crate) fn observe(&self) -> Vec<u8> {
        // Every field is read by `pending_bytes`, which writes what of each a fresh parser can be brought to.
        let Self {
            state: _,
            utf8: _,
            params: _,
            marker: _,
            intermediates: _,
            osc: _,
            dcs_final: _,
        } = self;
        let mut out = Vec::new();
        self.pending_bytes(&mut out);
        out
    }
}

const ESC: u8 = 0x1B;
const BEL: u8 = 0x07;

/// Whether Ground treats the byte as text: printable ASCII, or any byte of a UTF-8 sequence.
const fn is_text(byte: u8) -> bool {
    byte >= 0x20 && byte != 0x7F
}

/// Prints text that holds no control character: ASCII runs in bulk, the rest by character.
fn print_text<P: Perform>(text: &str, performer: &mut P) {
    let mut rest = text;
    while !rest.is_empty() {
        let ascii = rest.bytes().take_while(u8::is_ascii).count();
        let (run, tail) = rest.split_at(ascii);
        if !run.is_empty() {
            performer.print_ascii(run.as_bytes());
        }
        let Some(c) = tail.chars().next() else { break };
        performer.print(c);
        rest = &tail[c.len_utf8()..];
    }
}
