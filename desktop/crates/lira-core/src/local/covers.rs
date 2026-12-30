use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::ids::content_hash;

/// Image files that stand for the cover of the songs next to them, in order of preference.
const NAMES: [&str; 4] = ["cover", "folder", "front", "album"];
const EXTENSIONS: [&str; 3] = ["jpg", "jpeg", "png"];

/// Copies cover images into one directory, each named by the hash of its bytes; that hash is the
/// cover's `image_tag`.
pub(super) struct Covers {
    dir: PathBuf,
    folder_images: HashMap<PathBuf, Option<String>>,
}

impl Covers {
    pub(super) fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            folder_images: HashMap::new(),
        }
    }

    /// The cover of `file`: its embedded picture, else an image file in its directory.
    pub(super) fn cover(
        &mut self,
        file: &Path,
        embedded: Option<(Vec<u8>, &'static str)>,
    ) -> Option<String> {
        if let Some((bytes, ext)) = embedded {
            return self.save(&bytes, ext);
        }
        let dir = file.parent()?;
        if let Some(tag) = self.folder_images.get(dir) {
            return tag.clone();
        }
        let tag = folder_image(dir).and_then(|(path, ext)| {
            let bytes = fs::read(&path)
                .inspect_err(|error| tracing::warn!(%error, ?path, "couldn't read a folder image"))
                .ok()?;
            self.save(&bytes, ext)
        });
        self.folder_images.insert(dir.to_owned(), tag.clone());
        tag
    }

    fn save(&self, bytes: &[u8], ext: &str) -> Option<String> {
        let hash = content_hash(bytes);
        let path = self.dir.join(format!("{hash}.{ext}"));
        if !path.exists() {
            // Written aside then renamed, so a reader never sees half a file.
            let partial = self.dir.join(format!("{hash}.{ext}.part"));
            let written = fs::create_dir_all(&self.dir)
                .and_then(|()| fs::write(&partial, bytes))
                .and_then(|()| fs::rename(&partial, &path));
            if let Err(error) = written {
                tracing::warn!(%error, ?path, "couldn't save a cover");
                return None;
            }
        }
        Some(hash)
    }
}

/// The preferred cover image file in `dir`, with the extension to save it under.
fn folder_image(dir: &Path) -> Option<(PathBuf, &'static str)> {
    let files: Vec<(String, PathBuf)> = fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| (e.file_name().to_string_lossy().to_lowercase(), e.path()))
        .collect();
    NAMES.iter().find_map(|name| {
        EXTENSIONS.iter().find_map(|ext| {
            let wanted = format!("{name}.{ext}");
            let (_, path) = files.iter().find(|(n, _)| *n == wanted)?;
            Some((path.clone(), if *ext == "png" { "png" } else { "jpg" }))
        })
    })
}
