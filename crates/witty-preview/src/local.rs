//! The reader for the local file system.

use std::io::{self, Read};
use std::path::{Path, PathBuf};

use infer::MatcherType;
use witty_platform::{mode_bits, open_regular};

use crate::{FileFacts, FileHead, FileKind, FileReader, PreviewError};

mod canonical;

/// How much of a file is sniffed.
pub(super) const SNIFF_BYTES: u64 = 8192;

/// The text panel never reads a whole large file.
const TEXT_LIMIT: usize = 128 * 1024;

/// Reads facts from the local file system.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalFiles;

impl FileReader for LocalFiles {
    fn text_preview(&self, path: &Path) -> Result<Option<crate::TextPreview>, PreviewError> {
        let Some(file) = regular(path)? else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        file.take(TEXT_LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|source| PreviewError::Io {
                path: path.display().to_string(),
                source,
            })?;
        let truncated = bytes.len() > TEXT_LIMIT;
        bytes.truncate(TEXT_LIMIT);
        if pdf_header(&bytes) || bytes.contains(&0) {
            return Ok(None);
        }
        if let Err(e) = std::str::from_utf8(&bytes) {
            if !truncated || e.error_len().is_some() {
                return Ok(None);
            }
            bytes.truncate(e.valid_up_to());
        }
        Ok(String::from_utf8(bytes)
            .ok()
            .map(|text| crate::TextPreview { text, truncated }))
    }

    fn html_preview(
        &self,
        path: &Path,
    ) -> Result<Option<(crate::TextPreview, witty_platform::FileStamp)>, PreviewError> {
        use witty_platform::FileStamp;
        // A document may be larger than the visible source. Validate every byte
        // before handing it to an interpreter, with a separate hard read limit.
        const LIMIT: u64 = 8 * 1024 * 1024;
        if !crate::html_path(path) {
            return Ok(None);
        }
        let io_err = |source| PreviewError::Io {
            path: path.display().to_string(),
            source,
        };
        if std::fs::canonicalize(path).map_err(io_err)? != path {
            return Ok(None);
        }
        let Some(mut file) = regular(path)? else {
            return Ok(None);
        };
        let meta = file.metadata().map_err(io_err)?;
        if meta.len() > LIMIT {
            return Ok(None);
        }
        let stamp = FileStamp::of(&meta);
        let mut bytes = Vec::new();
        (&mut file)
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(io_err)?;
        if bytes.len() as u64 != meta.len()
            || stamp != FileStamp::of(&file.metadata().map_err(io_err)?)
            || crate::desktop::document_refusal(mode_bits(&meta), &bytes, &path.to_string_lossy())
                .is_some()
            || bytes.contains(&0)
            || pdf_header(&bytes)
        {
            return Ok(None);
        }
        let Ok(mut text) = String::from_utf8(bytes) else {
            return Ok(None);
        };
        let truncated = text.len() > TEXT_LIMIT;
        text.truncate(text.floor_char_boundary(TEXT_LIMIT));
        Ok(Some((crate::TextPreview { text, truncated }, stamp)))
    }

    fn image_preview(
        &self,
        path: &Path,
        max_side: usize,
    ) -> Result<Option<crate::ImagePreview>, PreviewError> {
        Ok(regular(path)?.and_then(|mut file| crate::media::thumbnail::panel(&mut file, max_side)))
    }

    fn preview(
        &self,
        path: &Path,
        cache: &mut crate::PreviewCache,
    ) -> Result<Option<std::sync::Arc<crate::MediaPreview>>, PreviewError> {
        let Some(file) = regular(path)? else {
            return Ok(None);
        };
        cache.read(path, file).map_err(|source| PreviewError::Io {
            path: path.display().to_string(),
            source,
        })
    }

    fn is_folder(&self, path: &Path) -> Result<bool, PreviewError> {
        std::fs::metadata(path)
            .map(|m| m.is_dir())
            .map_err(|source| PreviewError::Io {
                path: path.display().to_string(),
                source,
            })
    }

