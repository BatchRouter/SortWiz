//! How a person wants their files sorted, kept between runs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::facts;
use crate::pattern::{Pattern, Problem};
use crate::scan::Kind;

#[derive(Clone, Debug)]
pub struct Folders {
    pub config: PathBuf,
    /// The history. It is what Undo works from, so it is no cache.
    pub data: PathBuf,
    pub cache: PathBuf,
}

/// The per-user folders of this system.
pub fn folders() -> Folders {
    let env = |key| {
        std::env::var_os(key)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let home = env(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let under_home = |rest: &str| home.as_ref().map(|home| home.join(rest));
    let support = || under_home("Library/Application Support");
    let (config, data, cache) = if cfg!(windows) {
        (
            env("APPDATA"),
            env("LOCALAPPDATA"),
            env("LOCALAPPDATA").map(|path| path.join("Cache")),
        )
    } else if cfg!(target_os = "macos") {
        (support(), support(), under_home("Library/Caches"))
    } else {
        (
            env("XDG_CONFIG_HOME").or_else(|| under_home(".config")),
            env("XDG_DATA_HOME").or_else(|| under_home(".local/share")),
            env("XDG_CACHE_HOME").or_else(|| under_home(".cache")),
        )
    };
    let place = |path: Option<PathBuf>| path.unwrap_or_else(std::env::temp_dir).join("SortWiz");
    Folders {
        config: place(config),
        data: place(data).join("history"),
        cache: place(cache),
    }
}

/// What happens to one kind of file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Order {
    pub on: bool,
    pub folders: String,
    pub name: String,
}

/// The person's own wish for files with certain words.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    /// Separated by commas. One of them is enough.
    pub words: String,
    pub folders: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Copies {
    /// Into a folder of their own.
    #[default]
    Aside,
    /// Stay where they are.
    Stay,
    /// Sorted like all other files.
    Sort,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Online {
    pub music: bool,
    pub series: bool,
    pub films: bool,
    /// Keys the person got from the services.
    pub acoustid_app: String,
    pub acoustid_user: String,
    pub tmdb: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub kinds: BTreeMap<Kind, Order>,
    pub rules: Vec<Rule>,
    pub copies: Copies,
    /// Look in the folders inside the folder too.
    pub deep: bool,
    /// Remove folders that are empty afterwards.
    pub tidy: bool,
    /// Copy instead of move.
    pub keep: bool,
    pub online: Online,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            kinds: Kind::ALL
                .into_iter()
                .map(|kind| (kind, standard(kind)))
                .collect(),
            rules: Vec::new(),
            copies: Copies::default(),
            deep: true,
            tidy: true,
            keep: false,
            online: Online::default(),
        }
    }
}

pub const KEEP_NAME: &str = "{name}";

/// Ready-made folders for a kind: a name and a pattern. The first is standard.
pub fn layouts(kind: Kind) -> &'static [(&'static str, &'static str)] {
    match kind {
        Kind::Photo => &[
            ("By event", "Photos/{year}/{event|date}"),
            ("By month", "Photos/{year}/{year}-{month}"),
            ("By day", "Photos/{year}/{date}"),
            ("By place", "Photos/{country|\"No place\"}[/{city}]"),
            ("By camera", "Photos/{camera|\"Unknown camera\"}/{year}"),
            ("All together", "Photos"),
        ],
        Kind::Screenshot => &[
            ("All together", "Pictures/Screenshots"),
            ("By month", "Pictures/Screenshots/{year}-{month}"),
        ],
        Kind::Picture => &[
            ("All together", "Pictures"),
            ("By year", "Pictures/{year}"),
            ("By type", "Pictures/{ending}"),
        ],
        Kind::Video => &[
            ("By year", "Videos/{year}"),
            ("With the photos", "Photos/{year}/{event|date}"),
            ("By month", "Videos/{year}/{year}-{month}"),
            ("All together", "Videos"),
        ],
        Kind::Film => &[
            ("One folder each", "Films/{film} ({film year})"),
            ("By year", "Films/{film year}"),
            ("All together", "Films"),
        ],
        Kind::Series => &[
            ("By season", "Series/{series}/Season {season}"),
            ("By series", "Series/{series}"),
        ],
        Kind::Music => &[
            (
                "By artist and album",
                "Music/{album artist|artist|\"Unknown artist\"}/{album|\"Singles\"}",
            ),
            ("By artist", "Music/{artist|\"Unknown artist\"}"),
            (
                "By genre",
                "Music/{genre|\"No genre\"}/{album artist|artist|\"Unknown artist\"}",
            ),
            ("All together", "Music"),
        ],
        Kind::Document => &[
            ("By what it is", "Documents/{document type|\"Other\"}"),
            (
                "By what it is and year",
                "Documents/{document type|\"Other\"}/{year}",
            ),
            ("By year", "Documents/{year}"),
            ("By author", "Documents/{author|\"No author\"}"),
            ("By type of file", "Documents/{ending}"),
            ("All together", "Documents"),
        ],
        Kind::Book => &[
            ("By author", "Books/{author|\"No author\"}"),
            ("All together", "Books"),
        ],
        Kind::Archive => &[
            ("All together", "Archives"),
            ("By type", "Archives/{ending}"),
        ],
        Kind::Program => &[
            ("All together", "Programs"),
            ("By type", "Programs/{ending}"),
        ],
        Kind::Font => &[("All together", "Fonts")],
        Kind::Code => &[("By type", "Code/{ending}"), ("All together", "Code")],
        Kind::Other => &[
            ("By type", "Other/{ending|\"No ending\"}"),
            ("All together", "Other"),
        ],
    }
}

