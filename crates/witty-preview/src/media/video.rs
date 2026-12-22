//! Read only the movie header and the first video sample description.
//! See [Apple’s atom layout](https://developer.apple.com/documentation/quicktime-file-format/atoms).
//! The walk has a fixed depth and skips even large media payloads by seeking.

use std::io::{Read, Seek, SeekFrom};
use std::ops::Range;
use std::time::Duration;

#[cfg(test)]
mod tests;

pub(super) fn read(file: &mut std::fs::File, out: &mut super::MediaPreview) {
    let details = inspect(file, out.bytes);
    out.duration = details.duration;
    if let Some((format, width, height)) = details.video {
        out.dimensions = Some((width.into(), height.into()));
        if format.iter().all(|c| c.is_ascii_graphic() || *c == b' ') {
            out.codec = String::from_utf8(format.to_vec()).ok();
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Details {
    duration: Option<Duration>,
    video: Option<([u8; 4], u16, u16)>,
}

struct Reader<R> {
    source: R,
    /// Shared by all tracks, including repeated searches of a container.
    remaining: u16,
}

type Span = Range<u64>;

fn inspect(source: impl Read + Seek, length: u64) -> Details {
    let mut reader = Reader {
        source,
        remaining: 1024,
    };
    let mut details = Details::default();
    let Some(mut movie) = reader.find(0..length, *b"moov", true) else {
        return details;
    };
    while let Some((kind, data)) = reader.next(&mut movie, false) {
        match &kind {
            b"mvhd" if details.duration.is_none() => details.duration = reader.duration(data),
            b"trak" if details.video.is_none() => details.video = reader.video(data),
            _ => {}
        }
        if details.duration.is_some() && details.video.is_some() {
            break;
        }
    }
    details
}

impl<R: Read + Seek> Reader<R> {
    fn take<const N: usize>(&mut self, data: &mut Span) -> Option<[u8; N]> {
        let next = data.start.checked_add(N as u64)?;
        if next > data.end {
            return None;
        }
        let mut buf = [0; N];
        self.source.seek(SeekFrom::Start(data.start)).ok()?;
        self.source.read_exact(&mut buf).ok()?;
        data.start = next;
        Some(buf)
    }

    fn next(&mut self, parent: &mut Span, top: bool) -> Option<([u8; 4], Span)> {
        self.remaining = self.remaining.checked_sub(1)?;
        let mut data = parent.clone();
        let size = u32::from_be_bytes(self.take(&mut data)?);
        let kind = self.take(&mut data)?;
        let end = match size {
            0 if top => parent.end,
            0 => return None,
            1 => parent
                .start
                .checked_add(u64::from_be_bytes(self.take(&mut data)?))?,
            n => parent.start.checked_add(n.into())?,
        };
        if end < data.start || end > parent.end {
            return None;
        }
        parent.start = end;
        Some((kind, data.start..end))
    }

    fn find(&mut self, mut parent: Span, wanted: [u8; 4], top: bool) -> Option<Span> {
        while let Some((kind, data)) = self.next(&mut parent, top) {
            if kind == wanted {
                return Some(data);
            }
        }
        None
    }

    fn duration(&mut self, mut header: Span) -> Option<Duration> {
        let version = self.take::<4>(&mut header)?[0];
        // Creation and modification times are 64-bit in version 1.
        header.start = header.start.checked_add(match version {
            0 => 8,
            1 => 16,
            _ => return None,
        })?;
        let scale = u64::from(u32::from_be_bytes(self.take(&mut header)?));
        let ticks = if version == 0 {
            let count = u32::from_be_bytes(self.take(&mut header)?);
            (count != u32::MAX).then_some(u64::from(count))?
        } else {
            let count = u64::from_be_bytes(self.take(&mut header)?);
            (count != u64::MAX).then_some(count)?
        };
        let seconds = ticks.checked_div(scale)?;
        let nanos = u32::try_from((ticks % scale) * 1_000_000_000 / scale).ok()?;
        Some(Duration::new(seconds, nanos))
    }

    fn video(&mut self, track: Span) -> Option<([u8; 4], u16, u16)> {
        let media = self.find(track, *b"mdia", false)?;
        let mut handler = self.find(media.clone(), *b"hdlr", false)?;
        let h = self.take::<12>(&mut handler)?;
        if h[0] != 0 || &h[8..12] != b"vide" {
            return None;
        }
        let info = self.find(media, *b"minf", false)?;
        let table = self.find(info, *b"stbl", false)?;
        let mut descriptions = self.find(table, *b"stsd", false)?;
        if self.take::<4>(&mut descriptions)?[0] != 0
            || u32::from_be_bytes(self.take(&mut descriptions)?) == 0
        {
            return None;
        }
        let (format, mut sample) = self.next(&mut descriptions, false)?;
        // Visual sample entries store encoded dimensions 24 bytes into the payload.
        sample.start = sample.start.checked_add(24)?;
        let width = u16::from_be_bytes(self.take(&mut sample)?);
        let height = u16::from_be_bytes(self.take(&mut sample)?);
        (width > 0 && height > 0).then_some((format, width, height))
    }
}