    fn folders(&self, path: &Path) -> Result<Vec<String>, PreviewError> {
        let entries = std::fs::read_dir(path).map_err(|source| PreviewError::Io {
            path: path.display().to_string(),
            source,
        })?;
        let mut folders: Vec<_> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let kind = entry.file_type().ok()?;
                (kind.is_dir() || (kind.is_symlink() && entry.path().is_dir())).then_some(name)
            })
            .collect();
        folders.sort_unstable();
        Ok(folders)
    }

    fn facts(&self, path: &Path) -> Result<Option<FileFacts>, PreviewError> {
        let io_err = |source| PreviewError::Io {
            path: path.display().to_string(),
            source,
        };
        let meta = match std::fs::metadata(path) {
            Ok(meta) => meta,
            // ENOTDIR: a path through a file.
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(None);
            }
            Err(e) => return Err(io_err(e)),
        };
        if meta.is_dir() {
            return Ok(Some(FileFacts {
                kind: FileKind::Folder,
                mime: Some("inode/directory".into()),
            }));
        }
        if !meta.is_file() {
            return Ok(None);
        }
        // The open re-checks the type: the path may have become a FIFO since the stat.
        Ok(read_head(path)?.map(|h| sniff(&h.head)))
    }

    fn head(&self, path: &Path) -> Result<Option<FileHead>, PreviewError> {
        read_head(path)
    }

    /// Resolves one name at a time (see the `canonical` module). A link under `/proc` is returned as it is written,
    /// with what follows it and without a look at whether that is there. More than 40 links are an error, and so is a
    /// relative path ([`io::ErrorKind::InvalidInput`]).
    fn canonical(
        &self,
        path: &Path,
        step: &mut dyn FnMut(&Path) -> bool,
    ) -> Result<Option<PathBuf>, PreviewError> {
        canonical::canonical(path, step)
    }
}

/// The mode and first [`SNIFF_BYTES`] of the regular file at `path`, both from the opened file. `None`
/// when it is not there or not a regular file (a FIFO or a device is never read).
fn read_head(path: &Path) -> Result<Option<FileHead>, PreviewError> {
    let io_err = |source| PreviewError::Io {
        path: path.display().to_string(),
        source,
    };
    let Some(file) = regular(path)? else {
        return Ok(None);
    };
    let mode = mode_bits(&file.metadata().map_err(io_err)?);
    let mut head = Vec::new();
    file.take(SNIFF_BYTES)
        .read_to_end(&mut head)
        .map_err(io_err)?;
    Ok(Some(FileHead { mode, head }))
}

fn regular(path: &Path) -> Result<Option<std::fs::File>, PreviewError> {
    let file = match open_regular(path) {
        Ok(file) => file,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::InvalidInput
                    | io::ErrorKind::NotFound
                    | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(None);
        }
        Err(source) => {
            return Err(PreviewError::Io {
                path: path.display().to_string(),
                source,
            });
        }
    };
    Ok(Some(file))
}

/// PDF headers can be followed entirely by ASCII. Require a version, not just the letters PDF.
pub(super) fn pdf_header(head: &[u8]) -> bool {
    matches!(
        head.strip_prefix(b"%PDF-"),
        Some([b'1' | b'2', b'.', b'0'..=b'9', b'\n' | b'\r', ..])
    )
}

/// Classifies the first bytes of a regular file. After PDFs, text wins over magic numbers: infer's weak matchers take
/// any `BM` or `ID3` prefix, so only a head that is not text goes to infer for media. A `#!` file is never
/// media.
pub(super) fn sniff(head: &[u8]) -> FileFacts {
    if pdf_header(head) {
        return FileFacts {
            kind: FileKind::Pdf,
            mime: Some("application/pdf".into()),
        };
    }
    if is_text(head, head.len() as u64 == SNIFF_BYTES) {
        return FileFacts {
            kind: FileKind::Text,
            mime: Some("text/plain".into()),
        };
    }
    if !head.starts_with(b"#!")
        && let Some(kind) = infer::get(head)
    {
        let media = match kind.matcher_type() {
            MatcherType::Image => Some(FileKind::Image),
            MatcherType::Audio => Some(FileKind::Audio),
            MatcherType::Video => Some(FileKind::Video),
            _ => None,
        };
        if let Some(media) = media {
            return FileFacts {
                kind: media,
                mime: Some(kind.mime_type().into()),
            };
        }
    }
    FileFacts {
        kind: FileKind::Other,
        mime: infer::get(head).map(|t| t.mime_type().into()),
    }
}

/// Valid UTF-8 with no NUL. When the read filled the sniff buffer (`full`), a character cut at its end is
/// fine; a short file ends where the file ends, so a cut character there is a defect.
fn is_text(head: &[u8], full: bool) -> bool {
    if head.contains(&0) {
        return false;
    }
    match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(e) => full && e.error_len().is_none() && e.valid_up_to() + 4 > head.len(),
    }
}

#[cfg(test)]
mod tests;
