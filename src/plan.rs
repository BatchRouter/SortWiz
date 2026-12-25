//! Decides where every file goes, before anything moves. The window shows this
//! plan, and exactly this plan is carried out.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use unicode_normalization::UnicodeNormalization;

use crate::facts::{Item, Source};
use crate::pattern::Pattern;
use crate::scan::{self, DUPLICATES};
use crate::settings::{self, Copies, Settings};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Move,
    /// It is where it should be.
    Right,
    /// The person switched this kind off.
    Off,
    /// The same content as the file with this path, and put aside.
    Extra(PathBuf),
    /// The same, but it stays where it is.
    Same(PathBuf),
    /// This folder on the way to its new place is a link that leads elsewhere.
    Link(PathBuf),
    /// A fact the pattern needs is not known.
    Missing(String),
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub item: usize,
    pub state: State,
    /// From and to for every file of the group. Empty when it stays.
    pub moves: Vec<(PathBuf, PathBuf)>,
    /// Why somebody should take a second look.
    pub unsure: Option<&'static str>,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub entries: Vec<Entry>,
    /// Mistakes in the patterns, by what they belong to.
    pub problems: Vec<String>,
}

impl Plan {
    pub fn moving(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|entry| !entry.moves.is_empty())
    }
}

/// Two names that some system sees as one.
pub fn key(path: &Path) -> String {
    path.to_string_lossy()
        .nfc()
        .collect::<String>()
        .to_lowercase()
}

/// Finds files with the same content and picks the one that stays.
pub fn find_copies(items: &mut [Item], stop: &AtomicBool) {
    let mut by_size: HashMap<u64, Vec<usize>> = HashMap::new();
    for (at, item) in items.iter().enumerate() {
        if item.group.main.size > 0 {
            by_size.entry(item.group.main.size).or_default().push(at);
        }
    }
    for same_size in by_size.into_values().filter(|list| list.len() > 1) {
        // Most files of one size already differ at the beginning.
        let mut same: HashMap<blake3::Hash, Vec<usize>> = HashMap::new();
        for limit in [Some(64 * 1024), None] {
            let lists = if limit.is_some() {
                vec![same_size.clone()]
            } else {
                std::mem::take(&mut same)
                    .into_values()
                    .filter(|list| list.len() > 1)
                    .collect()
            };
            for at in lists.into_iter().flatten() {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(hash) = hash(&items[at].group.main.path, limit) {
                    same.entry(hash).or_default().push(at);
                }
            }
        }
        for mut list in same.into_values().filter(|list| list.len() > 1) {
            list.sort_by_key(|at| {
                let item = &items[*at];
                let path = &item.group.main.path;
                (
                    names_a_copy(path),
                    // The one with a raw file or a sidecar knows more.
                    std::cmp::Reverse(item.group.followers.len()),
                    path.components().count(),
                    path.clone(),
                )
            });
            for extra in &list[1..] {
                items[*extra].copy_of = Some(list[0]);
            }
        }
    }
}

fn names_a_copy(path: &Path) -> bool {
    crate::names::is_copy(&scan::stem(path))
}

fn hash(path: &Path, limit: Option<u64>) -> Option<blake3::Hash> {
    let mut hasher = blake3::Hasher::new();
    let file = fs::File::open(path).ok()?;
    match limit {
        Some(limit) => hasher.update_reader(file.take(limit)).ok()?,
        None => hasher.update_reader(file).ok()?,
    };
    Some(hasher.finalize())
}

/// Folders that are there already keep the way they are written, so `Music`
/// does not end up next to `music`.
#[derive(Default)]
struct Written {
    folders: HashMap<String, PathBuf>,
    listed: HashMap<PathBuf, HashMap<String, PathBuf>>,
}

impl Written {
    /// `Err` names a link that leads out of `base`.
    fn folder(&mut self, base: &Path, parts: &[String]) -> Result<PathBuf, State> {
        let mut folder = base.to_owned();
        for part in parts {
            let wanted = folder.join(part);
            let key = key(&wanted);
            if let Some(known) = self.folders.get(&key) {
                folder = known.clone();
                continue;
            }
            let there = self.listed.entry(folder.clone()).or_insert_with(|| {
                let entries = fs::read_dir(&folder).into_iter().flatten().flatten();
                entries
                    .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                    .map(|entry| (self::key(&entry.path()), entry.path()))
                    .collect()
            });
            // Windows and macOS find `music` when asked for `Music`.
            let exact = !cfg!(any(windows, target_os = "macos"));
            folder = if exact && wanted.is_dir() {
                wanted
            } else {
                there.get(&key).cloned().unwrap_or(wanted)
            };
            if let Some(link) = scan::link_out(base, &folder) {
                return Err(State::Link(link));
            }
            self.folders.insert(key, folder.clone());
        }
        Ok(folder)
    }
}

