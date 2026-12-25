//! Photos and videos: when, where and with which camera.

use std::path::Path;

use chrono::{DateTime, FixedOffset, Local, NaiveDateTime};
use nom_exif::{
    EntryValue, Exif, ExifDateTime, ExifTag, GPSInfo, MediaKind, MediaParser, MediaSource,
    TrackInfoTag,
};

use super::{Facts, Source, document};
use crate::scan::{self, Group};

/// Keeps its buffer from one file to the next.
#[derive(Default)]
pub struct Reader(MediaParser);

impl Reader {
    pub fn read(&mut self, group: &Group, facts: &mut Facts) {
        self.one(&group.main.path, facts);
        for follower in &group.followers {
            match scan::ending(&follower.path).as_str() {
                "xmp" => xmp(&follower.path, facts),
                "json" => takeout(&follower.path, facts),
                // The JPEG next to a raw file nobody can read yet.
                "jpg" | "jpeg" if facts.when.is_none() => self.one(&follower.path, facts),
                _ => {}
            }
        }
    }

    fn one(&mut self, path: &Path, facts: &mut Facts) {
        let Ok(source) = MediaSource::open(path) else {
            return;
        };
        match source.kind() {
            MediaKind::Image => {
                if let Ok(found) = self.0.parse_exif(source) {
                    photo(&found.into(), facts);
                }
            }
            MediaKind::Track => {
                let Ok(track) = self.0.parse_track(source) else {
                    return;
                };
                if let Some(EntryValue::DateTime(time)) = track.get(TrackInfoTag::CreateDate) {
                    facts.date(local(*time), true, Source::Inside);
                }
                spot(track.gps_info(), facts);
                let text = |tag| track.get(tag).and_then(EntryValue::as_str);
                camera(text(TrackInfoTag::Make), text(TrackInfoTag::Model), facts);
            }
        }
    }
}

/// Videos say when it was in Greenwich, unless they name the time zone.
fn local(time: DateTime<FixedOffset>) -> NaiveDateTime {
    if time.offset().local_minus_utc() == 0 {
        time.with_timezone(&Local).naive_local()
    } else {
        time.naive_local()
    }
}

fn photo(exif: &Exif, facts: &mut Facts) {
    let time = [ExifTag::DateTimeOriginal, ExifTag::CreateDate]
        .into_iter()
        .filter_map(|tag| exif.get(tag)?.as_datetime())
        // What the clock on the wall said.
        .map(|time| match time {
            ExifDateTime::Aware(time) => time.naive_local(),
            ExifDateTime::Naive(time) => time,
        });
    for time in time {
        facts.date(time, true, Source::Inside);
    }
    let text = |tag| exif.get(tag).and_then(EntryValue::as_str);
    camera(text(ExifTag::Make), text(ExifTag::Model), facts);
    spot(exif.gps_info(), facts);
}

/// `Canon` and `Canon EOS R6` are one camera, and so are `NIKON CORPORATION`
/// and `NIKON D750`.
fn camera(make: Option<&str>, model: Option<&str>, facts: &mut Facts) {
    let clean = |text: &str| text.trim_matches(['\0', ' ']).to_owned();
    let (make, model) = (
        make.map(clean).unwrap_or_default(),
        model.map(clean).unwrap_or_default(),
    );
    let brand = make.split_whitespace().next().unwrap_or_default();
    let named = model.to_lowercase().starts_with(&brand.to_lowercase());
    facts.set(
        "camera",
        if named || brand.is_empty() {
            model
        } else {
            format!("{brand} {model}")
        },
    );
}

fn spot(gps: Option<&GPSInfo>, facts: &mut Facts) {
    let Some(gps) = gps else { return };
    if let (Some(latitude), Some(longitude)) = (gps.latitude_decimal(), gps.longitude_decimal()) {
        place(latitude, longitude, facts);
    }
}

/// Zero for both is what a phone writes when it does not know.
fn place(latitude: f64, longitude: f64, facts: &mut Facts) {
    let real = latitude.abs() <= 90.0 && longitude.abs() <= 180.0;
    if real && (latitude, longitude) != (0.0, 0.0) && facts.spot.is_none() {
        facts.spot = Some((latitude, longitude));
    }
}

/// The date a photo program wrote next to the photo.
fn xmp(path: &Path, facts: &mut Facts) {
    let Some(bytes) = document::small_file(path) else {
        return;
    };
    let found = document::xml(&bytes, &["DateTimeOriginal", "DateCreated"]);
    for name in ["DateTimeOriginal", "DateCreated"] {
        if let Some(time) = found.get(name).and_then(|text| document::iso_date(text)) {
            facts.date(time.0, time.1, Source::Sidecar);
        }
    }
}

/// What Google Photos exports next to each photo.
fn takeout(path: &Path, facts: &mut Facts) {
    let Some(bytes) = document::small_file(path) else {
        return;
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return;
    };
    let taken = value["photoTakenTime"]["timestamp"]
        .as_str()
        .and_then(|text| text.parse().ok());
    // The photo knows its own local time, so it goes first.
    if facts.when.is_none()
        && let Some(time) = taken.and_then(|seconds| DateTime::from_timestamp(seconds, 0))
    {
        facts.date(
            time.with_timezone(&Local).naive_local(),
            true,
            Source::Sidecar,
        );
    }
    let spot = &value["geoData"];
    if let (Some(latitude), Some(longitude)) =
        (spot["latitude"].as_f64(), spot["longitude"].as_f64())
    {
        place(latitude, longitude, facts);
    }
}
