//! What is known about each file: from the inside of it, from the files that
//! follow it and from its name.

mod document;
mod media;
mod music;

use std::collections::{BTreeMap, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local, NaiveDateTime};

use crate::names;
use crate::place::Places;
use crate::scan::{self, Group, Kind};

/// Every fact a pattern can use, with an example for the person who writes one.
pub const FACTS: &[(&str, &str)] = &[
    ("name", "The name it has now"),
    ("ending", "jpg, pdf, mp3"),
    ("type", "Photos, Music, Documents"),
    ("folder", "The folder it is in now"),
    ("number", "001, 002, 003 in each folder"),
    ("year", "2024"),
    ("month", "07"),
    ("month name", "July"),
    ("day", "12"),
    ("weekday", "Friday"),
    ("date", "2024-07-12"),
    ("time", "15.30.12"),
    ("event", "2024-07-12 Gothenburg"),
    ("city", "Gothenburg"),
    ("region", "Vaestra Goetaland"),
    ("country", "Sweden"),
    ("camera", "Canon EOS R6"),
    ("artist", "Robyn"),
    ("album artist", "The artist of the whole album"),
    ("album", "Honey"),
    ("title", "The title inside the file"),
    ("track", "03"),
    ("disc", "Only when there are several"),
    ("genre", "Pop"),
    ("series", "The Good Show"),
    ("season", "01"),
    ("episode", "02"),
    ("episode title", "The title of the episode"),
    ("film", "The title of the film"),
    ("film year", "2019"),
    ("document type", "Invoices, Receipts, Contracts"),
    ("author", "Who wrote it"),
];

pub fn is_fact(name: &str) -> bool {
    FACTS.iter().any(|(known, _)| *known == name)
}

/// Where a date comes from, the best one last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    /// The disk says when the file changed. A copy can have today's date.
    Disk,
    Name,
    Inside,
    Sidecar,
}

impl Source {
    pub fn reason(self) -> &'static str {
        match self {
            Self::Disk => "Date the file was changed. It can be wrong.",
            Self::Name => "Date in the file name",
            Self::Inside => "Date inside the file",
            Self::Sidecar => "Date in the file next to it",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct When {
    pub time: NaiveDateTime,
    /// Whether the time of day is known too.
    pub clock: bool,
    pub source: Source,
}

#[derive(Clone, Debug, Default)]
pub struct Facts {
    known: BTreeMap<&'static str, String>,
    pub when: Option<When>,
    /// Latitude and longitude.
    pub spot: Option<(f64, f64)>,
}

impl Facts {
    pub fn set(&mut self, name: &'static str, value: impl Into<String>) {
        debug_assert!(is_fact(name), "{name}");
        let value = value.into();
        let value = value.trim_matches(|c: char| c.is_whitespace() || c == '\0');
        if !value.is_empty() {
            self.known.insert(name, value.to_owned());
        }
    }

    /// Keeps the better of two dates.
    fn date(&mut self, time: NaiveDateTime, clock: bool, source: Source) {
        let better = self.when.is_none_or(|when| when.source < source);
        if better && names::believable(time) {
            self.when = Some(When {
                time,
                clock,
                source,
            });
        }
    }

    pub fn known(&self, name: &str) -> Option<&str> {
        self.known.get(name).map(String::as_str)
    }

    fn by_time(&self, name: &str) -> Option<String> {
        let When { time, clock, .. } = self.when?;
        let format = match name {
            "year" => "%Y",
            "month" => "%m",
            "month name" => "%B",
            "day" => "%d",
            "weekday" => "%A",
            "date" => "%Y-%m-%d",
            "time" if clock => "%H.%M.%S",
            _ => return None,
        };
        Some(time.format(format).to_string())
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub group: Group,
    pub facts: Facts,
    /// The item with exactly the same content that stays.
    pub copy_of: Option<usize>,
}

impl Item {
    pub fn kind(&self) -> Kind {
        self.group.kind
    }

    pub fn fact(&self, name: &str) -> Option<String> {
        let path = &self.group.main.path;
        match name {
            "name" => Some(scan::stem(path)),
            "ending" => Some(scan::ending(path)).filter(|ending| !ending.is_empty()),
            "type" => Some(self.kind().name().to_owned()),
            "folder" => path.parent().map(scan::name),
            // A song's own year counts for songs, the date for everything else.
            _ => self
                .facts
                .known(name)
                .map(str::to_owned)
                .or_else(|| self.facts.by_time(name)),
        }
    }
}

/// Reads all groups with a few threads. `done` counts them for the window.
pub fn read(groups: Vec<Group>, stop: &AtomicBool, done: &AtomicU64) -> Vec<Item> {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 6));
    let mut read: Vec<(usize, Kind, Facts)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    let mut media = media::Reader::default();
                    while !stop.load(Ordering::Relaxed) {
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        let Some(group) = groups.get(at) else { break };
                        let (kind, facts) = read_one(group, &mut media);
                        mine.push((at, kind, facts));
                        done.fetch_add(1, Ordering::Relaxed);
                    }
                    mine
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap_or_default())
            .collect()
    });
    read.sort_by_key(|(at, ..)| *at);
    let mut groups: Vec<Option<Group>> = groups.into_iter().map(Some).collect();
    let mut items: Vec<Item> = read
        .into_iter()
        .filter_map(|(at, kind, facts)| {
            let mut group = groups[at].take()?;
            group.kind = kind;
            Some(Item {
                group,
                facts,
                copy_of: None,
            })
        })
        .collect();
    places(&mut items);
    events(&mut items);
    items
}

