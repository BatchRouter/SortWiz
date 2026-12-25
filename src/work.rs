//! Moves the files, and puts them back.
//!
//! The whole list is on the disk before the first file moves. After a crash or
//! a power cut the files themselves say how far it came, so it can go on or go
//! back. Nothing is ever written over another file.

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File, Metadata};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

use copywiz_core::{Live, Options};
use serde::{Deserialize, Serialize};
use wiz_ui::transfer::Amount;

use crate::plan::{Plan, key};
use crate::scan;
use crate::settings::write_new;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// It began and did not come to its end.
    Open,
    Done,
    /// Somebody asked for the old order, but that did not come to its end.
    Undoing,
    Undone,
}

/// What the history shows. The moves are in a file next to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    /// Seconds since 1970, and the name of its files.
    pub id: u64,
    pub root: PathBuf,
    pub target: PathBuf,
    /// The originals stayed.
    pub keep: bool,
    pub files: usize,
    pub state: State,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Move {
    pub from: PathBuf,
    pub to: PathBuf,
    size: u64,
    /// Milliseconds since 1970. Together with the size it tells whether the
    /// file is still the same one.
    changed: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Steps {
    moves: Vec<Move>,
    /// Folders that were not there before, the outer ones first.
    made: Vec<PathBuf>,
}

/// What the window reads while the work goes on.
#[derive(Default)]
pub struct Control {
    pub live: Arc<Live>,
    files: (AtomicU64, AtomicU64),
}

impl Control {
    pub fn amount(&self) -> Amount {
        let read = |count: &AtomicU64| count.load(Ordering::Relaxed);
        Amount {
            files: (read(&self.files.0), read(&self.files.1)),
            bytes: self.live.bytes(),
        }
    }

    fn stopped(&self) -> bool {
        // A pause holds here between two files.
        while self.live.is_paused() && !self.live.is_stopped() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        self.live.is_stopped()
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub done: usize,
    pub problems: Vec<(PathBuf, String)>,
    pub stopped: bool,
}

const KEEP_RUNS: usize = 200;
const LOCK: &str = "in-use";

/// Holds the history while files move, so two windows never work at once.
pub struct Lock(#[allow(dead_code)] File);

pub fn lock(history: &Path) -> Result<Lock, String> {
    let open = || -> io::Result<File> {
        fs::create_dir_all(history)?;
        File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(history.join(LOCK))
    };
    let file =
        open().map_err(|_| "Could not write the history. Check the free space on this disk.")?;
    file.try_lock()
        .map_err(|_| "Another window is sorting right now. Wait until it is done.")?;
    Ok(Lock(file))
}

fn paths(history: &Path, id: u64) -> (PathBuf, PathBuf) {
    (
        history.join(format!("{id}.json")),
        history.join(format!("{id}.moves")),
    )
}

/// All runs, the newest first.
pub fn history(history: &Path) -> Vec<Run> {
    let mut runs: Vec<Run> = fs::read_dir(history)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| scan::ending(&entry.path()) == "json")
        .filter_map(|entry| serde_json::from_slice(&fs::read(entry.path()).ok()?).ok())
        .collect();
    runs.sort_by_key(|run| std::cmp::Reverse(run.id));
    runs
}

/// Writes the plan down as the list of steps that carries it out.
pub fn begin(
    plan: &Plan,
    root: &Path,
    target: &Path,
    keep: bool,
    history: &Path,
) -> Result<Run, String> {
    let mut wanted = Vec::new();
    for (from, to) in plan.entries.iter().flat_map(|entry| &entry.moves) {
        // A file that went away since the preview is left out.
        if let Ok(meta) = fs::symlink_metadata(from) {
            wanted.push(Move {
                from: from.clone(),
                to: to.clone(),
                size: meta.len(),
                changed: changed(&meta),
            });
        }
    }
    let moves = if keep { wanted } else { in_order(wanted) };
    let mut made = BTreeSet::new();
    for step in &moves {
        for folder in step
            .to
            .ancestors()
            .skip(1)
            .take_while(|folder| !folder.exists())
        {
            made.insert(folder.to_owned());
        }
    }
    let files = plan.moving().map(|entry| entry.moves.len()).sum();
    let steps = Steps {
        moves,
        made: made.into_iter().collect(),
    };
    let write = || -> io::Result<Run> {
        fs::create_dir_all(history)?;
        let now = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let mut id = now.as_secs();
        while paths(history, id).0.exists() {
            id += 1;
        }
        let run = Run {
            id,
            root: root.to_owned(),
            target: target.to_owned(),
            keep,
            files,
            state: State::Open,
        };
        write_new(&paths(history, id).1, &serde_json::to_vec(&steps)?)?;
        save(&run, history)?;
        Ok(run)
    };
    let run = write().map_err(
        |_| "Could not write the history, so nothing was moved. Check the free space on this disk.",
    )?;
    for old in self::history(history).into_iter().skip(KEEP_RUNS) {
        if matches!(old.state, State::Done | State::Undone) {
            let (run, moves) = paths(history, old.id);
            let _ = fs::remove_file(run);
            let _ = fs::remove_file(moves);
        }
    }
    Ok(run)
}

fn save(run: &Run, history: &Path) -> io::Result<()> {
    write_new(&paths(history, run.id).0, &serde_json::to_vec_pretty(run)?)?;
    sync_folder(history);
    Ok(())
}

/// Puts the moves in an order in which every target is free when its turn
/// comes. Files that trade places go through a name of their own.
fn in_order(moves: Vec<Move>) -> Vec<Move> {
    let from: HashMap<String, usize> = moves
        .iter()
        .enumerate()
        .map(|(at, step)| (key(&step.from), at))
        .collect();
    // Who has to leave first. Only a file that stands in the way counts.
    let waits: Vec<Option<usize>> = moves
        .iter()
        .map(|step| from.get(&key(&step.to)).copied())
        .collect();
    let mut state = vec![0u8; moves.len()];
    let mut order = Vec::with_capacity(moves.len());
    for first in 0..moves.len() {
        let mut chain = Vec::new();
        let mut next = Some(first);
        while let Some(at) = next.filter(|at| state[*at] == 0) {
            state[at] = 1;
            chain.push(at);
            next = waits[at];
        }
        // The chain bites its own tail: one of them steps aside.
        let circle = next.filter(|at| state[*at] == 1);
        let mut later = None;
        if let Some(at) = circle {
            let step = &moves[at];
            let aside = step.from.with_file_name(format!(".sortwiz-{at}.part"));
            order.push(Move {
                to: aside.clone(),
                ..step.clone()
            });
            later = Some(Move {
                from: aside,
                ..step.clone()
            });
        }
        for at in chain.into_iter().rev() {
            state[at] = 2;
            if circle != Some(at) {
                order.push(moves[at].clone());
            }
        }
        order.extend(later);
    }
    order
}

fn changed(meta: &Metadata) -> i64 {
    let time = meta.modified().unwrap_or(UNIX_EPOCH);
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_millis() as i64,
        Err(before) => -(before.duration().as_millis() as i64),
    }
}

impl Move {
    /// Whether this path holds the file of this move. USB sticks only keep
    /// even seconds, and some only the local time.
    fn is_at(&self, path: &Path) -> bool {
        fs::symlink_metadata(path).is_ok_and(|meta| {
            let apart = (changed(&meta) - self.changed).abs();
            const HOUR: i64 = 3_600_000;
            meta.is_file()
                && meta.len() == self.size
                && (apart <= 2000 || (apart - HOUR).abs() <= 2000)
        })
    }
}

fn read_steps(run: &Run, history: &Path) -> Result<Steps, String> {
    fs::read(paths(history, run.id).1)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or_else(|| {
            "The list of this run is missing, so it cannot be changed back here.".to_owned()
        })
}

/// Moves the files of a run. It can be called again for one that stopped.
pub fn go(run: &mut Run, tidy: bool, history: &Path, control: &Control) -> Result<Outcome, String> {
    let steps = read_steps(run, history)?;
    let outcome = walk(
        steps.moves.iter().map(|step| (step, false)),
        run.keep,
        control,
    );
    if tidy && !run.keep {
        let folders = steps.moves.iter().filter_map(|step| step.from.parent());
        remove_empty(folders, &run.root);
    }
    // Stopping is a decision. The rest stays where it is.
    run.state = State::Done;
    save(run, history)
        .map_err(|_| "The files are sorted, but the history could not be written.")?;
    Ok(outcome)
}

/// Brings the files back to where they were.
pub fn undo(run: &mut Run, history: &Path, control: &Control) -> Result<Outcome, String> {
    let steps = read_steps(run, history)?;
    run.state = State::Undoing;
    save(run, history).map_err(|_| "Could not write the history, so nothing was moved.")?;
    let outcome = if run.keep {
        remove_copies(&steps.moves, control)
    } else {
        walk(
            steps.moves.iter().rev().map(|step| (step, true)),
            false,
            control,
        )
    };
    for folder in steps.made.iter().rev() {
        // Only an empty folder can be removed this way.
        let _ = fs::remove_dir(folder);
    }
    if !outcome.stopped {
        run.state = State::Undone;
        save(run, history)
            .map_err(|_| "The files are back, but the history could not be written.")?;
    }
    Ok(outcome)
}

fn walk<'a>(
    steps: impl ExactSizeIterator<Item = (&'a Move, bool)>,
    keep: bool,
    control: &Control,
) -> Outcome {
    let mut outcome = Outcome::default();
    control.files.1.store(steps.len() as u64, Ordering::Relaxed);
    let mut synced = BTreeSet::new();
    for (at, (step, back)) in steps.enumerate() {
        if control.stopped() {
            outcome.stopped = true;
            break;
        }
        let (from, to) = if back {
            (&step.to, &step.from)
        } else {
            (&step.from, &step.to)
        };
        match one(step, from, to, keep, control) {
            Ok(()) => outcome.done += 1,
            Err(_) if control.live.is_stopped() => {
                outcome.stopped = true;
                break;
            }
            Err(reason) => outcome.problems.push((from.clone(), reason)),
        }
        synced.extend(to.parent().map(Path::to_owned));
        control.files.0.store(at as u64 + 1, Ordering::Relaxed);
    }
    for folder in synced {
        sync_folder(&folder);
    }
    outcome
}

fn one(step: &Move, from: &Path, to: &Path, keep: bool, control: &Control) -> Result<(), String> {
    let same_name = key(from) == key(to);
    if step.is_at(to) && !same_name && (keep || fs::symlink_metadata(from).is_err()) {
        // It was moved before the last time stopped.
        return Ok(());
    }
    if !step.is_at(from) {
        return Err(if from.exists() {
            "It changed since the preview, so it was left where it is.".into()
        } else {
            "It is not there any more.".into()
        });
    }
    // An empty file with our name is what a stop in the middle leaves.
    if step.size > 0
        && !same_name
        && fs::symlink_metadata(to).is_ok_and(|meta| meta.is_file() && meta.len() == 0)
    {
        let _ = fs::remove_file(to);
    }
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder).map_err(|error| explain(&error))?;
    }
    if !keep {
        match rename_new(from, to) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == ErrorKind::CrossesDevices => {}
            Err(error) => return Err(explain(&error)),
        }
    }
    carry(step, from, to, keep, control)
}

