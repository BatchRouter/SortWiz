//! What a file name tells: dates, episodes, films and songs.

use std::sync::LazyLock;

use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use regex_lite::Regex;

macro_rules! pattern {
    ($text:expr) => {{
        static PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).unwrap());
        &*PATTERN
    }};
}

/// Whether a date can be true. Cameras without a set clock say 1970 or 1980,
/// and a video without a date says 1904.
pub fn believable(time: NaiveDateTime) -> bool {
    let tomorrow = Local::now().naive_local() + chrono::Duration::days(1);
    let factory = time.month() == 1
        && time.day() == 1
        && time.time() == NaiveTime::MIN
        && matches!(time.year(), 1970 | 1980 | 2000);
    time.year() >= 1826 && time < tomorrow && !factory
}

/// A date in a name, and whether it has a time of day.
pub fn date(name: &str) -> Option<(NaiveDateTime, bool)> {
    let full = pattern!(
        r"(?:^|\D)((?:19|20)\d\d)[-_. ]?([01]\d)[-_. ]?([0-3]\d)(?:[-_. T]+(?:at |kl\.? ?|um )?([0-2]\d)[-_.:h ]?([0-5]\d)(?:[-_.:m ]?([0-5]\d))?)?(\d*)"
    );
    let found = full.captures(name)?;
    let number = |at: usize| found.get(at).and_then(|m| m.as_str().parse::<u32>().ok());
    let day = NaiveDate::from_ymd_opt(number(1)? as i32, number(2)?, number(3)?)?;
    // Eight digits in the middle of a longer number are not a date.
    if number(4).is_none() && found.get(7).is_some_and(|rest| !rest.as_str().is_empty()) {
        return None;
    }
    let time = number(4)
        .zip(number(5))
        .and_then(|(hour, minute)| NaiveTime::from_hms_opt(hour, minute, number(6).unwrap_or(0)));
    let mut when = day.and_time(time.unwrap_or(NaiveTime::MIN));
    // Pixel phones write the time of Greenwich in the name.
    if name.starts_with("PXL_") && time.is_some() {
        let world: DateTime<Utc> = when.and_utc();
        when = world.with_timezone(&Local).naive_local();
    }
    believable(when).then_some((when, time.is_some()))
}

/// Names that cameras, phones and message apps give their pictures.
pub fn from_camera(name: &str) -> bool {
    pattern!(
        r"(?i)^(img|dsc|dscn|dscf|_dsc|_mg|p\d{7}|pxl|mvimg|vid|wp|gopr|gh\d\d|dji|sam|imag|burst|pano|whatsapp (image|video)|signal-|photo_\d|20\d{6}_\d{6})[-_ \d]"
    )
    .is_match(name)
        || pattern!(r"(?i)^(p\d{7}|20\d{6}_\d{6})").is_match(name)
}

pub fn is_screenshot(name: &str) -> bool {
    pattern!(
        r"(?i)^(screen ?shot|screen[-_ ]?capture|screen ?recording|skärmbild|skärmavbild|skärminspelning|bildschirmfoto|captura de pantalla|capture d.écran|schermata|schermafbeelding|skjermbilde|snipping)"
    )
    .is_match(name)
}

#[derive(Debug, PartialEq, Eq)]
pub struct Episode {
    pub series: String,
    pub season: u32,
    /// The first and, in a file with several, the last.
    pub episodes: (u32, u32),
    pub title: Option<String>,
}

