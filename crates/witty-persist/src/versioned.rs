//! One versioned JSON store file: the load and save skeleton every JSON store shares.
//!
//! A file is a JSON object whose `version` key sits beside the fields of its body
//! (`{"version":1,"items":[…]}`). The version is read before the body is interpreted:
//!
//! - **`1..=VERSION`** loads. A file below the current version passes through one
//!   [`JsonFormat::migrate`] step per version, then parses as the current body. `load` never rewrites
//!   it; the next `save` writes the current version.
//! - **A whole number above `VERSION`**, however large, is newer: `load` returns
//!   [`StoreError::Newer`], and the file is neither moved nor rewritten. `save` reads the version on
//!   disk first and refuses a newer file with the same error, so an older build never saves over what
//!   a newer one wrote. Nothing locks the file itself (the server's `state.lock` keeps a second server
//!   out of the folder, #299): another process may write it between that read and the rename; the
//!   window is one save long.
//! - **No version**, a version that is not a whole number of 1 or more, or a body that does not parse
//!   as its own version: `load` moves the file aside (`<name>.corrupt-<secs>`) and returns
//!   [`StoreError::Corrupt`]; the next `load` finds no file.
//!
//! A file that `load` could not read, or found corrupt and could not move, is not in what is saved after it. So the next
//! `save` of the same store first gives it another name too (`<name>.unread-<secs>`), and fails if it can't. `save` does
//! not look for a file that was damaged after the `load`: it writes over that one.
//!
//! `load` also removes the stale temp files of crashed saves.
//!
//! A format with [`JsonFormat::SAVES_BESIDE`] does not refuse a newer file: it keeps its own content in a second
//! file beside it. [`beside`] holds its rules.
//!
//! # Leniency
//!
//! One policy for every store: a body that does not parse as its version's format is corrupt, and the
//! whole file is moved aside. A value that parses but that core rejects (an adapter id, a command
//! text, a profile name) drops the smallest unit that holds it, a field or one list item, keeps the
//! rest, and is logged at `warn`. The file itself is left as it is until the next `save`.
//!
//! Why a file is corrupt goes into the error and the log, in serde's words, which quote the file's values. A format
//! with [`JsonFormat::PRIVATE_CONTENT`] gives only the kind of failure and its place.
//!
//! # Changing a format
//!
//! Every change to a store's format bumps its `VERSION` and adds the migrate step from the previous
//! version, a new `#[serde(default)]` field included: without the bump, an older build would load the
//! file and save it back without the field it does not know.
//!
//! A build that meets a newer file can only do what it was built to do. A format whose changes must survive a
//! downgrade therefore sets `SAVES_BESIDE` in a release **before** its first bump: a build without it saves nothing
//! while the file is newer.

mod beside;

use crate::atomic::io_err;
use serde::de::{self, DeserializeOwned, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::fmt;
use std::fs;
use std::io;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;
use witty_core::StoreError;

/// Combines earlier content with a later save from a build that could not read it.
pub(crate) type Merge<B> = fn(B, B) -> B;

/// The format of one store file.
pub(crate) trait JsonFormat {
    /// The version this build reads and writes. Versions start at 1.
    const VERSION: u32;

    /// The body of the current version: every field but `version`. It must not deny unknown
    /// fields, since the `version` key sits beside them.
    type Body: Serialize + DeserializeOwned;

    /// Whether the file holds text that must reach no log. An error about such a file says only what kind it is
    /// and where, never serde's message, which quotes the file's values.
    const PRIVATE_CONTENT: bool = false;

    /// Whether a build that finds a newer file saves beside it, instead of refusing to save (see [`beside`]).
    const SAVES_BESIDE: bool = false;

    /// How this format combines independent saves beside the main file. By default the latest wins whole.
    const MERGE: Option<Merge<Self::Body>> = None;

    /// Keep the target in place through the replacement, for merges and concurrent readers.
    const COPY_SUPERSEDED: bool = Self::MERGE.is_some();

    /// Turns the body of version `from` (`1 <= from < VERSION`) into the body of version `from + 1`.
    /// The `version` key may still be present and is ignored. Every format states it, so a version
    /// bump cannot forget its step; a format at version 1, which `load` never asks to migrate,
    /// returns [`no_older_version`].
    ///
    /// # Errors
    ///
    /// Returns the parse error when the body does not parse as version `from`; the file is then
    /// corrupt.
    fn migrate(from: u32, body: Value) -> Result<Value, serde_json::Error>;
}

/// The `migrate` answer of a format at version 1: there is no older version to migrate from.
pub(crate) fn no_older_version(from: u32) -> serde_json::Error {
    de::Error::custom(format!(
        "version 1 is the first: there is no version {from} to migrate from"
    ))
}

/// One store file at `path`, in format `F`.
pub(crate) struct VersionedJsonFile<F> {
    path: PathBuf,
    /// What the last `load` could not read, and for a format that saves beside the generations.
    memory: Mutex<beside::Memory>,
    format: PhantomData<fn() -> F>,
}

/// The file written: the version, the generation of a format that saves beside, then the body's fields.
#[derive(Serialize)]
struct Envelope<'a, B> {
    version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    generation: Option<u64>,
    #[serde(flatten)]
    body: &'a B,
}

