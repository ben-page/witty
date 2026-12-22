//! The notification policy: OSC 9 (iTerm2), OSC 777 (urxvt `notify`) and OSC 99 (kitty, the
//! title/body subset) as the engine delivers them, turned into [`TerminalNotification`]s.
//!
//! Text that is not valid UTF-8 is replaced lossily (a character, or a base64 group, cut between
//! OSC 99 chunks is joined first); [`TerminalNotification::new`] then strips control characters
//! and caps it.

use std::borrow::Cow;

use witty_core::{
    MAX_NOTIFY_BODY, MAX_NOTIFY_TITLE, NotifySource, Occasion, TerminalNotification, Urgency,
};

use crate::decode::{base64_decode, is_base64_char};

/// The most OSC 99 ids with chunks pending per terminal; opening another drops the oldest.
const MAX_PENDING: usize = 4;
/// The longest OSC 99 id.
const MAX_OSC99_ID_BYTES: usize = 64;

/// Return only capabilities the tray implements. In particular it treats
/// unfocused and invisible alike. Never reflect arbitrary metadata into a PTY.
/// See <https://sw.kovidgoyal.net/kitty/desktop-notifications/#querying-for-support>.
pub(crate) fn support_reply(meta: &[u8]) -> Option<Vec<u8>> {
    let id = meta
        .strip_prefix(b"p=?:i=")
        .or_else(|| meta.strip_prefix(b"i=")?.strip_suffix(b":p=?"))?;
    if id.is_empty()
        || id.len() > MAX_OSC99_ID_BYTES
        || !id
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"_-+.".contains(b))
    {
        return None;
    }
    Some(
        [
            b"\x1b]99;i=".as_slice(),
            id,
            b":p=?;p=title,body:o=always:u=0,1,2\x1b\\",
        ]
        .concat(),
    )
}

/// An OSC 9 notification with `body`. The engine has already split off `ConEmu` commands.
pub(crate) fn osc9(body: &[u8]) -> Option<TerminalNotification> {
    TerminalNotification::new(NotifySource::Osc9, None, &lossy(body), None, None)
}

/// An OSC 777 `notify` notification.
pub(crate) fn osc777(title: &[u8], body: &[u8]) -> Option<TerminalNotification> {
    TerminalNotification::new(
        NotifySource::Osc777,
        Some(&lossy(title)),
        &lossy(body),
        None,
        None,
    )
}

/// Which part of a notification an OSC 99 chunk carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Title,
    Body,
    /// A payload type that belongs to a notification but adds no text (`icon`, `buttons`, or one
    /// not known yet); its other keys still apply.
    Unused,
}

/// One OSC 99 chunk's metadata.
#[derive(Debug)]
struct Osc99Chunk<'a> {
    id: &'a [u8],
    done: bool,
    part: Part,
    base64: bool,
    /// The raw `u` value, when the chunk set one.
    urgency: Option<&'a [u8]>,
    /// The raw `o` value, when the chunk set one.
    occasion: Option<&'a [u8]>,
}

impl<'a> Osc99Chunk<'a> {
    /// Parses `k=v:k=v`; `None` when the chunk is a control (`close`, `alive`, `?`) or its id is
    /// too long. An unknown payload type is [`Part::Unused`].
    fn parse(meta: &'a [u8]) -> Option<Self> {
        let mut chunk = Osc99Chunk {
            id: b"",
            done: true,
            part: Part::Title,
            base64: false,
            urgency: None,
            occasion: None,
        };
        for pair in meta.split(|&b| b == b':').filter(|p| !p.is_empty()) {
            let Some(eq) = pair.iter().position(|&b| b == b'=') else {
                continue;
            };
            let (key, value) = (&pair[..eq], &pair[eq + 1..]);
            match key {
                b"i" => chunk.id = value,
                b"d" => chunk.done = value != b"0",
                b"p" => {
                    chunk.part = match value {
                        b"title" => Part::Title,
                        b"body" => Part::Body,
                        b"close" | b"alive" | b"?" => return None,
                        // Icon, buttons and any type not known yet: no text, other keys apply.
                        _ => Part::Unused,
                    }
                }
                b"e" => chunk.base64 = value == b"1",
                b"u" => chunk.urgency = Some(value),
                b"o" => chunk.occasion = Some(value),
                _ => {}
            }
        }
        (chunk.id.len() <= MAX_OSC99_ID_BYTES).then_some(chunk)
    }
}