struct Wish {
    folder: PathBuf,
    name: Pattern,
    numbered: bool,
    state: State,
}

/// `root` is the folder that was read, `target` where the new folders go.
pub fn make(items: &[Item], target: &Path, settings: &Settings, stop: &AtomicBool) -> Plan {
    let mut plan = Plan::default();
    let mut patterns: HashMap<String, Option<Pattern>> = HashMap::new();
    let mut problems = Vec::new();
    let mut read = |text: &str, place: &str| -> Option<Pattern> {
        let known = patterns.entry(text.to_owned()).or_insert_with(|| {
            settings::read(text)
                .map_err(|problem| problems.push(format!("{place}: {problem}")))
                .ok()
        });
        known.clone()
    };
    let rules: Vec<(Vec<String>, Pattern)> = settings
        .rules
        .iter()
        .filter_map(|rule| {
            let words: Vec<String> = rule
                .words
                .split(',')
                .map(|word| word.trim().to_lowercase())
                .filter(|word| !word.is_empty())
                .collect();
            // A rule somebody is still writing does nothing.
            if words.is_empty() || rule.folders.trim().is_empty() {
                return None;
            }
            Some((words, read(&rule.folders, "Own rule")?))
        })
        .collect();

    let mut written = Written::default();
    let mut wishes: Vec<Result<Wish, State>> = Vec::with_capacity(items.len());
    for item in items {
        wishes.push(wish(
            item,
            items,
            target,
            settings,
            &rules,
            &mut read,
            &mut written,
        ));
    }
    plan.problems = problems;

    // Numbers follow the time, in each folder on its own.
    let mut folders: BTreeMap<&Path, Vec<usize>> = BTreeMap::new();
    for (at, wish) in wishes.iter().enumerate() {
        if let Ok(wish) = wish
            && wish.numbered
        {
            folders.entry(&wish.folder).or_default().push(at);
        }
    }
    let mut numbers: HashMap<usize, String> = HashMap::new();
    for list in folders.values_mut() {
        list.sort_by_key(|at| {
            (
                items[*at].facts.when.map(|when| when.time),
                &items[*at].group.main.path,
            )
        });
        let width = list.len().to_string().len().max(3);
        for (number, at) in list.iter().enumerate() {
            numbers.insert(*at, format!("{:0width$}", number + 1));
        }
    }

    // First the files that stay: nobody else can have their names.
    let mut taken: HashSet<String> = HashSet::new();
    let mut names: Vec<Option<(PathBuf, String)>> = Vec::with_capacity(items.len());
    let mut leaving: HashSet<String> = HashSet::new();
    for (at, (item, wish)) in items.iter().zip(&wishes).enumerate() {
        let name = wish.as_ref().ok().map(|wish| {
            let fact = |name: &str| {
                if name == "number" {
                    numbers.get(&at).cloned()
                } else {
                    item.fact(name)
                }
            };
            // A name without its facts is worse than the one it has.
            let name = wish.name.fill(&fact).ok().map(|parts| parts.join(" "));
            let name = name
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| scan::stem(&item.group.main.path));
            (wish.folder.clone(), name)
        });
        let stays = name.as_ref().is_none_or(|(folder, name)| {
            targets(item, folder, name)
                .iter()
                .all(|(from, to)| from == to)
        });
        for file in item.group.files() {
            if stays {
                taken.insert(key(&file.path))
            } else {
                leaving.insert(key(&file.path))
            };
        }
        names.push(if stays { None } else { name });
    }
    for (at, ((item, wish), name)) in items.iter().zip(wishes).zip(names).enumerate() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let unsure = item
            .facts
            .when
            .filter(|when| when.source == Source::Disk)
            .map(|when| when.source.reason());
        let mut entry = Entry {
            item: at,
            state: State::Right,
            moves: Vec::new(),
            unsure: None,
        };
        match (wish, name) {
            (Err(state), _) => entry.state = state,
            (Ok(_), None) => {}
            (Ok(wish), Some((folder, name))) => {
                place(item, &folder, &name, &mut taken, &leaving, &mut entry);
                if !entry.moves.is_empty() {
                    if entry.state == State::Right {
                        entry.state = wish.state;
                    }
                    let order = settings.order(item.kind());
                    let dated = [
                        "{year", "{month", "{day", "{date", "{time", "{event", "{week",
                    ]
                    .iter()
                    .any(|fact| order.folders.contains(fact) || order.name.contains(fact));
                    entry.unsure = unsure.filter(|_| dated);
                }
            }
        }
        plan.entries.push(entry);
    }
    plan
}