/// To another disk, or a copy: the file gets its name when it is complete and
/// checked. Only then the old one goes.
fn carry(step: &Move, from: &Path, to: &Path, keep: bool, control: &Control) -> Result<(), String> {
    let part = to.with_file_name(format!(".sortwiz-{}.part", std::process::id()));
    let _ = fs::remove_file(&part);
    let options = Options {
        verify: true,
        // One file at a time does not need more, and starts faster.
        threads: if step.size < (64 << 20) { 1 } else { 0 },
        live: Some(control.live.clone()),
        ..Default::default()
    };
    let result = (|| {
        let summary = copywiz_core::copy(from, &part, &options).map_err(|error| explain(&error))?;
        if !summary.ok() {
            let first = summary.errors.first().map(|error| error.message.clone());
            return Err(
                first.unwrap_or_else(|| "The copy was not the same as the original.".into())
            );
        }
        File::options()
            .write(true)
            .open(&part)
            .or_else(|_| File::open(&part))
            .and_then(|file| file.sync_all())
            .map_err(|error| explain(&error))?;
        if !step.is_at(from) {
            return Err("It changed while it was copied, so it was left where it is.".into());
        }
        rename_new(&part, to).map_err(|error| explain(&error))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
        return result;
    }
    if !keep {
        if let Some(folder) = to.parent() {
            sync_folder(folder);
        }
        fs::remove_file(from).map_err(|error| {
            format!(
                "It was copied, but the old one could not be removed. {}",
                explain(&error)
            )
        })?;
    }
    Ok(())
}

fn remove_copies(moves: &[Move], control: &Control) -> Outcome {
    let mut outcome = Outcome::default();
    control.files.1.store(moves.len() as u64, Ordering::Relaxed);
    for (at, step) in moves.iter().enumerate() {
        if control.stopped() {
            outcome.stopped = true;
            break;
        }
        let gone = fs::symlink_metadata(&step.to).is_err();
        // The copy only goes while the original is there and both are untouched.
        if gone
            || (step.is_at(&step.to) && step.is_at(&step.from) && fs::remove_file(&step.to).is_ok())
        {
            outcome.done += 1;
        } else {
            let reason = "It changed since it was copied, so it was left where it is.";
            outcome.problems.push((step.to.clone(), reason.into()));
        }
        control.files.0.store(at as u64 + 1, Ordering::Relaxed);
    }
    outcome
}

/// Removes the folders the files came from, as far as nothing is left in them.
fn remove_empty<'a>(folders: impl Iterator<Item = &'a Path>, root: &Path) {
    let folders: BTreeSet<&Path> = folders.collect();
    // The inner ones come last in this order.
    for folder in folders.into_iter().rev() {
        let mut folder = folder;
        while folder != root && folder.starts_with(root) && fs::remove_dir(folder).is_ok() {
            let Some(parent) = folder.parent() else { break };
            folder = parent;
        }
    }
}