/// The envelope's keys of a JSON object. Every other key is checked as JSON and skipped, never built.
/// Anything but an object (an array such as `[3]` included) has no version.
struct Probe {
    version: Option<Value>,
    generation: Option<Value>,
}

/// What a file says of itself, read before its body and from a file of any version.
#[derive(Clone, Copy)]
struct Stamp {
    /// A whole number of 1 or more.
    version: u64,
    /// 0 when the file has none, or one that is not a whole number.
    generation: u64,
}

impl<'de> Deserialize<'de> for Probe {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct ObjectOnly;
        impl<'de> Visitor<'de> for ObjectOnly {
            type Value = Probe;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Probe, A::Error> {
                let (mut version, mut generation) = (None, None);
                while let Some(key) = map.next_key::<String>()? {
                    if key == "generation" {
                        generation = Some(map.next_value::<Value>()?);
                    } else if key != "version" {
                        map.next_value::<IgnoredAny>()?;
                    } else if version.is_some() {
                        return Err(de::Error::duplicate_field("version"));
                    } else {
                        version = Some(map.next_value::<Value>()?);
                    }
                }
                // `"version": null` counts as no version.
                Ok(Probe {
                    version: version.filter(|v| !v.is_null()),
                    generation,
                })
            }
        }
        d.deserialize_map(ObjectOnly)
    }
}

impl<F: JsonFormat> VersionedJsonFile<F> {
    /// The file at `path`.
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            memory: Mutex::default(),
            format: PhantomData,
        }
    }

    /// The file's path.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Loads the body, migrated to the current version; `None` when there is no file.
    ///
    /// # Errors
    ///
    /// [`StoreError::Newer`] for a newer file (left untouched; never from a format that saves beside),
    /// [`StoreError::Corrupt`] for one that was moved aside, or could not be, and [`StoreError::Io`] when it cannot be read.
    pub(crate) fn load(&self) -> Result<Option<F::Body>, StoreError> {
        if F::SAVES_BESIDE {
            return self.load_latest();
        }
        witty_platform::remove_stale_temps(&self.path, SystemTime::now());
        let mut memory = self.memory();
        memory.start_load();
        let bytes = read(&self.path).inspect_err(|_| memory.unread.push(self.path.clone()))?;
        let Some(bytes) = bytes else {
            return Ok(None);
        };
        let version = match stamp_of::<F>(&bytes) {
            Ok(stamp) => stamp.version,
            Err(why) => return Err(memory.quarantine(&self.path, &why)),
        };
        if version > u64::from(F::VERSION) {
            return Err(newer::<F>(&self.path, version));
        }
        parse::<F>(&bytes, version)
            .map(Some)
            .map_err(|why| memory.quarantine(&self.path, &why))
    }

    /// Replaces the file with `body` at the current version, atomically.
    ///
    /// # Errors
    ///
    /// [`StoreError::Newer`] if the file on disk is newer (nothing is written; a format that saves beside writes
    /// its own file instead), and [`StoreError::Io`] if it cannot be read, a file that `load` could not read cannot be
    /// kept under another name, or the new file cannot be written.
    pub(crate) fn save(&self, body: &F::Body) -> Result<(), StoreError> {
        if F::SAVES_BESIDE {
            return self.save_latest(body);
        }
        let mut memory = self.memory();
        self.set_unread_aside(&mut memory, |from, to| fs::hard_link(from, to))?;
        let bytes = match read(&self.path) {
            Err(_) if memory.may_replace(&self.path) => None,
            bytes => bytes?,
        };
        if let Some(bytes) = bytes
            && let Ok(stamp) = stamp_of::<F>(&bytes)
            && stamp.version > u64::from(F::VERSION)
        {
            return Err(newer::<F>(&self.path, stamp.version));
        }
        write::<F>(&self.path, body, None, false)?;
        memory.replaceable = None;
        Ok(())
    }
}

