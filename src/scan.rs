//! Looks through a folder and puts together the files that belong together.
//! Nothing is opened here, only names and sizes are read.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use wiz_ui::Icon;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Photo,
    Screenshot,
    Picture,
    Video,
    Film,
    Series,
    Music,
    Document,
    Book,
    Archive,
    Program,
    Font,
    Code,
    Other,
}

impl Kind {
    pub const ALL: [Self; 14] = [
        Self::Photo,
        Self::Screenshot,
        Self::Picture,
        Self::Video,
        Self::Film,
        Self::Series,
        Self::Music,
        Self::Document,
        Self::Book,
        Self::Archive,
        Self::Program,
        Self::Font,
        Self::Code,
        Self::Other,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Photo => "Photos",
            Self::Screenshot => "Screenshots",
            Self::Picture => "Pictures",
            Self::Video => "Videos",
            Self::Film => "Films",
            Self::Series => "Series",
            Self::Music => "Music",
            Self::Document => "Documents",
            Self::Book => "Books",
            Self::Archive => "Archives",
            Self::Program => "Programs",
            Self::Font => "Fonts",
            Self::Code => "Code",
            Self::Other => "Other files",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Photo | Self::Picture => Icon::Image,
            Self::Screenshot => Icon::Scan,
            Self::Video | Self::Film | Self::Series => Icon::Video,
            Self::Music => Icon::Audio,
            Self::Document => Icon::Document,
            Self::Book | Self::Font => Icon::Text,
            Self::Archive => Icon::Archive,
            Self::Program => Icon::Application,
            Self::Code => Icon::Code,
            Self::Other => Icon::File,
        }
    }

    /// By the ending alone. Reading the file can still make a photo a picture
    /// or a video a film.
    fn of(ending: &str) -> Self {
        match ending {
            "jpg" | "jpeg" | "heic" | "heif" | "avif" | "tif" | "tiff" => Self::Photo,
            raw if RAW.contains(&raw) => Self::Photo,
            "png" | "gif" | "webp" | "bmp" | "svg" | "ico" | "jxl" | "psd" | "psb" | "xcf"
            | "kra" | "ai" | "eps" => Self::Picture,
            "mp4" | "mov" | "m4v" | "mkv" | "avi" | "webm" | "wmv" | "mpg" | "mpeg" | "mts"
            | "m2ts" | "3gp" | "3g2" | "flv" | "vob" | "ogv" => Self::Video,
            "mp3" | "flac" | "m4a" | "m4b" | "aac" | "ogg" | "oga" | "opus" | "wav" | "aiff"
            | "aif" | "wma" | "ape" | "wv" | "mpc" | "alac" => Self::Music,
            "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "xls" | "xlsx" | "ods"
            | "csv" | "ppt" | "pptx" | "odp" | "pages" | "numbers" | "key" | "tex" | "eml"
            | "msg" | "vcf" | "ics" | "one" => Self::Document,
            "epub" | "mobi" | "azw" | "azw3" | "fb2" | "djvu" | "cbz" | "cbr" => Self::Book,
            "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "txz" | "zst" | "lz"
            | "iso" | "img" | "cab" => Self::Archive,
            "exe" | "msi" | "msix" | "appx" | "dmg" | "pkg" | "deb" | "rpm" | "appimage"
            | "flatpak" | "snap" | "apk" | "ewz" | "jar" => Self::Program,
            "ttf" | "otf" | "woff" | "woff2" | "ttc" => Self::Font,
            "rs" | "py" | "js" | "ts" | "jsx" | "tsx" | "c" | "h" | "cpp" | "hpp" | "cs"
            | "java" | "kt" | "go" | "rb" | "php" | "swift" | "sh" | "ps1" | "bat" | "lua"
            | "sql" | "html" | "css" | "scss" | "json" | "yaml" | "yml" | "toml" | "xml"
            | "ipynb" => Self::Code,
            _ => Self::Other,
        }
    }
}

pub const RAW: [&str; 16] = [
    "cr2", "cr3", "crw", "nef", "nrw", "arw", "srf", "sr2", "dng", "raf", "orf", "rw2", "pef",
    "srw", "3fr", "iiq",
];

#[derive(Clone, Debug)]
pub struct File {
    pub path: PathBuf,
    pub size: u64,
    pub changed: SystemTime,
}

/// One file and what follows it wherever it goes, such as a photo with its raw
/// file or a film with its subtitles.
#[derive(Clone, Debug)]
pub struct Group {
    pub main: File,
    pub followers: Vec<File>,
    pub kind: Kind,
}