/// Renames without ever replacing anything.
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    if key(from) == key(to) && from != to {
        // Only the letters change, `a.JPG` to `a.jpg`. Some disks see one name.
        let aside = to.with_file_name(format!(".sortwiz-{}.name", std::process::id()));
        rename_free(from, &aside)?;
        return rename_free(&aside, to).inspect_err(|_| {
            let _ = rename_free(&aside, from);
        });
    }
    rename_free(from, to)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn rename_free(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    use rustix::io::Errno;
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        // This disk cannot promise it.
        Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => rename_reserved(from, to),
        result => Ok(result?),
    }
}

/// Takes the name with an empty file first. Making that file fails when there
/// is one, so what the rename replaces is our own.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn rename_reserved(from: &Path, to: &Path) -> io::Result<()> {
    File::options().write(true).create_new(true).open(to)?;
    fs::rename(from, to).inspect_err(|_| {
        let _ = fs::remove_file(to);
    })
}

#[cfg(windows)]
fn rename_free(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    // Without this start a path stops at 260 letters.
    let wide = |path: &Path| -> io::Result<Vec<u16>> {
        let path = std::path::absolute(path)?;
        let text = path.as_os_str().encode_wide();
        let plain = path.to_string_lossy();
        let start = if plain.starts_with(r"\\?\") {
            ""
        } else if plain.starts_with(r"\\") {
            return Ok(r"\\?\UNC\"
                .encode_utf16()
                .chain(text.skip(2))
                .chain([0])
                .collect());
        } else {
            r"\\?\"
        };
        Ok(start.encode_utf16().chain(text).chain([0]).collect())
    };
    let (from, to) = (wide(from)?, wide(to)?);
    // SAFETY: both strings end with a zero and live until the call returns.
    let done = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) };
    if done == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Makes the new names in a folder last through a power cut.