fn read_one(group: &Group, media: &mut media::Reader) -> (Kind, Facts) {
    let mut facts = Facts::default();
    let stem = scan::stem(&group.main.path);
    let mut kind = group.kind;
    // A broken file can make a reader fail in any way. It still has a name.
    let inside = catch_unwind(AssertUnwindSafe(|| {
        let mut facts = Facts::default();
        match kind {
            Kind::Photo | Kind::Picture | Kind::Video => media.read(group, &mut facts),
            Kind::Music => music::read(&group.main.path, &mut facts),
            Kind::Document | Kind::Book => document::read(&group.main, &mut facts),
            _ => {}
        }
        facts
    }));
    match inside {
        Ok(inside) => facts = inside,
        Err(_) => *media = media::Reader::default(),
    }
    match kind {
        Kind::Photo | Kind::Picture | Kind::Video if names::is_screenshot(&stem) => {
            kind = Kind::Screenshot;
        }
        Kind::Photo => {
            let ending = scan::ending(&group.main.path);
            let sure =
                scan::RAW.contains(&ending.as_str()) || matches!(ending.as_str(), "heic" | "heif");
            if !sure && facts.known("camera").is_none() && !names::from_camera(&stem) {
                kind = Kind::Picture;
            }
        }
        // An iPhone saves only its screenshots as PNG.
        Kind::Picture if names::from_camera(&stem) && scan::ending(&group.main.path) == "png" => {
            kind = Kind::Screenshot;
        }
        Kind::Video => kind = film_or_series(&stem, &mut facts),
        _ => {}
    }
    if let Some((time, clock)) = names::date(&stem) {
        facts.date(time, clock, Source::Name);
    }
    if let Some(time) = local(group.main.changed) {
        facts.date(time, true, Source::Disk);
    }
    (kind, facts)
}

/// `None` for a date that no calendar has. Some disks can hold one.
fn local(time: SystemTime) -> Option<NaiveDateTime> {
    const FAR: i64 = 100_000_000_000;
    let seconds = match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_secs()).ok()?,
        Err(before) => -i64::try_from(before.duration().as_secs()).ok()?,
    };
    let time = DateTime::from_timestamp(seconds, 0).filter(|_| seconds.abs() < FAR)?;
    Some(time.with_timezone(&Local).naive_local())
}