/// Replaces the file at `path` with `body`, atomically, and creates its folder when it is missing. `sync_dir` syncs
/// the folder too, so the file's new name survives a crash.
fn write<F: JsonFormat>(
    path: &Path,
    body: &F::Body,
    generation: Option<u64>,
    sync_dir: bool,
) -> Result<(), StoreError> {
    let dir = path.parent().unwrap_or(Path::new("."));
    witty_platform::create_private_dir_all(dir).map_err(|e| io_err("create", dir, e))?;
    let json = envelope::<F>(body, generation).map_err(|e| StoreError::Io {
        action: "encode",
        path: path.display().to_string(),
        source: Box::new(e),
    })?;
    // Private: only Witty reads these stores. ReplaceLink: the store's own file is replaced, never a link's target.
    // No stamp: state Witty rewrites often, and the sibling windows' last save wins.
    let options = witty_platform::ReplaceOptions {
        mode: witty_platform::FileMode::Private,
        symlink: witty_platform::OnSymlink::ReplaceLink,
        sync_dir,
        unless_changed: None,
    };
    witty_platform::replace_file(path, &json, &options)
        .map_err(|e| io_err("write", path, io::Error::from(e)))
}

/// The bytes of the file at `path`, or `None` when it does not exist.
fn read(path: &Path) -> Result<Option<Vec<u8>>, StoreError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_err("read", path, e)),
    }
}

/// The refusal of the file at `path`, of version `found`.
fn newer<F: JsonFormat>(path: &Path, found: u64) -> StoreError {
    StoreError::Newer {
        path: path.display().to_string(),
        found,
        supported: F::VERSION,
    }
}

/// The bytes of `body` at the current version: what [`VersionedJsonFile::save`] writes, without the generation of a
/// format that saves beside (it tells files on one disk apart, and these bytes are in none).
pub(crate) fn encode<F: JsonFormat>(body: &F::Body) -> Result<Vec<u8>, serde_json::Error> {
    envelope::<F>(body, None)
}

fn envelope<F: JsonFormat>(
    body: &F::Body,
    generation: Option<u64>,
) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec_pretty(&Envelope {
        version: F::VERSION,
        generation,
        body,
    })
}

/// The body in `bytes` (the content of a store file), migrated to the current version, as [`VersionedJsonFile::load`]
/// reads a file but touching no file.
///
/// # Errors
///
/// [`StoreError::Newer`] (its `path` is `source`) for a newer version, [`StoreError::Corrupt`] for bytes that are not
/// a body of their own version.
pub(crate) fn decode<F: JsonFormat>(bytes: &[u8], source: &str) -> Result<F::Body, StoreError> {
    let version = stamp_of::<F>(bytes).map_err(StoreError::Corrupt)?.version;
    if version > u64::from(F::VERSION) {
        return Err(StoreError::Newer {
            path: source.to_owned(),
            found: version,
            supported: F::VERSION,
        });
    }
    parse::<F>(bytes, version).map_err(StoreError::Corrupt)
}

