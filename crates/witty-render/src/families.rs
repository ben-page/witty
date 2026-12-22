//! The installed font families, as the settings dialog lists them.

use cosmic_text::{FontSystem, fontdb};

/// The installed font families, as the settings dialog lists them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontFamilies {
    /// The families with a monospaced face; a subset of `all`.
    pub monospace: Vec<String>,
    /// Every family.
    pub all: Vec<String>,
}

impl FontFamilies {
    /// The families of the system's installed fonts, read from disk as a window's atlas reads
    /// them (`FontSystem::new`) and listed as its settings dialog lists them. It exists for
    /// `witty-ui`'s `frame` bench, which has no renderer to ask; it is not API. A window lists
    /// the database its atlas already holds (`RenderShared::font_families`), with no file I/O.
    #[doc(hidden)]
    #[must_use]
    pub fn installed() -> Self {
        let (_, db) = FontSystem::new().into_locale_and_db();
        Self::from_db(&db)
    }

    /// The families of `db`'s faces: each face's first family name.
    pub(crate) fn from_db(db: &fontdb::Database) -> Self {
        Self::from_faces(
            db.faces()
                .filter_map(|f| f.families.first().map(|(n, _)| (n.as_str(), f.monospaced))),
        )
    }

    /// The families of `faces`, each `(family name, monospaced)`: sorted case-insensitively,
    /// without duplicates. Hidden families (a name starting with `.`) are left out.
    pub(crate) fn from_faces<'a>(faces: impl IntoIterator<Item = (&'a str, bool)>) -> Self {
        let mut f = Self::default();
        for (name, monospaced) in faces {
            if name.is_empty() || name.starts_with('.') {
                continue;
            }
            f.all.push(name.to_owned());
            if monospaced {
                f.monospace.push(name.to_owned());
            }
        }
        for list in [&mut f.monospace, &mut f.all] {
            list.sort_by_cached_key(|n| (n.to_lowercase(), n.clone()));
            list.dedup();
        }
        f
    }
}

/// Regular and medium faces selected from a window's font database. Selection
/// copies metadata only. A worker can read the files after releasing the renderer.
pub struct UiFontFaces {
    regular: fontdb::FaceInfo,
    medium: Option<fontdb::FaceInfo>,
}

impl UiFontFaces {
    pub(crate) fn find(db: &fontdb::Database, family: &str) -> Option<Self> {
        let face = |weight| {
            let id = db.query(&fontdb::Query {
                families: &[fontdb::Family::Name(family)],
                weight,
                ..Default::default()
            })?;
            db.face(id)
        };
        let regular = face(fontdb::Weight::NORMAL)?;
        let medium = face(fontdb::Weight::MEDIUM).filter(|f| f.id != regular.id);
        Some(Self {
            regular: regular.clone(),
            medium: medium.cloned(),
        })
    }

    /// Reads the selected files on a worker, retaining collection indices.
    /// If there is only one face both weights share its bytes.
    #[must_use]
    pub fn load(self) -> Option<[egui::FontData; 2]> {
        let read = |face| {
            let mut db = fontdb::Database::new();
            let id = db.push_face_info(face);
            db.with_face_data(id, |bytes, index| {
                egui::FontData::from_blob(std::sync::Arc::new(bytes.to_vec()), index)
            })
        };
        let regular = read(self.regular)?;
        let medium = self
            .medium
            .and_then(read)
            .unwrap_or_else(|| regular.clone());
        Some([regular, medium])
    }
}
