//! Ids of local library rows, derived from what identifies them so a rescan finds the same rows.

use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// The first 32 hex digits of the BLAKE3 hash of `bytes`.
pub fn content_hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex()[..32].to_owned()
}

/// A moved or renamed file gets a new id.
pub fn track_id(path: &Path) -> String {
    content_hash(path.as_os_str().as_bytes())
}

pub fn album_id(album_artist: &str, album: &str) -> String {
    content_hash(
        format!(
            "album\0{}\0{}",
            album_artist.trim().to_lowercase(),
            album.trim().to_lowercase()
        )
        .as_bytes(),
    )
}

pub fn artist_id(name: &str) -> String {
    content_hash(format!("artist\0{}", name.trim().to_lowercase()).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_id_depends_only_on_the_path() {
        let a = Path::new("/music/a.flac");
        assert_eq!(track_id(a), track_id(a));
        assert_ne!(track_id(a), track_id(Path::new("/music/b.flac")));
        assert_eq!(track_id(a).len(), 32);
    }

    #[test]
    fn album_and_artist_ids_ignore_case() {
        assert_eq!(album_id("Artist", "Album"), album_id("ARTIST", "album"));
        assert_ne!(album_id("Artist", "Album"), album_id("Other", "Album"));
        assert_eq!(artist_id("Artist"), artist_id(" artist "));
        assert_ne!(artist_id("Album"), album_id("", "Album"));
    }
}
