//! What a path is, for links: a folder, text, a PDF, an image, audio, video or something else.
//!
//! Read on a worker thread. A FIFO or a device is never opened for its content and is never a link. The reader
//! is a trait so a remote client (#137) can answer for files on another machine.
//!
//! A plain hover uses [`FileReader::facts`]. The window first requests [`FileReader::preview`] for an
//! armed media path on a separate worker. [`LocalFiles`] uses one verified regular file for metadata,
//! sniffing and content. [`PreviewCache`] rechecks its identity, size, change time and modification
//! time on each hit. A changed file cannot contribute a new entry during a read. Each worker keeps
//! at most 16 entries and 2 MiB of variable-sized data.
//!
//! `image` decodes only PNG and JPEG, including embedded covers. Thumbnails fit 240 by 180 pixels.
//! The separate image pane reads on demand, outside the cache, with an additional
//! limit of 4,096 pixels per side or the renderer's texture limit, whichever is smaller.
//! Sources over 64 MiB, images over 50 million pixels and reads taking two seconds or more yield no
//! thumbnail. Lofty reads local audio metadata with a 4 MiB per-allocation limit, 8 MiB of total
//! input and 65,536 I/O operations. The MP4/MOV reader visits up to 1,024 atom headers and skips
//! media data. A decoder or mount can still stall the worker. The window keeps a single pending
//! card, checks the deadline and hover generation itself and handles opens independently.
//!
//! The only workspace dependency is `witty-platform` for file access and identity. Keep this crate
//! independent of `witty-core`, the protocol, the GUI and the server.

mod desktop;
mod local;
mod media;

pub use media::{MediaPreview, PreviewCache, Thumbnail};

use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use desktop::{DesktopRefusal, desktop_refusal, media_desktop_refusal, pdf_desktop_refusal};
pub use local::LocalFiles;

/// What a path holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// A folder.
    Folder,
    /// Valid UTF-8 with no NUL in its first 8 KiB (an empty file counts).
    Text,
    /// A PDF document with a version header.
    Pdf,
    /// An image, by its first bytes.
    Image,
    /// Audio, by its first bytes.
    Audio,
    /// Video, by its first bytes.
    Video,
    /// A regular file that is none of the above (a binary, an archive).
    Other,
}

/// The facts a link needs about a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFacts {
    /// What the path holds.
    pub kind: FileKind,
    /// The MIME type, when one is known.
    pub mime: Option<String>,
}

/// What the desktop check ([`desktop_refusal`]) needs about a regular file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHead {
    /// Its permission bits (`st_mode`; the execute bits are `0o111`).
    pub mode: u32,
    /// Its first bytes, as many as a sniff reads.
    pub head: Vec<u8>,
}

/// Why a path could not be checked.
#[derive(thiserror::Error, Debug)]
pub enum PreviewError {
    /// Reading the path failed.
    #[error("cannot read {path}: {source}")]
    Io {
        /// The path.
        path: String,
        /// The cause.
        #[source]
        source: std::io::Error,
    },
}

/// A candidate name for the browser action. Only [`FileReader::html_preview`]
/// and a fresh desktop check can establish eligibility.
#[must_use]
pub fn html_path(path: &Path) -> bool {
    path.is_absolute()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
}

/// The original dimensions and a bounded raster for the image pane.
pub struct ImagePreview {
    /// Original width and height in pixels.
    pub dimensions: (u32, u32),
    /// Decoded PNG or JPEG, scaled down if needed for display.
    pub pixels: Thumbnail,
}

/// The bounded UTF-8 prefix of a local file.
#[derive(Debug, PartialEq, Eq)]
pub struct TextPreview {
    /// Source text, ending on a character boundary.
    pub text: String,
    /// Whether the file has more bytes than the preview shows.
    pub truncated: bool,
}

/// Checks and sniffs paths.
pub trait FileReader: Send + Sync {
    /// Read a bounded text preview on a worker thread. A missing, unsupported
    /// or non-text file yields `None`. This may block on file I/O.
    ///
    /// # Errors
    /// [`PreviewError::Io`] if the file could not be read.
    fn text_preview(&self, _path: &Path) -> Result<Option<TextPreview>, PreviewError> {
        Ok(None)
    }

    /// Source and identity of an eligible local HTML document. Only the explicit
    /// browser action uses this. The desktop must independently confirm the type
    /// and handler. Readers without a local browser destination decline.
    ///
    /// # Errors
    /// [`PreviewError::Io`] if reading the document failed.
    fn html_preview(
        &self,
        _path: &Path,
    ) -> Result<Option<(TextPreview, witty_platform::FileStamp)>, PreviewError> {
        Ok(None)
    }

    /// Read a PNG or JPEG for the side pane on a worker. The texture must
    /// fit within `max_side` pixels on each axis. Never fetch a URL.
    ///
    /// # Errors
    /// [`PreviewError::Io`] if opening the file failed.
    fn image_preview(
        &self,
        _path: &Path,
        _max_side: usize,
    ) -> Result<Option<ImagePreview>, PreviewError> {
        Ok(None)
    }

    /// Inspect media on the window's preview worker. May block on file I/O. The worker owns
    /// the cache and serializes reads. A missing file or unsupported source yields `None`.
    ///
    /// # Errors
    /// [`PreviewError::Io`] if the file could not be inspected.
    fn preview(
        &self,
        _path: &Path,
        _cache: &mut PreviewCache,
    ) -> Result<Option<Arc<MediaPreview>>, PreviewError> {
        Ok(None)
    }

    /// Immediate child folder names for the workspace directory picker, in display order.
    ///
    /// # Errors
    /// Returns an I/O error if the directory cannot be listed.
    fn folders(&self, _path: &Path) -> Result<Vec<String>, PreviewError> {
        Ok(Vec::new())
    }

    /// Check a workspace directory without reading a regular file.
    ///
    /// # Errors
    /// Returns an I/O error if the folder cannot be inspected.
    fn is_folder(&self, path: &Path) -> Result<bool, PreviewError> {
        Ok(self
            .facts(path)?
            .is_some_and(|f| f.kind == FileKind::Folder))
    }

    /// The facts about `path`, following symlinks. `None`: it is not there, or it is neither a regular
    /// file nor a folder (a FIFO, a socket, a device).
    ///
    /// # Errors
    /// [`PreviewError::Io`] for a failure other than a missing path.
    fn facts(&self, path: &Path) -> Result<Option<FileFacts>, PreviewError>;

    /// The permission bits and first bytes of the regular file at `path`, following symlinks; read from
    /// the file once opened, so a path that became a FIFO or a device is never read. `None`: it is not
    /// there, or it is not a regular file.
    ///
    /// # Errors
    /// [`PreviewError::Io`] for a failure other than a missing path.
    fn head(&self, path: &Path) -> Result<Option<FileHead>, PreviewError>;

    /// The canonical path of the absolute `path`: every symlink resolved. `step` is told each path before it is
    /// touched, and says whether to go on; the path returned is the last one told. So a caller whose filesystem call
    /// may hang knows where it hangs, and can keep it off a mount that does. `None`: the path is not there, or `step`
    /// said stop.
    ///
    /// This body, for a reader with no symlinks, tells `path` and returns it.
    ///
    /// # Errors
    /// [`PreviewError::Io`] for a failure other than a missing path; a relative path may be refused so.
    fn canonical(
        &self,
        path: &Path,
        step: &mut dyn FnMut(&Path) -> bool,
    ) -> Result<Option<PathBuf>, PreviewError> {
        Ok(step(path).then(|| path.to_path_buf()))
    }
}