fn film_or_series(stem: &str, facts: &mut Facts) -> Kind {
    if let Some(found) = names::episode(stem) {
        facts.set("series", found.series);
        facts.set("season", format!("{:02}", found.season));
        let (first, last) = found.episodes;
        facts.set(
            "episode",
            if last > first {
                format!("{first:02}-E{last:02}")
            } else {
                format!("{first:02}")
            },
        );
        if let Some(title) = found.title {
            facts.set("episode title", title);
        }
        return Kind::Series;
    }
    if let Some((title, year)) = names::film(stem) {
        facts.set("film", title);
        facts.set("film year", year.to_string());
        return Kind::Film;
    }
    Kind::Video
}

fn places(items: &mut [Item]) {
    if items.iter().all(|item| item.facts.spot.is_none()) {
        return;
    }
    let places = Places::load();
    // Thousands of photos come from a few places.
    let mut seen: HashMap<(i64, i64), Option<[String; 3]>> = HashMap::new();
    for facts in items.iter_mut().map(|item| &mut item.facts) {
        let Some((latitude, longitude)) = facts.spot else {
            continue;
        };
        let near = |degrees: f64| (degrees * 200.0).round() as i64;
        let place = seen
            .entry((near(latitude), near(longitude)))
            .or_insert_with(|| {
                places
                    .at((latitude, longitude))
                    .map(|place| [place.city, place.region, place.country])
            });
        if let Some([city, region, country]) = place {
            facts.set("city", city.as_str());
            facts.set("region", region.as_str());
            facts.set("country", country.as_str());
        }
    }
}

/// Finds the pauses between events. A pause counts when it is much longer than
/// the ones around it (Platt, Czerwinski and Field: PhotoTOC, 2002).
fn events(items: &mut [Item]) {
    const AROUND: usize = 10;
    // ln(17), from the paper.
    const MUCH: f64 = 2.833;
    let mut order: Vec<(NaiveDateTime, usize)> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| matches!(item.kind(), Kind::Photo | Kind::Video))
        .filter_map(|(at, item)| {
            let when = item
                .facts
                .when
                .filter(|when| when.clock && when.source > Source::Disk)?;
            Some((when.time, at))
        })
        .collect();
    order.sort();
    let gaps: Vec<f64> = order
        .windows(2)
        .map(|pair| ((pair[1].0 - pair[0].0).num_seconds().max(1) as f64).ln())
        .collect();
    let mut start = 0;
    for end in 0..order.len() {
        let last = end + 1 == order.len();
        let pause = !last && {
            let near = &gaps[end.saturating_sub(AROUND)..(end + AROUND + 1).min(gaps.len())];
            let usual = near.iter().sum::<f64>() / near.len() as f64;
            // Never cut inside two hours, and always after two days.
            const TWO_HOURS: f64 = 7200.0;
            const TWO_DAYS: f64 = 172_800.0;
            let gap = gaps[end];
            gap >= TWO_DAYS.ln() || (gap >= TWO_HOURS.ln() && gap >= MUCH + usual)
        };
        if last || pause {
            name_event(items, &order[start..=end]);
            start = end + 1;
        }
    }
}