/// An OSC 99 id whose chunks are still arriving. Text is kept sanitised and capped, so chunks
/// cannot grow memory past the final event's size.
#[derive(Debug)]
struct Pending {
    id: Vec<u8>,
    title: PartText,
    body: PartText,
    urgency: Option<Urgency>,
    occasion: Option<Occasion>,
}

impl Default for Pending {
    fn default() -> Self {
        Self {
            id: Vec::new(),
            title: PartText::new(MAX_NOTIFY_TITLE),
            body: PartText::new(MAX_NOTIFY_BODY),
            urgency: None,
            occasion: None,
        }
    }
}

impl Pending {
    fn new(id: &[u8]) -> Self {
        Self {
            id: id.to_vec(),
            ..Self::default()
        }
    }

    /// The text of `part`; `None` for [`Part::Unused`].
    fn part(&self, part: Part) -> Option<&PartText> {
        match part {
            Part::Title => Some(&self.title),
            Part::Body => Some(&self.body),
            Part::Unused => None,
        }
    }

    /// The text of `part`; `None` for [`Part::Unused`].
    fn part_mut(&mut self, part: Part) -> Option<&mut PartText> {
        match part {
            Part::Title => Some(&mut self.title),
            Part::Body => Some(&mut self.body),
            Part::Unused => None,
        }
    }

    /// Adds a chunk's decoded `data` to its part, and `base64`, the characters of a group it cut,
    /// as the part's base64 carry. The part's bytes decode as one stream: a character cut at the
    /// end of a non-final chunk (`chunk.done` false) waits for the next. An unencoded chunk
    /// flushes the part's carried base64 group first.
    fn add(&mut self, chunk: &Osc99Chunk<'_>, data: &[u8], base64: Base64Carry) {
        if let Some(text) = self.part_mut(chunk.part) {
            if !chunk.base64 {
                text.flush_base64();
            }
            text.push(data, chunk.done);
            text.base64 = base64;
        }
        // The last value given wins, an unknown one included.
        if let Some(u) = chunk.urgency {
            self.urgency = parse_urgency(u);
        }
        if let Some(o) = chunk.occasion {
            self.occasion = parse_occasion(o);
        }
    }

    /// The most decoded bytes a chunk of `part` can still contribute (see [`PartText::room`]).
    fn room(&self, part: Part) -> usize {
        self.part(part).map_or(0, PartText::room)
    }

    fn finish(mut self) -> Option<TerminalNotification> {
        self.title.finish();
        self.body.finish();
        TerminalNotification::new(
            NotifySource::Osc99,
            Some(&self.title.text),
            &self.body.text,
            self.urgency,
            self.occasion,
        )
    }
}

/// One part's text (title or body) of a pending id, at most `max` characters, with the start of
/// a UTF-8 character and of a base64 group cut at the end of its last chunk. A carried base64
/// group is flushed as a final, unpadded one before an unencoded chunk and when the id completes.
#[derive(Debug)]
struct PartText {
    text: String,
    /// The characters in `text`.
    chars: usize,
    max: usize,
    utf8: Carry,
    base64: Base64Carry,
}

impl PartText {
    fn new(max: usize) -> Self {
        Self {
            text: String::new(),
            chars: 0,
            max,
            utf8: Carry::default(),
            base64: Base64Carry::default(),
        }
    }

    /// The most decoded bytes a chunk can still contribute: four per character that fits (the
    /// longest UTF-8 form), less the bytes already carried.
    fn room(&self) -> usize {
        ((self.max - self.chars) * 4).saturating_sub(self.utf8.len)
    }