/// Parses a body of `version` (`1..=VERSION`) as the current body; the error says why not.
fn parse<F: JsonFormat>(bytes: &[u8], version: u64) -> Result<F::Body, String> {
    let failed = |e: serde_json::Error| format!("parse error: {}", describe::<F>(&e));
    if version == u64::from(F::VERSION) {
        return serde_json::from_slice(bytes).map_err(failed);
    }
    let mut body: Value = serde_json::from_slice(bytes).map_err(failed)?;
    for from in (1..F::VERSION).filter(|&v| u64::from(v) >= version) {
        body = F::migrate(from, body)
            .map_err(|e| format!("cannot migrate from version {from}: {}", describe::<F>(&e)))?;
    }
    F::Body::deserialize(body).map_err(failed)
}

/// What an error or a log says of `e`: serde's message, or for [`JsonFormat::PRIVATE_CONTENT`] only its kind and
/// place (line 0 for a value already parsed).
fn describe<F: JsonFormat>(e: &serde_json::Error) -> String {
    if F::PRIVATE_CONTENT {
        format!(
            "{:?} error at line {} column {}",
            e.classify(),
            e.line(),
            e.column()
        )
    } else {
        e.to_string()
    }
}

/// The file's version and generation. The error says why it has no usable version.
fn stamp_of<F: JsonFormat>(bytes: &[u8]) -> Result<Stamp, String> {
    let probe: Probe =
        serde_json::from_slice(bytes).map_err(|e| format!("parse error: {}", describe::<F>(&e)))?;
    let value = probe.version.ok_or("no version")?;
    let version = whole_number(&value).filter(|&v| v >= 1).ok_or_else(|| {
        let shown = if F::PRIVATE_CONTENT {
            String::new()
        } else {
            format!(" {value}")
        };
        format!("version{shown} is not a whole number of 1 or more")
    })?;
    Ok(Stamp {
        version,
        generation: probe
            .generation
            .as_ref()
            .and_then(whole_number)
            .unwrap_or(0),
    })
}

/// `value` as a whole number that is not negative. One too large for `u64` (JSON reads it as a float)
/// saturates at `u64::MAX`.
fn whole_number(value: &Value) -> Option<u64> {
    let n = value.as_number()?;
    if let Some(v) = n.as_u64() {
        return Some(v);
    }
    if n.is_i64() {
        return None;
    }
    let f = n.as_f64()?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "`as` saturates, and its result is kept only when f is whole and not negative"
    )]
    (f.is_finite() && f >= 0.0 && f.fract() == 0.0).then_some(f as u64)
}

/// A later release of an existing format, with the same fields and a new version number.
#[cfg(test)]
pub(crate) struct Future<F, const VERSION: u32>(PhantomData<F>);

#[cfg(test)]
impl<F: JsonFormat, const VERSION: u32> JsonFormat for Future<F, VERSION> {
    const VERSION: u32 = VERSION;
    const SAVES_BESIDE: bool = F::SAVES_BESIDE;
    const MERGE: Option<Merge<Self::Body>> = F::MERGE;
    const COPY_SUPERSEDED: bool = F::COPY_SUPERSEDED;
    const PRIVATE_CONTENT: bool = F::PRIVATE_CONTENT;
    type Body = F::Body;

    fn migrate(_: u32, body: Value) -> Result<Value, serde_json::Error> {
        Ok(body)
    }
}

/// Simulate failure to encode the new body after the backup in a future version of this store.
#[cfg(test)]
pub(crate) fn fail_after_backup<F: JsonFormat>(main: &Path) {
    // A broken encoder fails after the superseded copy was made, before replacing the main file.
    struct Fails<F>(PhantomData<F>);
    impl<F: JsonFormat> JsonFormat for Fails<F> {
        const VERSION: u32 = 2;
        const SAVES_BESIDE: bool = true;
        const COPY_SUPERSEDED: bool = F::COPY_SUPERSEDED;
        type Body = std::collections::BTreeMap<(u8, u8), u8>;
        fn migrate(_: u32, body: Value) -> Result<Value, serde_json::Error> {
            Ok(body)
        }
    }
    let bad = VersionedJsonFile::<Fails<F>>::new(main.to_path_buf());
    let refused = bad.save(&[((1, 2), 0)].into());
    assert!(matches!(
        refused,
        Err(StoreError::Io {
            action: "encode",
            ..
        })
    ));
}

#[cfg(test)]
mod tests;