/// `2024-07-12 Gothenburg`, or `2024-07-12 to 07-15 Gothenburg`.
fn name_event(items: &mut [Item], event: &[(NaiveDateTime, usize)]) {
    let (Some(first), Some(last)) = (event.first(), event.last()) else {
        return;
    };
    let mut name = first.0.format("%Y-%m-%d").to_string();
    if last.0.date() != first.0.date() {
        name += &last.0.format(" to %m-%d").to_string();
    }
    let mut cities: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, at) in event {
        if let Some(city) = items[*at].facts.known("city") {
            *cities.entry(city).or_default() += 1;
        }
    }
    if let Some((city, _)) = cities.into_iter().max_by_key(|(_, count)| *count) {
        name = format!("{name} {city}");
    }
    for (_, at) in event {
        items[*at].facts.set("event", name.as_str());
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    /// An item without a file behind it.
    pub fn item(path: &str, kind: Kind, facts: &[(&'static str, &str)]) -> Item {
        let main = scan::File {
            path: Path::new(path).to_owned(),
            size: 10,
            changed: SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000),
        };
        let mut known = Facts::default();
        for (name, value) in facts {
            known.set(name, *value);
        }
        Item {
            group: Group {
                main,
                followers: Vec::new(),
                kind,
            },
            facts: known,
            copy_of: None,
        }
    }

    fn photo(time: &str, city: &str) -> Item {
        let mut item = item(&format!("/{time}.jpg"), Kind::Photo, &[("city", city)]);
        let time = NaiveDateTime::parse_from_str(time, "%Y-%m-%d %H:%M").unwrap();
        item.facts.date(time, true, Source::Inside);
        item
    }

    #[test]
    fn a_long_pause_starts_a_new_event() {
        let mut items = vec![
            photo("2024-07-12 10:00", "Gothenburg"),
            photo("2024-07-12 10:05", "Gothenburg"),
            photo("2024-07-12 11:30", "Molndal"),
            photo("2024-07-20 18:00", ""),
            photo("2024-07-20 18:01", ""),
            photo("2024-07-20 23:59", ""),
            photo("2024-07-21 00:10", ""),
        ];
        events(&mut items);
        let names: Vec<_> = items
            .iter()
            .map(|i| i.facts.known("event").unwrap())
            .collect();
        assert_eq!(names[..3], ["2024-07-12 Gothenburg"; 3]);
        assert_eq!(names[3..], ["2024-07-20 to 07-21"; 4]);
    }

    #[test]
    fn the_better_date_wins() {
        let day = |text| NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap();
        let mut facts = Facts::default();
        facts.date(day("2024-01-02 03:04"), true, Source::Inside);
        facts.date(day("2023-01-02 03:04"), true, Source::Disk);
        assert_eq!(facts.by_time("date").unwrap(), "2024-01-02");
        facts.date(day("1970-01-01 00:00"), true, Source::Sidecar);
        assert_eq!(facts.by_time("time").unwrap(), "03.04.00");
        assert_eq!(facts.by_time("month name").unwrap(), "January");
    }

    #[test]
    fn names_decide_when_nothing_else_does() {
        let folder = tempfile::tempdir().unwrap();
        for name in [
            "Show.S01E02.1080p.mkv",
            "Film (2019).mkv",
            "clip.mp4",
            "Screenshot_20240712-153012.png",
            "logo.jpg",
            "IMG_20240712_153012.jpg",
            "Robyn - Honey.mp3",
        ] {
            std::fs::write(folder.path().join(name), name).unwrap();
        }
        let (stop, count) = (AtomicBool::new(false), AtomicU64::new(0));
        let found = scan::scan(folder.path(), true, &stop, &count);
        let items = read(found.groups, &stop, &count);
        let kind = |name: &str| {
            let item = items
                .iter()
                .find(|item| item.group.main.path.ends_with(name))
                .unwrap();
            (item.kind(), item)
        };
        assert_eq!(kind("Show.S01E02.1080p.mkv").0, Kind::Series);
        assert_eq!(kind("Film (2019).mkv").0, Kind::Film);
        assert_eq!(kind("clip.mp4").0, Kind::Video);
        assert_eq!(kind("Screenshot_20240712-153012.png").0, Kind::Screenshot);
        assert_eq!(kind("logo.jpg").0, Kind::Picture);
        let (photo, item) = kind("IMG_20240712_153012.jpg");
        assert_eq!(
            (photo, item.fact("date").as_deref()),
            (Kind::Photo, Some("2024-07-12"))
        );
        assert_eq!(item.facts.when.unwrap().source, Source::Name);
        assert_eq!(
            kind("Robyn - Honey.mp3").1.fact("artist").as_deref(),
            Some("Robyn")
        );
    }

    #[test]
    fn a_date_that_cannot_be_is_no_date() {
        // Windows cannot even hold the second one.
        let after = |seconds| {
            let time = UNIX_EPOCH.checked_add(Duration::from_secs(seconds));
            time.and_then(local)
        };
        assert!(after(1_700_000_000).is_some());
        assert_eq!(after(900_000_000_000_000), None);
        assert!(local(UNIX_EPOCH - Duration::from_secs(1_000_000_000)).is_some());
    }
}