impl Group {
    pub fn files(&self) -> impl Iterator<Item = &File> {
        std::iter::once(&self.main).chain(&self.followers)
    }
}

/// Why something was not touched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Left {
    Project,
    Online,
    Unfinished,
    Unreadable,
}

impl Left {
    pub fn reason(self) -> &'static str {
        match self {
            Self::Project => "A project or program folder. It only works in one piece.",
            Self::Online => "Only online. Sorting it would download it first.",
            Self::Unfinished => "Not downloaded to the end yet.",
            Self::Unreadable => "It could not be read.",
        }
    }
}

#[derive(Debug, Default)]
pub struct Found {
    pub groups: Vec<Group>,
    pub left: Vec<(PathBuf, Left)>,
}

/// The folder for extra copies. It is never sorted itself.
pub const DUPLICATES: &str = "Duplicates";

/// Whether sorting this folder could break the computer.
pub fn refuse(folder: &Path) -> Option<String> {
    let folder = folder.canonicalize().ok()?;
    let system = if cfg!(windows) {
        [
            "SystemRoot",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramData",
            "APPDATA",
            "LOCALAPPDATA",
        ]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect()
    } else {
        [
            "/bin",
            "/boot",
            "/dev",
            "/etc",
            "/lib",
            "/lib64",
            "/opt",
            "/proc",
            "/root",
            "/run/user",
            "/sbin",
            "/snap",
            "/sys",
            "/usr",
            "/var",
            "/System",
            "/Library",
            "/Applications",
            "/private/etc",
            "/private/var/db",
        ]
        .map(PathBuf::from)
        .to_vec()
    };
    let inside = system.iter().any(|system: &PathBuf| {
        folder.starts_with(system.canonicalize().unwrap_or_else(|_| system.clone()))
    });
    // Windows and macOS keep each person's temporary files in a system folder.
    let temporary = std::env::temp_dir().canonicalize();
    let temporary = temporary.is_ok_and(|temp| folder != temp && folder.starts_with(temp));
    if (inside && !temporary) || folder.parent().is_none() {
        return Some("This folder belongs to the system. Choose one with your own files.".into());
    }
    let home = home()?;
    if home.starts_with(&folder) {
        return Some(
            "Programs keep their settings here. Choose a folder inside it, such as Downloads."
                .into(),
        );
    }
    (!temporary && in_settings(&folder, &home))
        .then(|| "Programs keep their settings here. Choose one with your own files.".into())
}

fn home() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    PathBuf::from(home).canonicalize().ok()
}

/// Whether it is or is in a folder such as `~/.ssh`.
fn in_settings(folder: &Path, home: &Path) -> bool {
    let inside = folder.strip_prefix(home).ok();
    let first = inside.and_then(|inside| inside.iter().next());
    first.is_some_and(|first| first.to_string_lossy().starts_with('.'))
}

/// What to know before this folder is sorted. Folders inside it that are
/// projects stay whole by themselves, but this one was chosen.
pub fn caution(folder: &Path) -> Option<&'static str> {
    let folder = folder.canonicalize().ok()?;
    let home = home();
    let is_part = folder
        .ancestors()
        // A disk or the home folder is no project, whatever lies in it.
        .take_while(|part| part.parent().is_some() && Some(*part) != home.as_deref())
        .any(|part| {
            let entries = fs::read_dir(part).into_iter().flatten().flatten();
            let names: Vec<_> = entries
                .map(|entry| name(&entry.path()).to_lowercase())
                .collect();
            is_project(&names)
        });
    is_part.then_some(
        "This looks like a project or program, or a part of one. It may not work any more after sorting.",
    )
}

/// The first folder below `base` that is a link to a place outside of it. An
/// unpacked archive can bring one along.
pub fn link_out(base: &Path, folder: &Path) -> Option<PathBuf> {
    let stays = |link: &Path| match (link.canonicalize(), base.canonicalize()) {
        (Ok(link), Ok(base)) => link.starts_with(base),
        _ => false,
    };
    folder
        .ancestors()
        .take_while(|part| *part != base)
        .find(|part| fs::symlink_metadata(part).is_ok_and(|meta| meta.is_symlink()) && !stays(part))
        .map(Path::to_owned)
}

pub fn leads_out(link: &Path) -> String {
    format!(
        "Its new folder {} is a link to another place, so it stays.",
        link.display()
    )
}