    /// Decodes `data` after the carried UTF-8 bytes and appends it (see [`decode`]).
    fn push(&mut self, data: &[u8], last: bool) {
        let text = decode(&mut self.utf8, data, last);
        self.append(&text);
    }

    /// Appends `text` without control characters, keeping at most `max` characters.
    fn append(&mut self, text: &str) {
        for c in text.chars().filter(|c| !c.is_control()) {
            if self.chars >= self.max {
                break;
            }
            self.text.push(c);
            self.chars += 1;
        }
    }

    /// Decodes the carried base64 characters as a final, unpadded group into the text.
    fn flush_base64(&mut self) {
        if self.base64.len > 0 {
            let bytes = self.base64.decode_final();
            self.push(&bytes, false);
        }
    }

    /// Ends the text once the id completes: a base64 group still cut is flushed (its bytes may
    /// complete a cut character), then a character still cut is one U+FFFD.
    fn finish(&mut self) {
        self.flush_base64();
        if self.utf8.len > 0 {
            self.append("\u{fffd}");
        }
    }
}

fn parse_urgency(v: &[u8]) -> Option<Urgency> {
    match v {
        b"0" => Some(Urgency::Low),
        b"1" => Some(Urgency::Normal),
        b"2" => Some(Urgency::Critical),
        _ => None,
    }
}

fn parse_occasion(v: &[u8]) -> Option<Occasion> {
    match v {
        b"always" => Some(Occasion::Always),
        b"unfocused" => Some(Occasion::Unfocused),
        b"invisible" => Some(Occasion::Invisible),
        _ => None,
    }
}

/// The start of a UTF-8 character cut at the end of a chunk: at most 3 bytes.
#[derive(Debug, Default)]
struct Carry {
    bytes: [u8; 3],
    len: usize,
}

/// The length of the incomplete, so far valid, UTF-8 sequence that ends `data` (0 to 3).
fn incomplete_tail(data: &[u8]) -> usize {
    (1..=data.len().min(3))
        .rev()
        .find(|&n| {
            std::str::from_utf8(&data[data.len() - n..])
                .is_err_and(|e| e.valid_up_to() == 0 && e.error_len().is_none())
        })
        .unwrap_or(0)
}

/// Decodes `data` after the bytes `carry` holds. Unless `last`, a character cut at the end moves
/// into `carry`; a cut one still there at the last chunk, or broken by the next bytes, is one
/// U+FFFD. Allocates only when `carry` was not empty.
fn decode<'a>(carry: &mut Carry, data: &'a [u8], last: bool) -> Cow<'a, str> {
    fn run<'b>(carry: &mut Carry, data: &'b [u8], last: bool) -> Cow<'b, str> {
        let tail = if last { 0 } else { incomplete_tail(data) };
        let (whole, cut) = data.split_at(data.len() - tail);
        carry.bytes[..tail].copy_from_slice(cut);
        carry.len = tail;
        lossy(whole)
    }
    if carry.len == 0 {
        return run(carry, data, last);
    }
    let mut joined = Vec::with_capacity(carry.len + data.len());
    joined.extend_from_slice(&carry.bytes[..carry.len]);
    joined.extend_from_slice(data);
    Cow::Owned(run(carry, &joined, last).into_owned())
}

/// The characters of a base64 group cut at the end of a chunk: at most 3.
#[derive(Debug, Default)]
struct Base64Carry {
    chars: [u8; 3],
    len: usize,
}

impl Base64Carry {
    /// Decodes the characters held as a final, unpadded group and empties the carry: 2 or 3 give
    /// 1 or 2 bytes; 1, or a group that does not decode, gives none.
    fn decode_final(&mut self) -> Vec<u8> {
        let len = std::mem::take(&mut self.len);
        base64_decode(&self.chars[..len]).unwrap_or_default()
    }
}