fn wish(
    item: &Item,
    items: &[Item],
    target: &Path,
    settings: &Settings,
    rules: &[(Vec<String>, Pattern)],
    read: &mut impl FnMut(&str, &str) -> Option<Pattern>,
    written: &mut Written,
) -> Result<Wish, State> {
    let kind = item.kind();
    let order = settings.order(kind);
    let keep = read(settings::KEEP_NAME, kind.name()).ok_or(State::Off)?;
    if let Some(original) = item.copy_of {
        let original = items[original].group.main.path.clone();
        match settings.copies {
            Copies::Aside => {
                let folder = written.folder(target, &[DUPLICATES.to_owned()])?;
                return Ok(Wish {
                    folder,
                    name: keep,
                    numbered: false,
                    state: State::Extra(original),
                });
            }
            Copies::Stay => return Err(State::Same(original)),
            Copies::Sort => {}
        }
    }
    let rule = rules.iter().find(|(words, _)| {
        let text = [Some(scan::name(&item.group.main.path))]
            .into_iter()
            .chain(["title", "author", "artist", "album"].map(|fact| item.fact(fact)))
            .flatten()
            .collect::<Vec<_>>()
            .join("\n")
            .to_lowercase();
        words.iter().any(|word| text.contains(word))
    });
    if rule.is_none() && !order.on {
        return Err(State::Off);
    }
    let folders = match rule {
        Some((_, pattern)) => pattern.clone(),
        None => read(&order.folders, kind.name()).ok_or(State::Off)?,
    };
    let name = read(&order.name, kind.name()).ok_or(State::Off)?;
    let parts = folders
        .fill(&|name| item.fact(name))
        .map_err(State::Missing)?;
    let numbered = name.facts().contains(&"number");
    Ok(Wish {
        folder: written.folder(target, &parts)?,
        name,
        numbered,
        state: State::Move,
    })
}

/// Where each file of the group ends up. What follows the name stays:
/// `film.en.srt` keeps its `.en.srt`.
fn targets(item: &Item, folder: &Path, name: &str) -> Vec<(PathBuf, PathBuf)> {
    let stem = scan::stem(&item.group.main.path);
    item.group
        .files()
        .map(|file| {
            let old = scan::name(&file.path);
            let rest = match old.get(..stem.len()) {
                Some(start) if start.to_lowercase() == stem.to_lowercase() => {
                    old[stem.len()..].to_owned()
                }
                _ => format!(".{}", scan::ending(&file.path)),
            };
            (file.path.clone(), folder.join(format!("{name}{rest}")))
        })
        .collect()
}

/// Finds the first free name: `photo`, `photo (2)`, `photo (3)`.
fn place(
    item: &Item,
    folder: &Path,
    name: &str,
    taken: &mut HashSet<String>,
    leaving: &HashSet<String>,
    entry: &mut Entry,
) {
    for number in 1..100_000 {
        let numbered = if number == 1 {
            name.to_owned()
        } else {
            format!("{name} ({number})")
        };
        let moves = targets(item, folder, &numbered);
        let own = moves.iter().all(|(from, to)| from == to);
        let free = moves.iter().all(|(from, to)| {
            let key = key(to);
            !taken.contains(&key)
                && (own
                    || leaving.contains(&key)
                    || key == self::key(from)
                    || fs::symlink_metadata(to).is_err())
        });
        if !free {
            // It was brought here before. Bringing it again would make a copy.
            if let [(from, to)] = &moves[..]
                && !leaving.contains(&key(to))
                && same_content(from, to)
            {
                entry.state = State::Same(to.clone());
                return;
            }
            continue;
        }
        taken.extend(moves.iter().map(|(_, to)| key(to)));
        if !own {
            entry.moves = moves;
        }
        return;
    }
}

