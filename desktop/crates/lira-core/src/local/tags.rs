use std::path::Path;

use lofty::picture::{MimeType, PictureType};
use lofty::prelude::*;

use super::{TagInfo, TagReader};

/// Reads tags with `lofty`.
pub struct LoftyTagReader;

impl TagReader for LoftyTagReader {
    fn read(&self, path: &Path) -> anyhow::Result<TagInfo> {
        let file = lofty::read_from_path(path)?;
        let duration = file.properties().duration().as_millis() as i64;
        let mut info = TagInfo {
            duration_ms: (duration > 0).then_some(duration),
            ..TagInfo::default()
        };
        let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) else {
            return Ok(info);
        };
        let text = |s: Option<&str>| {
            s.map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        info.title = text(tag.title().as_deref());
        info.artists = tag
            .get_strings(ItemKey::TrackArtist)
            .filter_map(|a| text(Some(a)))
            .collect();
        info.album = text(tag.album().as_deref());
        info.album_artist = text(tag.get_string(ItemKey::AlbumArtist));
        info.disc = tag.disk().map(|n| n as i32);
        info.track = tag.track().map(|n| n as i32);
        info.year = tag.date().map(|d| i32::from(d.year)).or_else(|| {
            tag.get_string(ItemKey::Year)
                .and_then(|y| y.trim().get(..4)?.parse().ok())
        });
        let pictures = tag.pictures();
        info.picture = pictures
            .iter()
            .find(|p| p.pic_type() == PictureType::CoverFront)
            .or(pictures.first())
            .and_then(|p| {
                let ext = match p.mime_type()? {
                    MimeType::Png => "png",
                    MimeType::Jpeg => "jpg",
                    _ => return None,
                };
                Some((p.data().to_vec(), ext))
            });
        Ok(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/audio")
            .join(name)
    }

    #[test]
    fn every_field_of_a_tagged_file_is_read() {
        for name in ["tagged.mp3", "tagged.flac", "tagged.opus"] {
            let info = LoftyTagReader.read(&fixture(name)).unwrap();
            assert_eq!(info.title.as_deref(), Some("Song Title"), "{name}");
            assert_eq!(info.artists, ["Track Artist"], "{name}");
            assert_eq!(info.album.as_deref(), Some("Album Name"), "{name}");
            assert_eq!(info.album_artist.as_deref(), Some("Album Artist"), "{name}");
            assert_eq!(
                (info.disc, info.track, info.year),
                (Some(1), Some(2), Some(2001)),
                "{name}"
            );
            let duration = info.duration_ms.unwrap();
            assert!((400..=600).contains(&duration), "{name}: {duration}");
            let (bytes, ext) = info.picture.unwrap();
            assert_eq!(ext, "png", "{name}");
            assert!(bytes.starts_with(b"\x89PNG"), "{name}");
        }
    }

    #[test]
    fn an_untagged_file_reads_empty_fields() {
        let info = LoftyTagReader.read(&fixture("untagged.mp3")).unwrap();
        assert_eq!(
            info,
            TagInfo {
                duration_ms: info.duration_ms,
                ..TagInfo::default()
            }
        );
        assert!(info.duration_ms.is_some());
    }

    #[test]
    fn a_file_that_isnt_audio_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fake.mp3");
        std::fs::write(&path, b"not audio").unwrap();
        assert!(LoftyTagReader.read(&path).is_err());
    }
}