pub fn scan(root: &Path, deep: bool, stop: &AtomicBool, count: &AtomicU64) -> Found {
    let mut found = Found::default();
    let mut waiting = vec![root.to_owned()];
    while let Some(folder) = waiting.pop() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let Ok(entries) = fs::read_dir(&folder) else {
            found.left.push((folder, Left::Unreadable));
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
        entries.sort();
        let names: Vec<String> = entries
            .iter()
            .map(|path| name(path).to_lowercase())
            .collect();
        if folder != root && is_project(&names) {
            found.left.push((folder, Left::Project));
            continue;
        }
        let mut files = Vec::new();
        for path in entries {
            let Ok(meta) = fs::symlink_metadata(&path) else {
                found.left.push((path, Left::Unreadable));
                continue;
            };
            let name = name(&path);
            if is_hidden(&name, &meta) || meta.is_symlink() {
                continue;
            }
            // The history could not write this name down.
            if path.to_str().is_none() {
                found.left.push((path, Left::Unreadable));
                continue;
            }
            if meta.is_dir() {
                if deep && !(folder == root && name == DUPLICATES) && same_disk(root, &meta) {
                    if is_whole(&path, &names) {
                        found.left.push((path, Left::Project));
                    } else {
                        waiting.push(path);
                    }
                }
            } else if meta.is_file() {
                count.fetch_add(1, Ordering::Relaxed);
                if is_online(&meta) {
                    found.left.push((path, Left::Online));
                } else if is_unfinished(&name) {
                    found.left.push((path, Left::Unfinished));
                } else {
                    files.push(File {
                        path,
                        size: meta.len(),
                        changed: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    });
                }
            }
        }
        // A saved web page needs the folder next to it, so the page stays too.
        files.retain(|file| {
            let page = matches!(ending(&file.path).as_str(), "html" | "htm");
            let stem = stem(&file.path).to_lowercase();
            let whole = page && names.iter().any(|name| is_page_folder(name, &stem));
            if whole {
                found.left.push((file.path.clone(), Left::Project));
            }
            !whole
        });
        found.groups.append(&mut group(files));
    }
    found.groups.sort_by(|a, b| a.main.path.cmp(&b.main.path));
    found.left.sort();
    found
}

pub fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// The name without its last ending.
pub fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// The last ending in small letters, without the dot.
pub fn ending(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}

/// Files that make the folder around them one thing.
fn is_project(names: &[String]) -> bool {
    const SIGNS: [&str; 22] = [
        ".git",
        ".hg",
        ".svn",
        "cargo.toml",
        "package.json",
        "pyproject.toml",
        "setup.py",
        "go.mod",
        "pom.xml",
        "build.gradle",
        "build.gradle.kts",
        "cmakelists.txt",
        "makefile",
        "composer.json",
        "gemfile",
        "project.godot",
        "projectsettings",
        "platformio.ini",
        "video_ts",
        "bdmv",
        "autorun.inf",
        ".sortwiz-keep",
    ];
    const ENDINGS: [&str; 6] = [
        ".sln",
        ".xcodeproj",
        ".uproject",
        ".unity",
        ".csproj",
        ".kicad_pro",
    ];
    let has = |ending: &str| names.iter().any(|name| name.ends_with(ending));
    names.iter().any(|name| SIGNS.contains(&name.as_str()))
        || ENDINGS.iter().any(|ending| has(ending))
        // A program that was unpacked here.
        || (has(".exe") && has(".dll"))
}

/// Folders that macOS shows as one file, and the files of a saved web page.
fn is_whole(path: &Path, names: &[String]) -> bool {
    const PACKAGES: [&str; 24] = [
        "app",
        "bundle",
        "framework",
        "plugin",
        "kext",
        "photoslibrary",
        "photolibrary",
        "aplibrary",
        "musiclibrary",
        "tvlibrary",
        "fcpbundle",
        "imovielibrary",
        "logicx",
        "band",
        "pages",
        "numbers",
        "key",
        "rtfd",
        "sparsebundle",
        "lrlibrary",
        "lrdata",
        "cocatalog",
        "xcodeproj",
        "scriptd",
    ];
    let folder = name(path).to_lowercase();
    PACKAGES.contains(&ending(path).as_str())
        || names.iter().any(|name| {
            let page = name
                .strip_suffix(".html")
                .or_else(|| name.strip_suffix(".htm"));
            page.is_some_and(|stem| is_page_folder(&folder, stem))
        })
}

fn is_page_folder(folder: &str, page: &str) -> bool {
    const ENDINGS: [&str; 6] = ["_files", "-files", ".files", "-filer", "_filer", "-dateien"];
    ENDINGS
        .iter()
        .any(|ending| folder.strip_suffix(ending) == Some(page))
}

fn is_unfinished(name: &str) -> bool {
    let name = name.to_lowercase();
    [
        ".crdownload",
        ".part",
        ".partial",
        ".download",
        ".opdownload",
        ".tmp",
        ".!ut",
        ".aria2",
    ]
    .iter()
    .any(|ending| name.ends_with(ending))
        || name.starts_with("~$")
}