/// Decodes base64 `data` after the characters `carry` holds, cut to the whole groups that decode
/// to at least `room` bytes (at most two more), so a character that fits is never split. Unless
/// `last` or the text has padding, the characters of a group cut at the end move into `carry`; a
/// text cut to the room ends on a whole group, so it carries nothing. `None` when invalid, which
/// empties `carry`. Allocates the join only when `carry` was not empty.
fn decode_base64(carry: &mut Base64Carry, data: &[u8], room: usize, last: bool) -> Option<Vec<u8>> {
    let joined;
    let text = if carry.len == 0 {
        data
    } else {
        joined = [&carry.chars[..carry.len], data].concat();
        &joined[..]
    };
    carry.len = 0;
    let text = &text[..(room.div_ceil(3) * 4).min(text.len())];
    let tail = if last || text.contains(&b'=') {
        0
    } else {
        text.len() % 4
    };
    let (whole, cut) = text.split_at(text.len() - tail);
    if !cut.iter().copied().all(is_base64_char) {
        return None;
    }
    let decoded = base64_decode(whole)?;
    carry.chars[..tail].copy_from_slice(cut);
    carry.len = tail;
    Some(decoded)
}

/// OSC 99 chunk assembly for one terminal.
#[derive(Debug, Default)]
pub(crate) struct Osc99 {
    /// Oldest-opened first; at most [`MAX_PENDING`].
    pending: Vec<Pending>,
}

impl Osc99 {
    /// Drops every pending id: the terminal was reset.
    pub(crate) fn clear(&mut self) {
        self.pending.clear();
    }

    /// Takes one chunk's `key=value` metadata and its payload; returns the notification once an
    /// id's last chunk (`d=1`, the default) arrives. An `icon` or `buttons` chunk adds no text, but
    /// its `d`, `u` and `o` apply, so a final one delivers the notification; so does one of a
    /// payload type not known yet. A character, or a base64 group, cut between two chunks of one
    /// part and id is joined; a group still cut is decoded as a final, unpadded one before an
    /// unencoded chunk of its part and when the id completes. An invalid base64 chunk is dropped
    /// and clears its part's carried group. Controls (`close`, `alive`, `?` queries) are ignored
    /// and never answered.
    pub(crate) fn feed(&mut self, metadata: &[u8], data: &[u8]) -> Option<TerminalNotification> {
        let chunk = Osc99Chunk::parse(metadata)?;
        let at = self.pending.iter().position(|p| p.id == chunk.id);
        let room = at.and_then(|i| self.pending.get(i)).map_or_else(
            || Pending::default().room(chunk.part),
            |p| p.room(chunk.part),
        );
        let decoded;
        let mut base64 = Base64Carry::default();
        let data = if chunk.base64 {
            // The part's carried characters lead; taken out, so an invalid chunk clears them.
            if let Some(text) = at
                .and_then(|i| self.pending.get_mut(i))
                .and_then(|p| p.part_mut(chunk.part))
            {
                base64 = std::mem::take(&mut text.base64);
            }
            // The character cap then trims what decodes past `room`.
            decoded = decode_base64(&mut base64, data, room, chunk.done)?;
            &decoded[..]
        } else {
            data
        };
        if !chunk.done {
            if let Some(p) = at.and_then(|i| self.pending.get_mut(i)) {
                p.add(&chunk, data, base64);
            } else {
                if self.pending.len() == MAX_PENDING {
                    self.pending.remove(0);
                }
                let mut p = Pending::new(chunk.id);
                p.add(&chunk, data, base64);
                self.pending.push(p);
            }
            return None;
        }
        // A last chunk with no pending id is a whole notification; it evicts nothing.
        let mut p = at.map_or_else(|| Pending::new(chunk.id), |i| self.pending.remove(i));
        p.add(&chunk, data, base64);
        p.finish()
    }
}

fn lossy(b: &[u8]) -> Cow<'_, str> {
    String::from_utf8_lossy(b)
}

#[cfg(test)]
mod tests;
