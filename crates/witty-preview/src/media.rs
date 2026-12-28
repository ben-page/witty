//! Local media on the window's preview worker. Cache hits still check the open file's identity.
mod audio;
mod header;
pub(super) mod thumbnail;
mod video;
use header::dimensions;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

const TIMEOUT: Duration = Duration::from_secs(2);

use crate::{
    FileFacts, FileKind,
    local::{SNIFF_BYTES, sniff},
};
use witty_platform::FileStamp;

/// An aspect-preserving, downsized image or embedded cover.
#[derive(Debug)]
pub struct Thumbnail {
    /// Width and height in pixels.
    pub size: [usize; 2],
    /// Eight bits per channel, unmultiplied.
    pub rgba: Vec<u8>,
}

/// The best information available, including basic facts when the codec is unsupported.
#[derive(Debug)]
pub struct MediaPreview {
    /// Kind and MIME type from the same handle as the content.
    pub facts: FileFacts,
    /// File length.
    pub bytes: u64,
    /// Last modification if known.
    pub modified: Option<SystemTime>,
    /// Image or video dimensions in pixels.
    pub dimensions: Option<(u32, u32)>,
    /// Running time of audio or video.
    pub duration: Option<Duration>,
    /// Codec name from the media header.
    pub codec: Option<String>,
    /// Audio sample rate in Hz.
    pub sample_rate: Option<u32>,
    /// Audio bitrate in kb/s.
    pub bitrate: Option<u32>,
    /// Title tag. Escape untrusted text before display.
    pub title: Option<String>,
    /// Artist tag. Escape untrusted text before display.
    pub artist: Option<String>,
    /// First frame or embedded cover when decoding succeeds.
    pub thumbnail: Option<Thumbnail>,
}

impl MediaPreview {
    /// A card with basic file details only.
    pub fn new(facts: FileFacts, bytes: u64, modified: Option<SystemTime>) -> Self {
        Self {
            facts,
            bytes,
            modified,
            dimensions: None,
            duration: None,
            codec: None,
            sample_rate: None,
            bitrate: None,
            title: None,
            artist: None,
            thumbnail: None,
        }
    }

    fn weight(&self) -> usize {
        [&self.facts.mime, &self.title, &self.artist, &self.codec]
            .into_iter()
            .filter_map(Option::as_ref)
            .map(String::capacity)
            .sum::<usize>()
            + self.thumbnail.as_ref().map_or(0, |t| t.rgba.capacity())
    }
}

struct Entry {
    path: PathBuf,
    stamp: FileStamp,
    preview: Arc<MediaPreview>,
}

impl Entry {
    fn weight(&self) -> usize {
        self.path.capacity() + self.preview.weight()
    }
}

/// One window's bounded, worker-owned cache of media cards.
#[derive(Default)]
pub struct PreviewCache {
    entries: VecDeque<Entry>,
}

impl PreviewCache {
    pub(super) fn read(
        &mut self,
        path: &Path,
        mut file: File,
    ) -> io::Result<Option<Arc<MediaPreview>>> {
        let started = Instant::now();
        let meta = file.metadata()?;
        let stamp = FileStamp::of(&meta);
        if let Some(e) = self
            .entries
            .iter()
            .find(|e| e.path == path && e.stamp == stamp)
        {
            return Ok(Some(Arc::clone(&e.preview)));
        }
        let mut head = Vec::new();
        Read::by_ref(&mut file)
            .take(SNIFF_BYTES)
            .read_to_end(&mut head)?;
        let facts = sniff(&head);
        if !matches!(
            facts.kind,
            FileKind::Image | FileKind::Audio | FileKind::Video
        ) {
            return Ok(None);
        }
        file.rewind()?;
        let mut preview = MediaPreview::new(facts, meta.len(), meta.modified().ok());
        if let Some(mime) = preview.facts.mime.as_deref() {
            preview.dimensions = dimensions(mime, &head);
        }
        if started.elapsed() < TIMEOUT {
            match preview.facts.mime.as_deref() {
                Some("image/png" | "image/jpeg") => {
                    preview.thumbnail = thumbnail::file(&mut file, &mut preview.dimensions);
                }
                Some("video/mp4" | "video/x-m4v" | "video/quicktime") => {
                    video::read(&mut file, &mut preview);
                }
                _ if preview.facts.kind == FileKind::Audio => {
                    audio::read(&mut file, &mut preview, started);
                }
                _ => {}
            }
        }
        if FileStamp::of(&file.metadata()?) != stamp {
            return Ok(None);
        }
        if started.elapsed() >= TIMEOUT {
            preview.thumbnail = None;
        }
        let preview = Arc::new(preview);
        self.insert(Entry {
            path: path.to_path_buf(),
            stamp,
            preview: Arc::clone(&preview),
        });
        Ok(Some(preview))
    }

    fn insert(&mut self, entry: Entry) {
        const MAX_BYTES: usize = 2 * 1024 * 1024;
        const MAX_ENTRIES: usize = 16;
        self.entries.retain(|e| e.path != entry.path);
        self.entries.push_back(entry);
        while self.entries.len() > MAX_ENTRIES
            || self.entries.iter().map(Entry::weight).sum::<usize>() > MAX_BYTES
        {
            self.entries.pop_front();
        }
    }
}

#[test]
fn evict_on_thumbnail_bytes_even_before_entry_bound() {
    let stamp = FileStamp::of(&std::fs::metadata(".").expect("metadata"));
    let mut cache = PreviewCache::default();
    for i in 0..16 {
        let mut preview = MediaPreview::new(
            FileFacts {
                kind: FileKind::Image,
                mime: Some("image/png".into()),
            },
            2048,
            None,
        );
        preview.thumbnail = Some(Thumbnail {
            size: [240, 180],
            rgba: vec![0; 240 * 180 * 4],
        });
        cache.insert(Entry {
            path: i.to_string().into(),
            stamp,
            preview: Arc::new(preview),
        });
    }
    assert_eq!(cache.entries.len(), 12);
    assert_eq!(cache.entries.back().unwrap().path, Path::new("15"));
}