/// `Show.Name.S01E02.Title.1080p` or `Show Name 1x02`.
pub fn episode(name: &str) -> Option<Episode> {
    let found = pattern!(
        r"(?i)^(.*?)[-_. \[(]*(?:s(\d{1,2})[-_. ]?e(\d{1,3})(?:[-_. ]?e?-?e(\d{1,3}))?|\b(\d{1,2})x(\d{2,3})\b)(.*)$"
    )
    .captures(name)?;
    let number = |a: usize, b: usize| {
        found
            .get(a)
            .or_else(|| found.get(b))
            .and_then(|m| m.as_str().parse().ok())
    };
    let first: u32 = number(3, 6)?;
    let last = found
        .get(4)
        .and_then(|m| m.as_str().parse().ok())
        .filter(|last| *last > first);
    let series = title(&found[1]);
    if series.is_empty() {
        return None;
    }
    let rest = found.get(7).map_or("", |m| m.as_str());
    let rest = title(&rest[..quality(rest).unwrap_or(rest.len())]);
    Some(Episode {
        series,
        season: number(2, 5)?,
        episodes: (first, last.unwrap_or(first)),
        title: (!rest.is_empty()).then_some(rest),
    })
}

/// `Film.Title.2019.1080p.BluRay` or `Film Title (2019)`.
pub fn film(name: &str) -> Option<(String, u32)> {
    let years = pattern!(r"[-_. (\[]((?:19|20)\d\d)(?:[-_. )\]]|$)");
    let mark = quality(name);
    // The last year before the quality: "2001 A Space Odyssey 1968 1080p".
    let end = mark.unwrap_or(name.len());
    let mut last = None;
    let mut from = 0;
    while let Some(found) = years.captures_at(name, from) {
        let year = found.get(1)?;
        if year.start() > end {
            break;
        }
        last = Some(year);
        from = year.end();
    }
    let year = last?;
    let in_brackets = name[..year.start()].ends_with('(') && name[year.end()..].starts_with(')');
    // A year alone is not enough: "Report 2019" is no film.
    if mark.is_none() && !(in_brackets && name[year.end() + 1..].trim().is_empty()) {
        return None;
    }
    let title = title(&name[..year.start()]);
    (!title.is_empty()).then_some((title, year.as_str().parse().ok()?))
}

/// Where the words about picture and sound begin.
fn quality(name: &str) -> Option<usize> {
    pattern!(
        r"(?i)[-_. (\[](480p|576p|720p|1080[pi]|2160p|4k|uhd|hdr|blu-?ray|bdrip|brrip|web-?dl|web-?rip|web|hdtv|dvdrip|dvdscr|remux|x26[45]|h\.?26[45]|hevc|xvid|proper|repack|extended|internal|multi|swesub|nordic)([-_. )\]]|$)"
    )
    .find(name)
    .map(|found| found.start())
}

