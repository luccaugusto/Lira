//! Jellyfin item DTOs to library rows. Items without an id are dropped.

use crate::dto::BaseItemDto;
use lira_core::model::{Album, AlbumCredit, Artist, Playlist, Track};
use std::collections::HashSet;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

const TICKS_PER_MS: i64 = 10_000;

impl BaseItemDto {
    fn primary_image_tag(&self) -> Option<String> {
        self.image_tags.get("Primary").cloned()
    }

    fn sort_key(&self) -> String {
        self.sort_name
            .clone()
            .or_else(|| self.name.clone())
            .unwrap_or_default()
    }

    fn is_favorite(&self) -> bool {
        self.user_data.as_ref().is_some_and(|data| data.is_favorite)
    }

    fn created_ms(&self) -> Option<i64> {
        self.date_created.as_deref().and_then(utc_ms)
    }
}

/// Jellyfin sends UTC dates, often without an offset and with 7 fraction digits.
fn utc_ms(text: &str) -> Option<i64> {
    let parsed = OffsetDateTime::parse(text, &Rfc3339)
        .or_else(|_| OffsetDateTime::parse(&format!("{text}Z"), &Rfc3339))
        .ok()?;
    i64::try_from(parsed.unix_timestamp_nanos() / 1_000_000).ok()
}

pub fn to_artist(item: &BaseItemDto) -> Option<Artist> {
    Some(Artist {
        id: item.id.clone()?,
        name: item.name.clone().unwrap_or_default(),
        sort_name: item.sort_key(),
        image_tag: item.primary_image_tag(),
        is_favorite: item.is_favorite(),
    })
}

pub fn to_album(item: &BaseItemDto) -> Option<Album> {
    let artist_name = item.album_artist.clone().unwrap_or_else(|| {
        item.album_artists
            .iter()
            .filter_map(|artist| artist.name.as_deref())
            .collect::<Vec<_>>()
            .join(", ")
    });
    Some(Album {
        id: item.id.clone()?,
        name: item.name.clone().unwrap_or_default(),
        sort_name: item.sort_key(),
        artist_name,
        year: item.production_year,
        image_tag: item.primary_image_tag(),
        is_favorite: item.is_favorite(),
        date_created: item.created_ms(),
    })
}

/// One credit per distinct album artist, in the order the server lists them.
pub fn to_album_credits(item: &BaseItemDto) -> Vec<AlbumCredit> {
    let Some(album_id) = &item.id else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    item.album_artists
        .iter()
        .filter_map(|artist| artist.id.as_ref())
        .filter(|id| seen.insert(*id))
        .enumerate()
        .map(|(position, artist_id)| AlbumCredit {
            album_id: album_id.clone(),
            artist_id: artist_id.clone(),
            position: position as i32,
        })
        .collect()
}

pub fn to_track(item: &BaseItemDto) -> Option<Track> {
    let id = item.id.clone()?;
    let (image_item_id, image_tag) = match (
        item.primary_image_tag(),
        &item.album_primary_image_tag,
        &item.album_id,
    ) {
        (Some(own), _, _) => (Some(id.clone()), Some(own)),
        (None, Some(tag), Some(album_id)) => (Some(album_id.clone()), Some(tag.clone())),
        _ => (None, None),
    };
    let artist_names = if item.artists.is_empty() {
        item.album_artist.clone().unwrap_or_default()
    } else {
        item.artists.join(", ")
    };
    Some(Track {
        id,
        name: item.name.clone().unwrap_or_default(),
        album_id: item.album_id.clone(),
        album_name: item.album.clone(),
        artist_names,
        disc_number: item.parent_index_number,
        track_number: item.index_number,
        duration_ms: item.run_time_ticks.map(|ticks| ticks / TICKS_PER_MS),
        image_item_id,
        image_tag,
        is_favorite: item.is_favorite(),
        date_created: item.created_ms(),
    })
}

pub fn to_playlist(item: &BaseItemDto) -> Option<Playlist> {
    Some(Playlist {
        id: item.id.clone()?,
        name: item.name.clone().unwrap_or_default(),
        sort_name: item.sort_key(),
        image_tag: item.primary_image_tag(),
    })
}

/// Jellyfin keeps video playlists in the same folder as music ones.
pub fn is_audio_playlist(item: &BaseItemDto) -> bool {
    matches!(
        item.media_type.as_deref(),
        None | Some("Audio") | Some("Unknown")
    )
}