/// Ready-made names for a kind.
pub fn names(kind: Kind) -> &'static [(&'static str, &'static str)] {
    match kind {
        Kind::Photo | Kind::Video => &[
            ("Keep the name", KEEP_NAME),
            ("Date and time", "{date}[ {time}]"),
            ("Date, time and place", "{date}[ {time}][ {city}]"),
            ("Event and number", "{event|date} {number}"),
            ("Date and name", "{date} {name}"),
        ],
        Kind::Screenshot | Kind::Picture => &[
            ("Keep the name", KEEP_NAME),
            ("Date and time", "{date}[ {time}]"),
            ("Date and name", "{date} {name}"),
        ],
        Kind::Film => &[
            ("Title and year", "{film} ({film year})"),
            ("Keep the name", KEEP_NAME),
        ],
        Kind::Series => &[
            (
                "Series and episode",
                "{series} - S{season}E{episode}[ - {episode title}]",
            ),
            ("Episode only", "S{season}E{episode}[ - {episode title}]"),
            ("Keep the name", KEEP_NAME),
        ],
        Kind::Music => &[
            ("Track and title", "[{disc}-][{track} ]{title}"),
            ("Artist and title", "{artist|\"Unknown artist\"} - {title}"),
            (
                "Track, artist and title",
                "[{disc}-][{track} - ][{artist} - ]{title}",
            ),
            ("Keep the name", KEEP_NAME),
        ],
        Kind::Document => &[
            ("Keep the name", KEEP_NAME),
            ("Date and name", "{date} {name}"),
            ("Title inside the file", "{title|name}"),
        ],
        Kind::Book => &[
            ("Keep the name", KEEP_NAME),
            ("Author and title", "[{author} - ]{title|name}"),
        ],
        _ => &[
            ("Keep the name", KEEP_NAME),
            ("Date and name", "{date} {name}"),
        ],
    }
}

fn standard(kind: Kind) -> Order {
    let first = |list: &[(&str, &str)]| list[0].1.to_owned();
    Order {
        on: true,
        folders: first(layouts(kind)),
        name: first(names(kind)),
    }
}

/// Reads a pattern a person wrote.
pub fn read(text: &str) -> Result<Pattern, Problem> {
    Pattern::read(text, facts::is_fact)
}

impl Settings {
    pub fn order(&self, kind: Kind) -> Order {
        self.kinds
            .get(&kind)
            .cloned()
            .unwrap_or_else(|| standard(kind))
    }

    pub fn order_mut(&mut self, kind: Kind) -> &mut Order {
        self.kinds.entry(kind).or_insert_with(|| standard(kind))
    }

    pub fn load(config: &Path) -> Self {
        std::fs::read(config.join("settings.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, config: &Path) -> Result<(), String> {
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(config)?;
            write_new(
                &config.join("settings.json"),
                &serde_json::to_vec_pretty(self)?,
            )
        };
        write()
            .map_err(|_| "Could not save the settings. Check the free space on this disk.".into())
    }
}

/// Writes a file whole or not at all. Only this account can read it, because
/// it can hold a person's keys and the names of their files.
pub fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let temporary = path.with_extension("new");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ready_pattern_can_be_read() {
        for kind in Kind::ALL {
            for (_, text) in layouts(kind).iter().chain(names(kind)) {
                read(text).unwrap_or_else(|problem| panic!("{text}: {problem}"));
            }
        }
    }

    #[test]
    fn settings_come_back_and_broken_ones_do_not_stop_the_app() {
        let folder = tempfile::tempdir().unwrap();
        let mut settings = Settings::load(folder.path());
        assert_eq!(settings, Settings::default());
        settings.order_mut(Kind::Photo).folders = "Bilder/{year}".into();
        settings.rules.push(Rule {
            words: "IKEA".into(),
            folders: "Home".into(),
        });
        settings.save(folder.path()).unwrap();
        assert_eq!(Settings::load(folder.path()), settings);
        std::fs::write(folder.path().join("settings.json"), "{\"deep\":false}").unwrap();
        assert!(!Settings::load(folder.path()).deep);
        std::fs::write(folder.path().join("settings.json"), "{broken").unwrap();
        assert_eq!(Settings::load(folder.path()), Settings::default());
    }
}
