//! The notification policy: OSC 9 (iTerm2), OSC 777 (urxvt `notify`) and OSC 99 (kitty, the
//! title/body subset) as the engine delivers them, turned into [`TerminalNotification`]s.
//!
//! Text that is not valid UTF-8 is replaced lossily (a character cut between OSC 99 chunks is
//! joined first); [`TerminalNotification::new`] then strips control characters and caps it.

use std::borrow::Cow;

use jetty_core::{
    MAX_NOTIFY_BODY, MAX_NOTIFY_TITLE, NotifySource, Occasion, TerminalNotification, Urgency,
};

use crate::decode::base64_decode;

/// The most OSC 99 ids with chunks pending per terminal; opening another drops the oldest.
const MAX_PENDING: usize = 4;
/// The longest OSC 99 id.
const MAX_OSC99_ID_BYTES: usize = 64;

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
#[derive(Debug, Default)]
struct Pending {
    id: Vec<u8>,
    title: String,
    title_chars: usize,
    title_carry: Carry,
    body: String,
    body_chars: usize,
    body_carry: Carry,
    urgency: Option<Urgency>,
    occasion: Option<Occasion>,
}

impl Pending {
    fn new(id: &[u8]) -> Self {
        Self {
            id: id.to_vec(),
            ..Self::default()
        }
    }

    /// Adds a chunk's decoded `data` to its part. The part's bytes decode as one stream: a
    /// character cut at the end of a non-final chunk (`chunk.done` false) waits for the next.
    fn add(&mut self, chunk: &Osc99Chunk<'_>, data: &[u8]) {
        match chunk.part {
            Part::Title => append(
                &mut self.title,
                &mut self.title_chars,
                &decode(&mut self.title_carry, data, chunk.done),
                MAX_NOTIFY_TITLE,
            ),
            Part::Body => append(
                &mut self.body,
                &mut self.body_chars,
                &decode(&mut self.body_carry, data, chunk.done),
                MAX_NOTIFY_BODY,
            ),
            Part::Unused => {}
        }
        // The last value given wins, an unknown one included.
        if let Some(u) = chunk.urgency {
            self.urgency = parse_urgency(u);
        }
        if let Some(o) = chunk.occasion {
            self.occasion = parse_occasion(o);
        }
    }

    /// The most decoded bytes a chunk of `part` can still contribute: four per character that
    /// fits (the longest UTF-8 form), less the bytes already carried for that part.
    fn room(&self, part: Part) -> usize {
        let (chars, carried) = match part {
            Part::Title => (MAX_NOTIFY_TITLE - self.title_chars, self.title_carry.len),
            Part::Body => (MAX_NOTIFY_BODY - self.body_chars, self.body_carry.len),
            Part::Unused => (0, 0),
        };
        (chars * 4).saturating_sub(carried)
    }

    fn finish(mut self) -> Option<TerminalNotification> {
        // A character still cut when the id completes, in a part its last chunk did not carry.
        for (out, chars, carry, max) in [
            (
                &mut self.title,
                &mut self.title_chars,
                &self.title_carry,
                MAX_NOTIFY_TITLE,
            ),
            (
                &mut self.body,
                &mut self.body_chars,
                &self.body_carry,
                MAX_NOTIFY_BODY,
            ),
        ] {
            if carry.len > 0 {
                append(out, chars, "\u{fffd}", max);
            }
        }
        TerminalNotification::new(
            NotifySource::Osc99,
            Some(&self.title),
            &self.body,
            self.urgency,
            self.occasion,
        )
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

/// Appends `text` without control characters to `out`, keeping at most `max` characters.
fn append(out: &mut String, chars: &mut usize, text: &str, max: usize) {
    for c in text.chars().filter(|c| !c.is_control()) {
        if *chars >= max {
            break;
        }
        out.push(c);
        *chars += 1;
    }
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
    /// payload type not known yet. A character cut between two chunks of one part and id is joined.
    /// Controls (`close`, `alive`, `?` queries) are ignored and never answered.
    pub(crate) fn feed(&mut self, metadata: &[u8], data: &[u8]) -> Option<TerminalNotification> {
        let chunk = Osc99Chunk::parse(metadata)?;
        let at = self.pending.iter().position(|p| p.id == chunk.id);
        let room = at.and_then(|i| self.pending.get(i)).map_or_else(
            || Pending::default().room(chunk.part),
            |p| p.room(chunk.part),
        );
        let decoded;
        let data = if chunk.base64 {
            // Cut to whole quads that decode to at least `room` bytes (at most two more), so a
            // character that fits is never split; the character cap then trims the rest.
            let keep = (room.div_ceil(3) * 4).min(data.len());
            decoded = base64_decode(&data[..keep])?;
            &decoded[..]
        } else {
            data
        };
        if !chunk.done {
            if let Some(p) = at.and_then(|i| self.pending.get_mut(i)) {
                p.add(&chunk, data);
            } else {
                if self.pending.len() == MAX_PENDING {
                    self.pending.remove(0);
                }
                let mut p = Pending::new(chunk.id);
                p.add(&chunk, data);
                self.pending.push(p);
            }
            return None;
        }
        // A last chunk with no pending id is a whole notification; it evicts nothing.
        let mut p = at.map_or_else(|| Pending::new(chunk.id), |i| self.pending.remove(i));
        p.add(&chunk, data);
        p.finish()
    }
}

fn lossy(b: &[u8]) -> Cow<'_, str> {
    String::from_utf8_lossy(b)
}

#[cfg(test)]
mod tests;
