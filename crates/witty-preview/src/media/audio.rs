//! Read headers and embedded pictures on the preview worker. No samples
//! are decoded. The reader can seek past large media payloads.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::time::Instant;

use lofty::config::{GlobalOptions, ParseOptions, apply_global_options};
use lofty::file::{AudioFile, FileType, TaggedFile, TaggedFileExt};
use lofty::iff::wav::{WavFile, WavFormat};
use lofty::mp4::{Mp4Codec, Mp4File};
use lofty::mpeg::{Layer, MpegFile};
use lofty::picture::PictureType;
use lofty::probe::Probe;
use lofty::tag::{Accessor, Tag};

use super::{MediaPreview, TIMEOUT, thumbnail};

#[cfg(test)]
mod tests;

const TAG_BYTES: usize = 4 * 1024 * 1024;

/// Lofty's tag limit applies per allocation. Also cap total input across
/// all tags and bound work for malformed streams of tiny frames or seeks.
struct Headers<R> {
    source: R,
    started: Instant,
    bytes: usize,
    operations: usize,
}

impl<R> Headers<R> {
    fn step(&mut self) -> io::Result<()> {
        if self.started.elapsed() >= TIMEOUT || self.operations == 0 {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.operations -= 1;
        Ok(())
    }
}

impl<R: Read> Read for Headers<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.step()?;
        if self.bytes == 0 && !buf.is_empty() {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let len = self.bytes.min(buf.len());
        let read = self.source.read(&mut buf[..len])?;
        self.bytes -= read;
        Ok(read)
    }
}

impl<R: Seek> Seek for Headers<R> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.step()?;
        self.source.seek(from)
    }
}

// For containers, keep the format-specific codec before converting to
// common properties and tags. Avoid guessing codecs from file extensions.
fn parse(mut reader: impl Read + Seek, art: bool) -> Option<(TaggedFile, Option<&'static str>)> {
    let options = ParseOptions::new().read_cover_art(art);
    let probe = Probe::new(&mut reader)
        .options(options)
        .guess_file_type()
        .ok()?;
    let kind = probe.file_type()?;
    let result = match kind {
        FileType::Mpeg => {
            let file = MpegFile::read_from(&mut reader, options).ok()?;
            let codec = match file.properties().layer() {
                Layer::Layer1 => Some("MP1"),
                Layer::Layer2 => Some("MP2"),
                Layer::Layer3 => Some("MP3"),
            };
            (file.into(), codec)
        }
        FileType::Wav => {
            let file = WavFile::read_from(&mut reader, options).ok()?;
            let codec = match file.properties().format() {
                WavFormat::PCM => Some("PCM"),
                WavFormat::IEEE_FLOAT => Some("IEEE float"),
                WavFormat::Other(_) => None,
            };
            (file.into(), codec)
        }
        FileType::Mp4 => {
            let file = Mp4File::read_from(&mut reader, options).ok()?;
            let codec = match file.properties().codec() {
                Some(Mp4Codec::AAC) => Some("AAC"),
                Some(Mp4Codec::ALAC) => Some("ALAC"),
                Some(Mp4Codec::MP3) => Some("MP3"),
                Some(Mp4Codec::FLAC) => Some("FLAC"),
                _ => None,
            };
            (file.into(), codec)
        }
        _ => {
            let codec = match kind {
                FileType::Aac => Some("AAC"),
                FileType::Flac => Some("FLAC"),
                FileType::Vorbis => Some("Vorbis"),
                FileType::Opus => Some("Opus"),
                FileType::Speex => Some("Speex"),
                FileType::WavPack => Some("WavPack"),
                FileType::Ape => Some("Monkey’s Audio"),
                _ => None,
            };
            (probe.read().ok()?, codec)
        }
    };
    Some(result)
}

pub(super) fn read(file: &mut File, out: &mut MediaPreview, started: Instant) {
    // Lofty's options are thread local. Only the media worker uses this thread.
    apply_global_options(
        GlobalOptions::new()
            .allocation_limit(TAG_BYTES)
            .preserve_format_specific_items(false)
            .use_custom_resolvers(false),
    );
    let input = Headers {
        source: file,
        started,
        bytes: 2 * TAG_BYTES,
        operations: 65_536,
    };
    let art = thumbnail::source_fits(out.bytes);
    let Some((track, codec)) = parse(BufReader::new(input), art) else {
        return;
    };
    let props = track.properties();
    out.duration = (!props.duration().is_zero()).then(|| props.duration());
    out.codec = codec.map(str::to_owned);
    out.sample_rate = props.sample_rate().filter(|n| *n > 0);
    out.bitrate = props
        .audio_bitrate()
        .filter(|n| *n > 0)
        .or_else(|| props.overall_bitrate().filter(|n| *n > 0));
    for tag in track.primary_tag().into_iter().chain(track.tags()) {
        if out.title.is_none() {
            out.title = tag.title().map(|text| text.chars().take(256).collect());
        }
        if out.artist.is_none() {
            out.artist = tag.artist().map(|text| text.chars().take(256).collect());
        }
    }
    if art && started.elapsed() < TIMEOUT {
        let mut pictures = track
            .tags()
            .iter()
            .flat_map(Tag::pictures)
            .filter(|p| p.data().len() <= TAG_BYTES);
        if let Some(picture) = pictures
            .clone()
            .find(|p| p.pic_type() == PictureType::CoverFront)
            .or_else(|| pictures.next())
        {
            out.thumbnail = thumbnail::bytes(picture.data());
        }
    }
}
