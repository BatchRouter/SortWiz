//! Asks music, series and film services about files that do not say enough
//! themselves. Nothing here runs until the person switches a service on.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;
use wiz_base::save;

use crate::facts::Item;
use crate::scan::Kind;
use crate::settings::Online;
use crate::sound;

/// The key of the app for AcoustID, when the build has one.
pub const ACOUSTID_APP: Option<&str> = option_env!("SORTWIZ_ACOUSTID_APP");

/// The services ask programs to say who they are.
const AGENT: &str = concat!(
    "SortWiz/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/BatchRouter/SortWiz)"
);
/// TMDB allows half a year at most.
const KEEP: Duration = Duration::from_secs(30 * 24 * 3600);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Service {
    MusicBrainz,
    AcoustId,
    TvMaze,
    Tmdb,
}

impl Service {
    fn name(self) -> &'static str {
        match self {
            Self::MusicBrainz => "MusicBrainz",
            Self::AcoustId => "AcoustID",
            Self::TvMaze => "TVmaze",
            Self::Tmdb => "TMDB",
        }
    }

    /// The least time between two questions that the service asks for.
    fn pause(self) -> Duration {
        Duration::from_millis(match self {
            Self::MusicBrainz => 1100,
            Self::AcoustId => 400,
            Self::TvMaze => 550,
            Self::Tmdb => 50,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Trouble {
    Offline,
    /// The key is wrong or missing.
    Refused,
    Busy,
}

pub struct Client {
    cache: PathBuf,
    asked: HashMap<Service, Instant>,
    /// Services that do not answer are not asked again in this run.
    out: BTreeMap<&'static str, &'static str>,
}

struct Question<'a> {
    service: Service,
    address: &'a str,
    /// Names and values that may be written down.
    open: &'a [(&'a str, &'a str)],
    /// Keys. They stay out of the cache and the list of running programs.
    secret: &'a [(&'a str, &'a str)],
    post: bool,
}

impl Client {
    pub fn new(cache: &Path) -> Self {
        Self {
            cache: cache.join("answers"),
            asked: HashMap::new(),
            out: BTreeMap::new(),
        }
    }

    /// `None` when the service has no answer or cannot be asked.
    fn ask(&mut self, question: &Question<'_>) -> Option<Value> {
        let name = question.service.name();
        if self.out.contains_key(name) {
            return None;
        }
        let open = join(question.open);
        let id = blake3::hash(format!("{}?{open}", question.address).as_bytes()).to_hex();
        let file = self.cache.join(format!("{}.json", &id[..32]));
        let fresh = fs::metadata(&file)
            .and_then(|meta| meta.modified())
            .is_ok_and(|time| {
                SystemTime::now()
                    .duration_since(time)
                    .is_ok_and(|age| age < KEEP)
            });
        if fresh
            && let Some(value) = fs::read(&file)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
        {
            return Some(value);
        }
        for attempt in 0..3 {
            if let Some(last) = self.asked.get(&question.service) {
                let pause = question.service.pause() * (1 + 2 * attempt);
                std::thread::sleep(pause.saturating_sub(last.elapsed()));
            }
            let answer = curl(question, &open);
            self.asked.insert(question.service, Instant::now());
            match answer {
                Ok(value) => {
                    let _ = fs::create_dir_all(&self.cache);
                    let _ = save::replace(&file, value.to_string().as_bytes());
                    return Some(value);
                }
                Err(Trouble::Busy) => {}
                Err(Trouble::Offline) => {
                    self.out.insert(name, "There is no connection.");
                    return None;
                }
                Err(Trouble::Refused) => {
                    self.out.insert(name, "It did not accept the key.");
                    return None;
                }
            }
        }
        self.out.insert(name, "It is too busy right now.");
        None
    }
}

fn join(pairs: &[(&str, &str)]) -> String {
    let pairs: Vec<String> = pairs
        .iter()
        .map(|(name, value)| format!("{name}={}", encode(value)))
        .collect();
    pairs.join("&")
}

fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            out += &format!("%{byte:02X}");
        }
    }
    out
}