#[cfg(windows)]
fn is_hidden(name: &str, meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;
    name.starts_with('.') || meta.file_attributes() & HIDDEN_OR_SYSTEM != 0
}

#[cfg(not(windows))]
fn is_hidden(name: &str, _meta: &Metadata) -> bool {
    name.starts_with('.') || matches!(name, "Thumbs.db" | "desktop.ini" | "Icon\r")
}

/// Whether the content is still on a server, as OneDrive and iCloud do it.
/// Opening such a file would download it.
#[cfg(windows)]
fn is_online(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    meta.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

#[cfg(target_os = "macos")]
fn is_online(meta: &Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const DATALESS: u32 = 0x4000_0000;
    meta.st_flags() & DATALESS != 0
}

#[cfg(all(unix, not(target_os = "macos")))]
fn is_online(_meta: &Metadata) -> bool {
    // shortcut: Linux has no common sign for this. Add the marks of single
    // sync programs when people report them.
    false
}

/// Another disk mounted inside the folder is not part of it.
#[cfg(unix)]
fn same_disk(root: &Path, meta: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(root).is_ok_and(|root| root.dev() == meta.dev())
}

#[cfg(not(unix))]
fn same_disk(_root: &Path, _meta: &Metadata) -> bool {
    true
}

/// How much a file is the main one of its group: lower leads.
fn rank(ending: &str) -> Option<u8> {
    match ending {
        raw if RAW.contains(&raw) => Some(0),
        "heic" | "heif" => Some(1),
        "jpg" | "jpeg" => Some(2),
        "mkv" | "mp4" | "m4v" | "avi" | "mov" => Some(3),
        "flac" | "mp3" | "m4a" | "ogg" | "opus" | "wav" => Some(4),
        _ => None,
    }
}

/// Files that say something about another one.
fn is_sidecar(ending: &str) -> bool {
    matches!(
        ending,
        "xmp"
            | "aae"
            | "thm"
            | "srt"
            | "sub"
            | "idx"
            | "ass"
            | "ssa"
            | "vtt"
            | "nfo"
            | "lrc"
            | "json"
    )
}

/// `files` are the files of one folder.
fn group(files: Vec<File>) -> Vec<Group> {
    // The leaders, by their name without the ending in small letters.
    let mut leaders: BTreeMap<String, Vec<File>> = BTreeMap::new();
    let mut sidecars = Vec::new();
    for file in files {
        if is_sidecar(&ending(&file.path)) {
            sidecars.push(file);
        } else {
            leaders
                .entry(stem(&file.path).to_lowercase())
                .or_default()
                .push(file);
        }
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut by_stem: HashMap<String, usize> = HashMap::new();
    for (stem, mut files) in leaders {
        files.sort_by_key(|file| (rank(&ending(&file.path)).unwrap_or(9), file.path.clone()));
        let endings: Vec<String> = files.iter().map(|file| ending(&file.path)).collect();
        let ranks: Vec<u8> = endings.iter().filter_map(|ending| rank(ending)).collect();
        // Raw with JPEG or HEIC, and the short film of a Live Photo.
        let live =
            ranks[..].iter().any(|r| *r <= 2) && endings.iter().any(|e| e == "mov" || e == "mp4");
        let raw = ranks.first() == Some(&0);
        let pair = raw || live;
        let (mut together, mut alone) = (Vec::new(), Vec::new());
        for (file, ending) in files.into_iter().zip(&endings) {
            let fits = pair && rank(ending).is_some_and(|rank| rank <= 3);
            if fits {
                together.push(file)
            } else {
                alone.push(file)
            }
        }
        let mut add = |main: File, followers: Vec<File>| {
            let kind = Kind::of(&ending(&main.path));
            by_stem.entry(stem.clone()).or_insert(groups.len());
            by_stem.insert(name(&main.path).to_lowercase(), groups.len());
            for follower in &followers {
                by_stem.insert(name(&follower.path).to_lowercase(), groups.len());
            }
            groups.push(Group {
                main,
                followers,
                kind,
            });
        };
        if !together.is_empty() {
            let main = together.remove(0);
            add(main, together);
        }
        for file in alone {
            add(file, Vec::new());
        }
    }
    for file in sidecars {
        match sidecar_owner(&file.path, &by_stem) {
            Some(owner) => groups[owner].followers.push(file),
            None => {
                let kind = Kind::of(&ending(&file.path));
                groups.push(Group {
                    main: file,
                    followers: Vec::new(),
                    kind,
                });
            }
        }
    }
    groups
}

/// `photo.xmp`, `photo.cr2.xmp`, `film.en.srt` and what Google Takeout adds:
/// `photo.jpg.supplemental-metadata.json`, often cut short.
fn sidecar_owner(path: &Path, by_stem: &HashMap<String, usize>) -> Option<usize> {
    let is_json = ending(path) == "json";
    let mut stem = stem(path).to_lowercase();
    loop {
        if let Some(owner) = by_stem.get(&stem) {
            // A lone `data.json` next to `data.png` is not about it.
            let takeout = stem.contains('.');
            return (!is_json || takeout).then_some(*owner);
        }
        stem.truncate(stem.rfind('.')?);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(files: &[&str]) -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        for file in files {
            let path = folder.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, file).unwrap();
        }
        folder
    }

    fn look(folder: &tempfile::TempDir) -> Found {
        scan(
            folder.path(),
            true,
            &AtomicBool::new(false),
            &AtomicU64::new(0),
        )
    }

    fn groups(found: &Found) -> Vec<Vec<String>> {
        let mut all: Vec<Vec<String>> = found
            .groups
            .iter()
            .map(|g| g.files().map(|f| name(&f.path)).collect())
            .collect();
        all.sort();
        all
    }

    #[test]
    fn files_that_belong_together_stay_together() {
        let folder = folder(&[
            "IMG_1.CR2",
            "IMG_1.JPG",
            "IMG_1.xmp",
            "IMG_2.HEIC",
            "IMG_2.MOV",
            "IMG_2.AAE",
            "a.jpg",
            "a.jpg.supplemental-metadata.json",
            "film.mkv",
            "film.en.srt",
            "film.srt",
            "data.png",
            "data.json",
            "b.jpg",
            "b.pdf",
        ]);
        assert_eq!(
            groups(&look(&folder)),
            [
                vec!["IMG_1.CR2", "IMG_1.JPG", "IMG_1.xmp"],
                vec!["IMG_2.HEIC", "IMG_2.MOV", "IMG_2.AAE"],
                vec!["a.jpg", "a.jpg.supplemental-metadata.json"],
                vec!["b.jpg"],
                vec!["b.pdf"],
                vec!["data.json"],
                vec!["data.png"],
                vec!["film.mkv", "film.en.srt", "film.srt"],
            ]
        );
    }

    #[test]
    fn projects_and_unfinished_files_are_left_alone() {
        let folder = folder(&[
            "code/Cargo.toml",
            "code/src/main.rs",
            "tool/tool.exe",
            "tool/lib.dll",
            "My.app/Contents/x",
            "page.html",
            "page_files/a.css",
            "big.zip.crdownload",
            ".hidden",
            "Duplicates/a.txt",
            "sub/b.txt",
        ]);
        let found = look(&folder);
        assert_eq!(groups(&found), [vec!["b.txt"]]);
        let left: Vec<_> = found
            .left
            .iter()
            .map(|(path, why)| (name(path), *why))
            .collect();
        assert_eq!(left.len(), 6);
        assert!(left.contains(&("code".into(), Left::Project)));
        assert!(left.contains(&("tool".into(), Left::Project)));
        assert!(left.contains(&("My.app".into(), Left::Project)));
        assert!(left.contains(&("page.html".into(), Left::Project)));
        assert!(left.contains(&("page_files".into(), Left::Project)));
        assert!(left.contains(&("big.zip.crdownload".into(), Left::Unfinished)));
    }

    #[test]
    fn system_folders_are_refused() {
        let root = if cfg!(windows) { "C:\\" } else { "/" };
        assert!(refuse(Path::new(root)).is_some());
        #[cfg(unix)]
        assert!(refuse(Path::new("/usr/bin")).is_some());
        let own = tempfile::tempdir().unwrap();
        assert_eq!(refuse(own.path()), None);
    }

    #[test]
    fn settings_folders_are_refused() {
        let home = Path::new("/home/me");
        for (folder, refused) in [
            ("/home/me/.ssh", true),
            ("/home/me/.config/x", true),
            ("/home/me/Downloads/.x", false),
            ("/disk/.x", false),
        ] {
            assert_eq!(in_settings(Path::new(folder), home), refused, "{folder}");
        }
    }

    #[test]
    fn a_project_that_was_chosen_gets_a_warning() {
        let folder = folder(&["code/.git/HEAD", "code/src/main.rs", "plain/a.txt"]);
        let caution = |name: &str| caution(&folder.path().join(name));
        assert!(caution("code").is_some() && caution("code/src").is_some());
        assert_eq!(caution("plain"), None);
    }
}