fn sync_folder(folder: &Path) {
    #[cfg(unix)]
    if let Ok(folder) = File::open(folder) {
        let _ = folder.sync_all();
    }
    #[cfg(not(unix))]
    let _ = folder;
}

fn explain(error: &io::Error) -> String {
    match error.kind() {
        ErrorKind::AlreadyExists => "Another file got this name first, so it was left where it is.",
        ErrorKind::PermissionDenied => "This file or folder cannot be changed with your rights.",
        ErrorKind::NotFound => "It is not there any more.",
        ErrorKind::StorageFull => "The disk is full.",
        ErrorKind::ReadOnlyFilesystem => "This disk can only be read.",
        ErrorKind::InvalidFilename => "The new name is too long for this disk.",
        _ => return format!("The system said: {error}."),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::Entry;

    struct Box {
        folder: tempfile::TempDir,
        history: tempfile::TempDir,
    }

    impl Box {
        fn new(files: &[&str]) -> Self {
            let folder = tempfile::tempdir().unwrap();
            for file in files {
                let path = folder.path().join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, file).unwrap();
            }
            Self {
                folder,
                history: tempfile::tempdir().unwrap(),
            }
        }

        fn at(&self, path: &str) -> PathBuf {
            self.folder.path().join(path)
        }

        fn begin(&self, moves: &[(&str, &str)], keep: bool) -> Run {
            let entries = moves
                .iter()
                .map(|(from, to)| Entry {
                    item: 0,
                    state: crate::plan::State::Move,
                    moves: vec![(self.at(from), self.at(to))],
                    unsure: None,
                })
                .collect();
            let plan = Plan {
                entries,
                problems: Vec::new(),
            };
            begin(
                &plan,
                self.folder.path(),
                self.folder.path(),
                keep,
                self.history.path(),
            )
            .unwrap()
        }

        fn go(&self, run: &mut Run) -> Outcome {
            go(run, true, self.history.path(), &Control::default()).unwrap()
        }

        fn undo(&self, run: &mut Run) -> Outcome {
            undo(run, self.history.path(), &Control::default()).unwrap()
        }

        /// Every file and empty folder, with the content of the files.
        fn all(&self) -> Vec<String> {
            fn walk(folder: &Path, root: &Path, into: &mut Vec<String>) {
                let entries: Vec<_> = fs::read_dir(folder).unwrap().flatten().collect();
                let path = |path: &Path| {
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/")
                };
                if entries.is_empty() && folder != root {
                    into.push(format!("{}/", path(folder)));
                }
                for entry in entries {
                    if entry.path().is_dir() {
                        walk(&entry.path(), root, into);
                    } else {
                        let text = fs::read_to_string(entry.path()).unwrap();
                        into.push(format!("{}={text}", path(&entry.path())));
                    }
                }
            }
            let mut all = Vec::new();
            walk(self.folder.path(), self.folder.path(), &mut all);
            all.sort();
            all
        }
    }

    #[test]
    fn files_move_and_come_back() {
        let place = Box::new(&["a.txt", "sub/deep/b.txt", "sub/c.txt"]);
        let before = place.all();
        let mut run = place.begin(
            &[("a.txt", "T/x/a.txt"), ("sub/deep/b.txt", "T/b.txt")],
            false,
        );
        assert_eq!(history(place.history.path())[0].state, State::Open);
        assert_eq!(
            place.go(&mut run),
            Outcome {
                done: 2,
                ..Default::default()
            }
        );
        assert_eq!(
            place.all(),
            [
                "T/b.txt=sub/deep/b.txt",
                "T/x/a.txt=a.txt",
                "sub/c.txt=sub/c.txt"
            ]
        );
        assert_eq!(history(place.history.path()), [run.clone()]);
        assert_eq!(run.state, State::Done);
        assert_eq!(
            place.undo(&mut run),
            Outcome {
                done: 2,
                ..Default::default()
            }
        );
        assert_eq!(place.all(), before);
        assert_eq!(run.state, State::Undone);
    }

    #[test]
    fn files_can_trade_places() {
        let place = Box::new(&["a", "b", "c", "d", "e"]);
        let before = place.all();
        let moves = [("a", "b"), ("b", "c"), ("c", "a"), ("d", "e"), ("e", "f")];
        let mut run = place.begin(&moves, false);
        assert_eq!(place.go(&mut run).problems, []);
        assert_eq!(place.all(), ["a=c", "b=a", "c=b", "e=d", "f=e"]);
        assert_eq!(place.undo(&mut run).problems, []);
        assert_eq!(place.all(), before);
    }

    #[test]
    fn nothing_is_written_over() {
        let place = Box::new(&["a", "b", "c"]);
        let mut run = place.begin(&[("a", "T/a"), ("b", "T/b"), ("c", "T/c")], false);
        // Things that happen between the preview and the click.
        fs::create_dir_all(place.at("T")).unwrap();
        fs::write(place.at("T/a"), "somebody else's").unwrap();
        fs::write(place.at("b"), "written to since").unwrap();
        let outcome = place.go(&mut run);
        assert_eq!((outcome.done, outcome.problems.len()), (1, 2));
        assert_eq!(
            place.all(),
            ["T/a=somebody else's", "T/c=c", "a=a", "b=written to since"]
        );
        // Undo does not take a file that was changed or put there later.
        fs::write(place.at("T/c"), "edited").unwrap();
        fs::write(place.at("c"), "new").unwrap();
        assert_eq!(place.undo(&mut run).done, 0);
        assert_eq!(
            place.all(),
            [
                "T/a=somebody else's",
                "T/c=edited",
                "a=a",
                "b=written to since",
                "c=new"
            ]
        );
    }

    #[test]
    fn a_run_that_was_cut_off_goes_on_or_goes_back() {
        let place = Box::new(&["a", "b", "c"]);
        let before = place.all();
        let mut run = place.begin(&[("a", "T/a"), ("b", "T/b"), ("c", "T/c")], false);
        // The computer stopped after one file and in the middle of the next.
        fs::create_dir_all(place.at("T")).unwrap();
        fs::rename(place.at("a"), place.at("T/a")).unwrap();
        fs::write(place.at("T/b"), "").unwrap();
        let mut again = history(place.history.path()).remove(0);
        assert_eq!(again, run);
        assert_eq!(
            place.go(&mut again),
            Outcome {
                done: 3,
                ..Default::default()
            }
        );
        assert_eq!(place.all(), ["T/a=a", "T/b=b", "T/c=c"]);
        // And the other way round.
        fs::rename(place.at("T/c"), place.at("c")).unwrap();
        run.state = State::Undoing;
        assert_eq!(
            place.undo(&mut run),
            Outcome {
                done: 3,
                ..Default::default()
            }
        );
        assert_eq!(place.all(), before);
    }

    #[test]
    fn copies_leave_the_originals() {
        let place = Box::new(&["a", "sub/b"]);
        let before = place.all();
        let mut run = place.begin(&[("a", "T/a"), ("sub/b", "T/b")], true);
        assert_eq!(
            place.go(&mut run),
            Outcome {
                done: 2,
                ..Default::default()
            }
        );
        assert_eq!(place.all(), ["T/a=a", "T/b=sub/b", "a=a", "sub/b=sub/b"]);
        let time = |path: &str| fs::metadata(place.at(path)).unwrap().modified().unwrap();
        assert_eq!(time("a"), time("T/a"));
        // An original that is gone keeps its copy.
        fs::remove_file(place.at("a")).unwrap();
        assert_eq!(place.undo(&mut run).done, 1);
        assert_eq!(place.all(), ["T/a=a", "sub/b=sub/b"]);
        fs::rename(place.at("T/a"), place.at("a")).unwrap();
        fs::remove_dir(place.at("T")).unwrap();
        assert_eq!(place.all(), before);
    }

    #[test]
    fn only_the_letters_of_a_name_can_change() {
        let place = Box::new(&["Photo.JPG"]);
        let mut run = place.begin(&[("Photo.JPG", "photo.jpg")], false);
        assert_eq!(place.go(&mut run).problems, []);
        assert_eq!(place.all(), ["photo.jpg=Photo.JPG"]);
        assert_eq!(place.undo(&mut run).problems, []);
        assert_eq!(place.all(), ["Photo.JPG=Photo.JPG"]);
    }

    /// `/dev/shm` is a disk of its own on Linux.
    #[cfg(target_os = "linux")]
    #[test]
    fn files_go_to_another_disk_and_come_back() {
        let Ok(other) = tempfile::tempdir_in("/dev/shm") else {
            return;
        };
        let place = Box::new(&["a", "sub/b"]);
        let before = place.all();
        let entry = |from: &str, to: &str| Entry {
            item: 0,
            state: crate::plan::State::Move,
            moves: vec![(place.at(from), other.path().join(to))],
            unsure: None,
        };
        let plan = Plan {
            entries: vec![entry("a", "x/a"), entry("sub/b", "b")],
            problems: Vec::new(),
        };
        let mut run = begin(
            &plan,
            place.folder.path(),
            other.path(),
            false,
            place.history.path(),
        )
        .unwrap();
        assert_eq!(
            place.go(&mut run),
            Outcome {
                done: 2,
                ..Default::default()
            }
        );
        assert_eq!(place.all(), Vec::<String>::new());
        assert_eq!(fs::read_to_string(other.path().join("x/a")).unwrap(), "a");
        assert_eq!(
            place.undo(&mut run),
            Outcome {
                done: 2,
                ..Default::default()
            }
        );
        assert_eq!(place.all(), before);
        assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
    }

    #[test]
    fn two_windows_do_not_work_at_once() {
        let folder = tempfile::tempdir().unwrap();
        let first = lock(folder.path()).unwrap();
        assert!(lock(folder.path()).is_err());
        drop(first);
        assert!(lock(folder.path()).is_ok());
    }
}