/// The computer's own `curl`, from a system folder first, so that a file next
/// to the app is never picked up.
fn program() -> Option<PathBuf> {
    if cfg!(windows) {
        let path = PathBuf::from(std::env::var_os("SystemRoot")?)
            .join("System32")
            .join("curl.exe");
        return path.is_file().then_some(path);
    }
    let paths = std::env::var_os("PATH").unwrap_or_default();
    std::iter::once(PathBuf::from("/usr/bin"))
        .chain(std::env::split_paths(&paths).filter(|folder| folder.is_absolute()))
        .map(|folder| folder.join("curl"))
        .find(|path| path.is_file())
}

fn curl(question: &Question<'_>, open: &str) -> Result<Value, Trouble> {
    let secret = join(question.secret);
    let all = [open, &secret]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("&");
    // Everything in here is letters, numbers and percent signs by now.
    let config = if question.post {
        format!("url = \"{}\"\ndata = \"{all}\"\n", question.address)
    } else {
        format!("url = \"{}?{all}\"\n", question.address)
    };
    let mut command = Command::new(program().ok_or(Trouble::Offline)?);
    // `-q` has to be first: it keeps a person's curl settings file out.
    command
        .args([
            "-q",
            "--silent",
            "--globoff",
            "--proto",
            "=https",
            "--connect-timeout",
            "15",
        ])
        .args([
            "--max-time",
            "30",
            "--max-filesize",
            "8388608",
            "--user-agent",
            AGENT,
        ])
        .args(["--write-out", "\n%{http_code}", "--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    let mut child = command.spawn().map_err(|_| Trouble::Offline)?;
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(config.as_bytes());
    }
    let output = child.wait_with_output().map_err(|_| Trouble::Offline)?;
    if !output.status.success() {
        return Err(Trouble::Offline);
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let (body, code) = text.rsplit_once('\n').ok_or(Trouble::Offline)?;
    read_answer(code.trim(), body)
}

fn read_answer(code: &str, body: &str) -> Result<Value, Trouble> {
    let value: Option<Value> = serde_json::from_str(body).ok();
    match code {
        "200" => {
            let value = value.ok_or(Trouble::Busy)?;
            // MusicBrainz says that it is busy with a normal answer.
            if value["error"]
                .as_str()
                .is_some_and(|text| text.contains("busy"))
            {
                return Err(Trouble::Busy);
            }
            Ok(value)
        }
        "404" => Ok(Value::Null),
        "429" | "500" | "502" | "503" | "504" => Err(Trouble::Busy),
        "400" | "401" | "403" => Err(Trouble::Refused),
        _ => Err(Trouble::Offline),
    }
}

/// How alike two names are, from 0 to 1. Capitals, dots and "The" say nothing.
fn alike(a: &str, b: &str) -> f32 {
    let plain = |text: &str| -> Vec<char> {
        let text = text.to_lowercase().replace('&', " and ");
        let words = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty() && *w != "the");
        words.collect::<Vec<_>>().join(" ").chars().collect()
    };
    let (a, b) = (plain(a), plain(b));
    if a == b {
        return if a.is_empty() { 0.0 } else { 1.0 };
    }
    // Pairs of letters that both have (Dice).
    let mut pairs: HashMap<(char, char), i32> = HashMap::new();
    for pair in a.windows(2) {
        *pairs.entry((pair[0], pair[1])).or_default() += 1;
    }
    let shared = b.windows(2).filter(|pair| {
        let count = pairs.entry((pair[0], pair[1])).or_default();
        *count -= 1;
        *count >= 0
    });
    2.0 * shared.count() as f32 / (a.len() + b.len()).saturating_sub(2).max(1) as f32
}

/// From here on two names mean the same thing.
const SURE: f32 = 0.85;

#[derive(Debug, Default, PartialEq)]
struct Song {
    title: String,
    artist: String,
    album: Option<String>,
    album_artist: Option<String>,
    track: Option<u32>,
    year: Option<String>,
}

/// Fills in what is missing. `count` is what is done and what there is.
/// Returns a sentence about each service that did not answer.
pub fn look_up(
    items: &mut [Item],
    online: &Online,
    cache: &Path,
    stop: &AtomicBool,
    count: &(AtomicU64, AtomicU64),
) -> Vec<String> {
    let mut client = Client::new(cache);
    let wanted: Vec<usize> = (0..items.len())
        .filter(|at| wants(&items[*at], online))
        .collect();
    count.0.store(0, Ordering::Relaxed);
    count.1.store(wanted.len() as u64, Ordering::Relaxed);
    for at in wanted {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let item = &mut items[at];
        match item.kind() {
            Kind::Music => music(&mut client, item, online),
            Kind::Series => series(&mut client, item),
            Kind::Film => film(&mut client, item, &online.tmdb),
            _ => {}
        }
        count.0.fetch_add(1, Ordering::Relaxed);
    }
    client
        .out
        .iter()
        .map(|(name, reason)| format!("{name} gave no answers. {reason}"))
        .collect()
}

fn wants(item: &Item, online: &Online) -> bool {
    let known = |name| item.facts.known(name).is_some();
    match item.kind() {
        Kind::Music => online.music && !(known("artist") && known("album")),
        Kind::Series => online.series && known("series"),
        Kind::Film => online.films && !online.tmdb.trim().is_empty(),
        _ => false,
    }
}

fn music(client: &mut Client, item: &mut Item, online: &Online) {
    let (artist, title) = (item.facts.known("artist"), item.facts.known("title"));
    let found = match (artist, title) {
        (Some(artist), Some(title)) => by_name(client, artist, title),
        // Without an artist only the sound can tell.
        _ => by_sound(client, &item.group.main.path, online),
    };
    let Some(song) = found else { return };
    let facts = &mut item.facts;
    facts.set("title", song.title);
    facts.set("artist", song.artist);
    for (name, value) in [
        ("album", song.album),
        ("album artist", song.album_artist),
        ("year", song.year),
    ] {
        if let Some(value) = value.filter(|_| facts.known(name).is_none()) {
            facts.set(name, value);
        }
    }
    if let Some(track) = song.track.filter(|_| facts.known("track").is_none()) {
        facts.set("track", format!("{track:02}"));
    }
}

fn by_name(client: &mut Client, artist: &str, title: &str) -> Option<Song> {
    let quoted = |text: &str| text.replace(['"', '\\'], " ");
    let query = format!(
        "recording:\"{}\" AND artist:\"{}\"",
        quoted(title),
        quoted(artist)
    );
    let answer = client.ask(&Question {
        service: Service::MusicBrainz,
        address: "https://musicbrainz.org/ws/2/recording",
        open: &[("query", &query), ("fmt", "json"), ("limit", "10")],
        secret: &[],
        post: false,
    })?;
    best_recording(&answer, artist, title)
}

fn credit(value: &Value) -> String {
    let mut name = String::new();
    for part in value.as_array().into_iter().flatten() {
        name += part["name"].as_str().unwrap_or_default();
        name += part["joinphrase"].as_str().unwrap_or_default();
    }
    name
}

/// The oldest real album that has the song, or else the oldest release.
fn best_recording(answer: &Value, artist: &str, title: &str) -> Option<Song> {
    let mut best: Option<((bool, String), Song)> = None;
    for recording in answer["recordings"].as_array()? {
        let (name, by) = (
            recording["title"].as_str()?,
            credit(&recording["artist-credit"]),
        );
        if alike(name, title) < SURE || alike(&by, artist) < SURE {
            continue;
        }
        for release in recording["releases"].as_array().into_iter().flatten() {
            let group = &release["release-group"];
            let plain = group["secondary-types"]
                .as_array()
                .is_none_or(Vec::is_empty);
            let album = group["primary-type"] == "Album" && plain && release["status"] != "Bootleg";
            let date = release["date"]
                .as_str()
                .filter(|date| date.get(..4).is_some())
                .unwrap_or("9999");
            // False sorts first.
            let rank = (!album, date.to_owned());
            if best.as_ref().is_some_and(|(known, _)| *known <= rank) {
                continue;
            }
            let track = release["media"][0]["track"][0]["number"].as_str();
            let whole = credit(&release["artist-credit"]);
            best = Some((
                rank,
                Song {
                    title: name.to_owned(),
                    artist: by.clone(),
                    album: release["title"].as_str().map(str::to_owned),
                    album_artist: Some(if whole.is_empty() { by.clone() } else { whole }),
                    track: track.and_then(|track| track.parse().ok()),
                    year: (date != "9999").then(|| date[..4].to_owned()),
                },
            ));
        }
    }
    best.map(|(_, song)| song)
}

fn by_sound(client: &mut Client, path: &Path, online: &Online) -> Option<Song> {
    let app = ACOUSTID_APP.unwrap_or(online.acoustid_app.trim());
    let user = online.acoustid_user.trim();
    if app.is_empty() {
        return None;
    }
    let print = sound::print(path)?;
    let secret = [("client", app), ("user", user)];
    let answer = client.ask(&Question {
        service: Service::AcoustId,
        address: "https://api.acoustid.org/v2/lookup",
        open: &[
            ("format", "json"),
            ("meta", "recordings releasegroups compress"),
            ("duration", &print.seconds.to_string()),
            ("fingerprint", &print.text),
        ],
        secret: if user.is_empty() {
            &secret[..1]
        } else {
            &secret
        },
        post: true,
    })?;
    heard(&answer)
}

/// Only an answer that is good and well ahead of the next one counts.
fn heard(answer: &Value) -> Option<Song> {
    let results = answer["results"].as_array()?;
    let score = |at: usize| {
        results
            .get(at)
            .and_then(|r| r["score"].as_f64())
            .unwrap_or(0.0)
    };
    if score(0) < 0.85 || score(0) - score(1) < 0.1 {
        return None;
    }
    let recordings = results[0]["recordings"].as_array()?;
    let first = recordings
        .iter()
        .find(|r| r["title"].is_string() && !credit(&r["artists"]).is_empty())?;
    let artist = credit(&first["artists"]);
    let title = first["title"].as_str()?.to_owned();
    let same = |r: &&Value| r["title"].as_str().is_none_or(|t| alike(t, &title) >= SURE);
    if !recordings.iter().all(|r| same(&r)) {
        return None;
    }
    let groups = first["releasegroups"].as_array();
    let album = groups.into_iter().flatten().find(|group| {
        group["type"] == "Album" && group["secondarytypes"].as_array().is_none_or(Vec::is_empty)
    });
    Some(Song {
        album: album
            .and_then(|album| album["title"].as_str())
            .map(str::to_owned),
        album_artist: album
            .map(|album| credit(&album["artists"]))
            .filter(|name| !name.is_empty()),
        title,
        artist,
        ..Default::default()
    })
}

fn series(client: &mut Client, item: &mut Item) {
    let Some(name) = item.facts.known("series").map(str::to_owned) else {
        return;
    };
    let Some(show) = client.ask(&Question {
        service: Service::TvMaze,
        address: "https://api.tvmaze.com/singlesearch/shows",
        open: &[("q", &name), ("embed", "episodes")],
        secret: &[],
        post: false,
    }) else {
        return;
    };
    let Some(title) = show["name"]
        .as_str()
        .filter(|title| alike(title, &name) >= SURE)
    else {
        return;
    };
    let number = |fact| {
        item.facts
            .known(fact)
            .and_then(|text| text.get(..2)?.parse::<u64>().ok())
    };
    let (season, episode) = (number("season"), number("episode"));
    let episodes = show["_embedded"]["episodes"].as_array();
    let found = episodes
        .into_iter()
        .flatten()
        .find(|entry| entry["season"].as_u64() == season && entry["number"].as_u64() == episode);
    let episode = found
        .and_then(|entry| entry["name"].as_str())
        .map(str::to_owned);
    item.facts.set("series", title);
    if let Some(episode) = episode {
        item.facts.set("episode title", episode);
    }
}

fn film(client: &mut Client, item: &mut Item, key: &str) {
    let (Some(title), Some(year)) = (item.facts.known("film"), item.facts.known("film year"))
    else {
        return;
    };
    let (title, year) = (title.to_owned(), year.to_owned());
    let answer = client.ask(&Question {
        service: Service::Tmdb,
        address: "https://api.themoviedb.org/3/search/movie",
        open: &[("query", &title), ("include_adult", "false")],
        secret: &[("api_key", key.trim())],
        post: false,
    });
    let year: i32 = year.parse().unwrap_or(0);
    let found = answer
        .as_ref()
        .and_then(|a| a["results"].as_array())
        .into_iter()
        .flatten()
        .find_map(|film| {
            let name = film["title"].as_str()?;
            let out: i32 = film["release_date"].as_str()?.get(..4)?.parse().ok()?;
            let original = film["original_title"].as_str().unwrap_or(name);
            let same = alike(name, &title).max(alike(original, &title)) >= SURE;
            (same && (out - year).abs() <= 1).then(|| (name.to_owned(), out))
        });
    if let Some((name, year)) = found {
        item.facts.set("film", name);
        item.facts.set("film year", year.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_are_compared_without_the_small_things() {
        assert_eq!(alike("The Office", "the.office"), 1.0);
        assert!(alike("Dancing on My Own", "Dancing On My Own (Radio Edit)") < SURE);
        assert!(
            alike("Björk", "Bjork") < 1.0
                && alike("Simon & Garfunkel", "Simon and Garfunkel") == 1.0
        );
        assert!(alike("Severance", "Perseverance") < SURE);
        assert_eq!(alike("", ""), 0.0);
    }

    #[test]
    fn the_first_real_album_wins() {
        let release = |title: &str, kind: &str, more: Value, date: &str| {
            json!({"title": title, "status": "Official", "date": date,
                "release-group": {"primary-type": kind, "secondary-types": more},
                "media": [{"track": [{"number": "5"}]}]})
        };
        let recording = |artist: &str, releases: Vec<Value>| json!({"title": "Honey", "artist-credit": [{"name": artist}], "releases": releases});
        let answer = json!({"recordings": [
            recording("Somebody", vec![release("Wrong", "Album", json!([]), "1999")]),
            recording("Robyn", vec![
                release("Single", "Single", json!([]), "2018-09-26"),
                release("Hits", "Album", json!(["Compilation"]), "2017"),
                release("Honey", "Album", json!([]), "2018-10-26"),
                release("Honey again", "Album", json!([]), "2020"),
                release("Broken date", "Album", json!([]), "199é"),
            ]),
        ]});
        let song = best_recording(&answer, "robyn", "honey").unwrap();
        assert_eq!(
            (song.album.as_deref(), song.track, song.year.as_deref()),
            (Some("Honey"), Some(5), Some("2018"))
        );
        assert_eq!(best_recording(&answer, "Nobody", "Honey"), None);
    }

    #[test]
    fn a_doubtful_sound_is_not_used() {
        let result = |score: f64, title: &str| {
            json!({"score": score, "recordings": [{"title": title, "artists": [{"name": "Robyn"}],
                "releasegroups": [{"title": "Honey", "type": "Album"}]}]})
        };
        let song =
            heard(&json!({"results": [result(0.97, "Honey"), result(0.4, "Other")]})).unwrap();
        assert_eq!(
            (song.artist.as_str(), song.album.as_deref()),
            ("Robyn", Some("Honey"))
        );
        assert_eq!(
            heard(&json!({"results": [result(0.97, "Honey"), result(0.95, "Other")]})),
            None
        );
        assert_eq!(heard(&json!({"results": [result(0.5, "Honey")]})), None);
        assert_eq!(heard(&json!({"results": []})), None);
    }

    #[test]
    fn answers_and_troubles() {
        assert_eq!(read_answer("200", "{\"a\":1}").unwrap()["a"], 1);
        assert_eq!(read_answer("404", "x"), Ok(Value::Null));
        assert_eq!(
            read_answer("200", "{\"error\":\"The server is currently busy.\"}"),
            Err(Trouble::Busy)
        );
        assert_eq!(read_answer("401", "{}"), Err(Trouble::Refused));
        assert_eq!(encode("a b&\"ö"), "a%20b%26%22%C3%B6");
    }

    /// Asks the real services: `cargo test -- --ignored real`.
    #[test]
    #[ignore = "uses the internet"]
    fn real_services_answer() {
        let cache = tempfile::tempdir().unwrap();
        let mut client = Client::new(cache.path());
        let song = by_name(&mut client, "Robyn", "Dancing On My Own").unwrap();
        assert_eq!(song.artist, "Robyn");
        assert!(song.album.is_some());
        let mut item = crate::facts::tests::item(
            "/x.mkv",
            Kind::Series,
            &[("series", "severance"), ("season", "01"), ("episode", "01")],
        );
        series(&mut client, &mut item);
        assert_eq!(item.facts.known("series"), Some("Severance"));
        assert!(item.facts.known("episode title").is_some());
        assert_eq!(client.out, BTreeMap::new());
    }
}