pub fn same_content(a: &Path, b: &Path) -> bool {
    let size = |path: &Path| {
        fs::metadata(path)
            .ok()
            .filter(|meta| meta.is_file())
            .map(|meta| meta.len())
    };
    size(a).is_some_and(|size_a| size_a > 0 && size(b) == Some(size_a))
        && hash(a, Some(64 * 1024)).is_some_and(|start| hash(b, Some(64 * 1024)) == Some(start))
        && hash(a, None).is_some_and(|whole| hash(b, None) == Some(whole))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::tests::item;
    use crate::scan::Kind;
    use crate::settings::Rule;

    fn plan(items: &[Item], target: &Path, settings: &Settings) -> Vec<String> {
        let plan = make(items, target, settings, &AtomicBool::new(false));
        assert_eq!(plan.problems, Vec::<String>::new());
        plan.entries
            .iter()
            .map(|entry| match entry.moves.first() {
                Some((_, to)) => to
                    .strip_prefix(target)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
                None => format!("{:?}", entry.state),
            })
            .collect()
    }

    #[test]
    fn two_files_never_get_one_name() {
        let folder = tempfile::tempdir().unwrap();
        let settings = Settings::default();
        let song =
            |path, artist| item(path, Kind::Music, &[("artist", artist), ("title", "Honey")]);
        let items = [
            song("/x/a.mp3", "Robyn"),
            song("/x/b.mp3", "ROBYN"),
            song("/x/c.mp3", "robyn"),
        ];
        assert_eq!(
            plan(&items, folder.path(), &settings),
            [
                "Music/Robyn/Singles/Honey.mp3",
                "Music/Robyn/Singles/Honey (2).mp3",
                "Music/Robyn/Singles/Honey (3).mp3"
            ]
        );
        // One that is there already counts too, however it is written.
        fs::create_dir_all(folder.path().join("music/robyn/Singles")).unwrap();
        fs::write(folder.path().join("music/robyn/Singles/Honey.mp3"), "other").unwrap();
        assert_eq!(
            plan(&items[..1], folder.path(), &settings),
            ["music/robyn/Singles/Honey (2).mp3"]
        );
    }

    #[test]
    fn sorting_twice_changes_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let mut settings = Settings::default();
        settings.order_mut(Kind::Photo).name = "{date} {time}".into();
        let mut items = vec![
            item(
                "/x/1.jpg",
                Kind::Photo,
                &[
                    ("date", "2024-07-12"),
                    ("time", "10.00.00"),
                    ("year", "2024"),
                ],
            ),
            item(
                "/x/2.jpg",
                Kind::Photo,
                &[
                    ("date", "2024-07-12"),
                    ("time", "10.00.00"),
                    ("year", "2024"),
                ],
            ),
        ];
        let first = make(&items, folder.path(), &settings, &AtomicBool::new(false));
        for (item, entry) in items.iter_mut().zip(&first.entries) {
            item.group.main.path = entry.moves[0].1.clone();
            fs::create_dir_all(item.group.main.path.parent().unwrap()).unwrap();
            fs::write(
                &item.group.main.path,
                item.group.main.path.to_str().unwrap(),
            )
            .unwrap();
        }
        assert_eq!(plan(&items, folder.path(), &settings), ["Right", "Right"]);
        items.reverse();
        assert_eq!(plan(&items, folder.path(), &settings), ["Right", "Right"]);
    }

    #[test]
    fn followers_get_the_new_name_too() {
        let folder = tempfile::tempdir().unwrap();
        let mut film = item(
            "/x/Some.Film.2019.mkv",
            Kind::Film,
            &[("film", "Some Film"), ("film year", "2019")],
        );
        let mut words = film.group.main.clone();
        words.path = "/x/Some.Film.2019.en.srt".into();
        film.group.followers.push(words);
        let plan = make(
            &[film],
            folder.path(),
            &Settings::default(),
            &AtomicBool::new(false),
        );
        let names: Vec<_> = plan.entries[0]
            .moves
            .iter()
            .map(|(_, to)| scan::name(to))
            .collect();
        assert_eq!(names, ["Some Film (2019).mkv", "Some Film (2019).en.srt"]);
    }

    #[test]
    fn switches_rules_and_missing_facts() {
        let folder = tempfile::tempdir().unwrap();
        let mut settings = Settings::default();
        settings.order_mut(Kind::Font).on = false;
        settings.order_mut(Kind::Book).folders = "Books/{genre}".into();
        settings.rules.push(Rule {
            words: "ikea, billy".into(),
            folders: "Home/IKEA".into(),
        });
        settings.rules.push(Rule::default());
        let items = [
            item("/x/a.ttf", Kind::Font, &[]),
            item("/x/b.epub", Kind::Book, &[]),
            item("/x/Billy manual.pdf", Kind::Document, &[]),
            item("/x/ikea.ttf", Kind::Font, &[]),
        ];
        assert_eq!(
            plan(&items, folder.path(), &settings),
            [
                "Off",
                "Missing(\"genre\")",
                "Home/IKEA/Billy manual.pdf",
                "Home/IKEA/ikea.ttf"
            ]
        );
        settings.order_mut(Kind::Book).folders = "Books/{gnre}".into();
        let plan = make(&items, folder.path(), &settings, &AtomicBool::new(false));
        assert_eq!(plan.problems, ["Books: There is no fact called {gnre}."]);
        assert!(plan.entries[1].moves.is_empty());
    }

    #[test]
    fn numbers_follow_the_time() {
        let folder = tempfile::tempdir().unwrap();
        let mut settings = Settings::default();
        settings.order_mut(Kind::Other).name = "{type} {number}".into();
        let items = [
            item("/x/b.x", Kind::Other, &[]),
            item("/x/a.x", Kind::Other, &[]),
        ];
        assert_eq!(
            plan(&items, folder.path(), &settings),
            ["Other/x/Other files 002.x", "Other/x/Other files 001.x"]
        );
    }

    #[test]
    fn copies_are_found_by_what_is_in_them() {
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str, text: &str| {
            let path = folder.path().join(name);
            fs::write(&path, text).unwrap();
            let mut item = item(path.to_str().unwrap(), Kind::Other, &[]);
            item.group.main.size = text.len() as u64;
            item
        };
        let mut items = [
            file("a (1).x", "same"),
            file("a.x", "same"),
            file("b.x", "else"),
            file("c.x", ""),
        ];
        find_copies(&mut items, &AtomicBool::new(false));
        assert_eq!(
            items.each_ref().map(|item| item.copy_of),
            [Some(1), None, None, None]
        );
        let target = folder.path().join("out");
        assert_eq!(
            plan(&items, &target, &Settings::default())[0],
            "Duplicates/a (1).x"
        );
        // Bringing the same file twice does not make a second one.
        fs::create_dir_all(target.join("Other/x")).unwrap();
        fs::write(target.join("Other/x/b.x"), "else").unwrap();
        assert!(plan(&items, &target, &Settings::default())[2].starts_with("Same("));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_does_not_lead_out_of_the_target() {
        let folder = tempfile::tempdir().unwrap();
        let link = |to: &str, name: &str| {
            std::os::unix::fs::symlink(folder.path().join(to), folder.path().join(name)).unwrap();
        };
        for name in ["in/Other", "in/Pictures of mine", "out"] {
            fs::create_dir_all(folder.path().join(name)).unwrap();
        }
        link("out", "in/Other/x");
        link("nowhere", "in/Fonts");
        link("in/Pictures of mine", "in/Pictures");
        link("in", "chosen");
        let items = [
            item("/x/a.x", Kind::Other, &[]),
            item("/x/a.ttf", Kind::Font, &[]),
            item("/x/a.png", Kind::Picture, &[]),
            item("/x/a.y", Kind::Other, &[]),
        ];
        // The target itself can be a link, because somebody chose it.
        for target in ["in", "chosen"] {
            let target = folder.path().join(target);
            assert_eq!(
                plan(&items, &target, &Settings::default()),
                [
                    format!("Link({:?})", target.join("Other/x")),
                    format!("Link({:?})", target.join("Fonts")),
                    "Pictures/a.png".into(),
                    "Other/y/a.y".into(),
                ]
            );
        }
    }
}