/// Dots and lines become spaces, when they stand in for them.
fn title(text: &str) -> String {
    let text = if text.trim().contains(' ') {
        text.to_owned()
    } else {
        text.replace(['.', '_'], " ")
    };
    text.trim_matches([' ', '-', '_', '.', '(', '[', ')', ']'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `Artist - Title` or `03 - Artist - Title`. The number is the track.
pub fn song(name: &str) -> (Option<String>, Option<u32>, String) {
    let found = pattern!(r"^(?:(\d{1,3})[-_. ]+)?(.+)$").captures(name);
    let (track, rest) = match &found {
        Some(found) => (
            found.get(1).and_then(|m| m.as_str().parse().ok()),
            found.get(2).map_or(name, |m| m.as_str()),
        ),
        None => (None, name),
    };
    let rest = if rest.contains(' ') {
        rest.to_owned()
    } else {
        rest.replace('_', " ")
    };
    let mut parts = rest.splitn(2, " - ");
    match (parts.next(), parts.next()) {
        (Some(artist), Some(title)) if !artist.trim().is_empty() && !title.trim().is_empty() => (
            Some(artist.trim().to_owned()),
            track,
            title.trim().to_owned(),
        ),
        _ => (None, track, rest.trim().to_owned()),
    }
}

/// `photo (1)`, `photo - Copy` and `photo kopia` look like extra copies.
pub fn is_copy(name: &str) -> bool {
    pattern!(r"(?i)( \(\d+\)|[-_ ]+(copy|kopia|kopie|copie)( ?\(?\d+\)?)?)$").is_match(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(name: &str) -> String {
        date(name).map_or("none".into(), |(time, clock)| {
            time.format(if clock {
                "%Y-%m-%d %H:%M:%S"
            } else {
                "%Y-%m-%d"
            })
            .to_string()
        })
    }

    #[test]
    fn dates_in_names() {
        assert_eq!(read("IMG_20240712_153012"), "2024-07-12 15:30:12");
        assert_eq!(read("20240712_153012"), "2024-07-12 15:30:12");
        assert_eq!(read("IMG-20210922-WA0001"), "2021-09-22");
        assert_eq!(
            read("WhatsApp Image 2024-07-12 at 15.30.12"),
            "2024-07-12 15:30:12"
        );
        assert_eq!(
            read("Screenshot_2024-07-12-15-30-12-123"),
            "2024-07-12 15:30:12"
        );
        assert_eq!(read("Skärmbild 2024-07-12 153012"), "2024-07-12 15:30:12");
        assert_eq!(read("Faktura 2023-02-01"), "2023-02-01");
        assert_eq!(read("Invoice 20230201"), "2023-02-01");
        assert_eq!(read("order 202302011234567"), "none");
        assert_eq!(read("IMG_1234"), "none");
        assert_eq!(read("2024-13-45"), "none");
        assert_eq!(read("20991231"), "none");
        // Pixel names are in the time of Greenwich.
        let (time, _) = date("PXL_20240712_120000123").unwrap();
        let world = NaiveDate::from_ymd_opt(2024, 7, 12)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap();
        assert_eq!(time, world.and_utc().with_timezone(&Local).naive_local());
    }

    #[test]
    fn dates_that_cameras_make_up_are_dropped() {
        let day = |y, m, d| {
            NaiveDate::from_ymd_opt(y, m, d)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap()
        };
        assert!(!believable(day(1970, 1, 1)));
        assert!(!believable(day(1, 1, 1)));
        assert!(!believable(day(2090, 1, 1)));
        assert!(believable(day(2001, 1, 1)));
    }

    #[test]
    fn episodes() {
        let found = episode("The.Good.Show.S01E02.The.Title.1080p.WEB.x264").unwrap();
        assert_eq!(
            (found.series.as_str(), found.season, found.episodes),
            ("The Good Show", 1, (2, 2))
        );
        assert_eq!(found.title.as_deref(), Some("The Title"));
        let found = episode("Show Name - 3x11").unwrap();
        assert_eq!(
            (found.series.as_str(), found.season, found.episodes.0),
            ("Show Name", 3, 11)
        );
        assert_eq!(episode("Show S02E01E02").unwrap().episodes, (1, 2));
        assert_eq!(episode("clip 1920x1080"), None);
        assert_eq!(episode("S01E02"), None);
    }

    #[test]
    fn films() {
        let film = |name| film(name).map(|(title, year)| format!("{title} {year}"));
        assert_eq!(
            film("Some.Film.2019.1080p.BluRay.x264"),
            Some("Some Film 2019".into())
        );
        assert_eq!(
            film("2001 A Space Odyssey 1968 720p"),
            Some("2001 A Space Odyssey 1968".into())
        );
        assert_eq!(film("Some Film (2019)"), Some("Some Film 2019".into()));
        assert_eq!(film("Report 2019"), None);
        assert_eq!(film("Holiday 1080p"), None);
    }

    #[test]
    fn songs_and_copies() {
        assert_eq!(
            song("03 - Robyn - Honey"),
            (Some("Robyn".into()), Some(3), "Honey".into())
        );
        assert_eq!(
            song("Robyn - Honey"),
            (Some("Robyn".into()), None, "Honey".into())
        );
        assert_eq!(song("07_honey_mix"), (None, Some(7), "honey mix".into()));
        assert!(is_copy("photo (1)") && is_copy("photo - Copy") && is_copy("foto kopia"));
        assert!(!is_copy("photocopy") && !is_copy("Film (2019)x"));
        assert!(is_screenshot("Skärmbild 2024") && is_screenshot("Screenshot_1"));
        assert!(from_camera("IMG_1234") && from_camera("20240712_153012") && !from_camera("logo"));
    }
}
