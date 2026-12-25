//! The tags of a song, or what its name says when it has none.

use std::path::Path;

use lofty::file::TaggedFileExt;
use lofty::tag::{Accessor, ItemKey};

use super::Facts;
use crate::{names, scan};

pub fn read(path: &Path, facts: &mut Facts) {
    if let Ok(file) = lofty::read_from_path(path)
        && let Some(tag) = file.primary_tag().or_else(|| file.first_tag())
    {
        for (name, key) in [
            ("title", ItemKey::TrackTitle),
            ("artist", ItemKey::TrackArtist),
            ("album", ItemKey::AlbumTitle),
            ("album artist", ItemKey::AlbumArtist),
            ("genre", ItemKey::Genre),
        ] {
            if let Some(value) = tag.get_string(key) {
                facts.set(name, value);
            }
        }
        let mixed = tag.get_string(ItemKey::FlagCompilation) == Some("1");
        if mixed && facts.known("album artist").is_none() {
            facts.set("album artist", "Various artists");
        }
        if let Some(track) = tag.track().filter(|track| *track > 0) {
            facts.set("track", format!("{track:02}"));
        }
        let discs = tag.disk_total().unwrap_or(1);
        if let Some(disc) = tag
            .disk()
            .filter(|disc| *disc > 1 || (discs > 1 && *disc == 1))
        {
            facts.set("disc", disc.to_string());
        }
        let year = [
            ItemKey::OriginalReleaseDate,
            ItemKey::RecordingDate,
            ItemKey::Year,
        ]
        .into_iter()
        .filter_map(|key| tag.get_string(key)?.get(..4)?.parse::<u32>().ok())
        .find(|year| (1000..=2999).contains(year));
        if let Some(year) = year {
            facts.set("year", year.to_string());
        }
    }
    if facts.known("title").is_none() {
        let (artist, track, title) = names::song(&scan::stem(path));
        facts.set("title", title);
        if facts.known("artist").is_none()
            && let Some(artist) = artist
        {
            facts.set("artist", artist);
        }
        if facts.known("track").is_none()
            && let Some(track) = track
        {
            facts.set("track", format!("{track:02}"));
        }
    }
}
