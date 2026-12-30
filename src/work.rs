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
use std::time::{SystemTime, UNIX_EPOCH};

use copywiz_core::{CopyStrategy, Live, Options};
use serde::{Deserialize, Serialize};
use wiz_base::save;
use wiz_ui::transfer::Amount;

use crate::facts::Item;
use crate::plan::{self, Plan, key, same_content};
use crate::scan;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// It began and did not come to its end.
    Open,
    Done,
    /// Somebody asked for the old order, but that did not come to its end.
    Undoing,
    /// Some files could not go back. It can be tried again.
    Partly,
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
    /// For an extra copy: the file it belongs to, and the one with the same
    /// content that stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    extra: Option<[PathBuf; 2]>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Steps {
    moves: Vec<Move>,
    /// Folders that were not there before, the outer ones first.
    made: Vec<PathBuf>,
    /// All links in either selected path, including any existing parents
    /// of a missing target. Older histories did not record this information.
    #[serde(default)]
    root_links: Option<Vec<(PathBuf, PathBuf)>>,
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
    items: &[Item],
    root: &Path,
    target: &Path,
    keep: bool,
    history: &Path,
) -> Result<Run, String> {
    let mut wanted = Vec::new();
    for entry in plan.moving() {
        let group = &items[entry.item].group;
        let extra = match &entry.state {
            plan::State::Extra(original) => Some([group.main.path.clone(), original.clone()]),
            _ => None,
        };
        for (file, (from, to)) in group.files().zip(&entry.moves) {
            // A file that went away since the preview is left out.
            if fs::symlink_metadata(from).is_ok() {
                wanted.push(Move {
                    from: from.clone(),
                    to: to.clone(),
                    // As it was for the preview, so a later change shows.
                    size: file.size,
                    changed: millis(file.changed),
                    extra: extra.clone(),
                });
            }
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
        root_links: Some(root_links(root, target)?),
    };
    let write = || -> io::Result<Run> {
        fs::create_dir_all(history)?;
        let now = SystemTime::now()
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
        save::replace(&paths(history, id).1, &serde_json::to_vec(&steps)?)?;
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
    save::replace(&paths(history, run.id).0, &serde_json::to_vec_pretty(run)?)?;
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
    millis(meta.modified().unwrap_or(UNIX_EPOCH))
}

fn millis(time: SystemTime) -> i64 {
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
            let apart = changed(&meta).abs_diff(self.changed);
            const HOUR: u64 = 3_600_000;
            meta.is_file()
                && meta.len() == self.size
                && (apart <= 2000 || apart.abs_diff(HOUR) <= 2000)
        })
    }

    /// Whether both paths hold it, with the same content.
    fn is_same(&self, a: &Path, b: &Path) -> bool {
        self.is_at(a) && self.is_at(b) && (self.size == 0 || same_content(a, b))
    }

    /// From where to where.
    fn way(&self, back: bool) -> (&Path, &Path) {
        if back {
            (&self.to, &self.from)
        } else {
            (&self.from, &self.to)
        }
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

/// Writes down which steps an undo still has to take back.
fn save_steps(steps: &Steps, run: &Run, history: &Path) -> io::Result<()> {
    save::replace(&paths(history, run.id).1, &serde_json::to_vec(steps)?)
}

// link_out checks below a selected folder. Check every component at and
// above it too. A missing child says nothing about links in its parents.
fn root_links(root: &Path, target: &Path) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let mut links = Vec::new();
    for path in root.ancestors().chain(target.ancestors()) {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_symlink() => {
                let real = path.canonicalize().map_err(|_| away(path))?;
                links.push((path.to_owned(), real));
            }
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(_) => return Err(away(path)),
        }
    }
    Ok(links)
}

fn check_roots(steps: &Steps, run: &Run) -> Result<(), String> {
    let current = root_links(&run.root, &run.target)?;
    match &steps.root_links {
        Some(saved) if *saved != current => Err(
            "A selected folder or its parent now leads elsewhere. Restore the original folder and try again.".into(),
        ),
        None if !current.is_empty() => Err(format!(
            "This older run did not record where the link {} led. No files were changed. Restore the original folders before retrying. If you selected a link on purpose, check the original location and put the files back manually.",
            current[0].0.display()
        )),
        _ => Ok(()),
    }
}

/// Moves the files of a run. It can be called again for one that stopped.
pub fn go(run: &mut Run, tidy: bool, history: &Path, control: &Control) -> Result<Outcome, String> {
    let mut steps = read_steps(run, history)?;
    check_roots(&steps, run)?;
    // After a crash its disk can be away. Making the folder again would fill
    // another disk.
    let mut folders = run.target.ancestors();
    let old = folders.find(|folder| !steps.made.iter().any(|made| made == folder));
    if let Some(folder) = old.filter(|folder| !folder.is_dir()) {
        return Err(away(folder));
    }
    remove_parts(&steps, run);
    let (outcome, done) = walk(&steps.moves, false, run, control);
    if tidy && !run.keep {
        let folders = steps.moves.iter().filter_map(|step| step.from.parent());
        remove_empty(folders, &run.root);
    }
    // What stayed needs no undo.
    let mut done = done.into_iter();
    steps.moves.retain(|_| done.next() == Some(true));
    // Stopping is a decision. The rest stays where it is.
    run.state = State::Done;
    save_steps(&steps, run, history)
        .and_then(|()| save(run, history))
        .map_err(|_| "The files are sorted, but the history could not be written.")?;
    Ok(outcome)
}

fn away(folder: &Path) -> String {
    format!(
        "The folder {} is not there. Connect its disk and try again.",
        folder.display()
    )
}

/// Brings the files back to where they were.
pub fn undo(run: &mut Run, history: &Path, control: &Control) -> Result<Outcome, String> {
    let mut steps = read_steps(run, history)?;
    check_roots(&steps, run)?;
    // An undo that was cut off can have removed the folder itself.
    if run.state != State::Undoing && !run.target.is_dir() {
        return Err(away(&run.target));
    }
    // A folder may have been replaced by a link since the sort. Check before
    // removing partial files, copies or empty folders, and keep the run retryable.
    for step in &steps.moves {
        for (base, path) in [(&run.root, &step.from), (&run.target, &step.to)] {
            if let Some(link) = path
                .parent()
                .and_then(|folder| scan::link_out(base, folder))
            {
                return Err(format!(
                    "The folder {} now leads outside the sorted folders. Restore it and try again.",
                    link.display()
                ));
            }
        }
    }
    run.state = State::Undoing;
    save(run, history).map_err(|_| "Could not write the history, so nothing was moved.")?;
    remove_parts(&steps, run);
    let (outcome, done) = if run.keep {
        remove_copies(&steps.moves, control)
    } else {
        walk(&steps.moves, true, run, control)
    };
    for folder in steps.made.iter().rev() {
        // An earlier undo may have completed all the moves in this folder.
        // Its name is then only in made, not in the steps checked above.
        if folder.starts_with(&run.target) && scan::link_out(&run.target, folder).is_some() {
            continue;
        }
        // Only an empty folder can be removed this way.
        let _ = fs::remove_dir(folder);
    }
    if !outcome.stopped {
        run.state = if outcome.problems.is_empty() {
            State::Undone
        } else {
            State::Partly
        };
    }
    let mut done = done.into_iter();
    steps.moves.retain(|_| done.next() == Some(false));
    save_steps(&steps, run, history)
        .and_then(|()| save(run, history))
        .map_err(|_| "The files are back, but the history could not be written.")?;
    Ok(outcome)
}

/// Takes the steps in their order, or from the last to the first. Also says
/// for each step whether it is done.
fn walk(steps: &[Move], back: bool, run: &Run, control: &Control) -> (Outcome, Vec<bool>) {
    let mut outcome = Outcome::default();
    control.files.1.store(steps.len() as u64, Ordering::Relaxed);
    let mut order: Vec<usize> = (0..steps.len()).collect();
    if back {
        order.reverse();
    }
    let mut done = vec![false; steps.len()];
    let mut synced = BTreeSet::new();
    let mut extras = Extras::new(steps);
    let mut at = 0;
    while at < order.len() {
        // Files that trade places begin with one that steps aside, and end
        // when it is back. There is no stopping in between.
        let aside = Some(steps[order[at]].way(back).1).filter(|to| is_aside(to));
        let end = aside.and_then(|aside| {
            let mut rest = order[at..].iter();
            rest.position(|step| steps[*step].way(back).0 == aside)
        });
        let now = &order[at..=at + end.unwrap_or(0)];
        let part: Vec<&Move> = now.iter().map(|step| &steps[*step]).collect();
        at += now.len();
        outcome.stopped |= control.stopped();
        let is_cut_off = part.len() > 1 && aside.is_some_and(|to| fs::symlink_metadata(to).is_ok());
        if outcome.stopped && !is_cut_off {
            // Some of the rest can have moved before a crash.
            let moved = !back && has_moved(&part);
            now.iter().for_each(|step| done[*step] = moved);
            continue;
        }
        let result = match part[..] {
            [step] if !back && !extras.hold(step) => {
                Err("Its other copy is gone or changed, so it was left where it is.".into())
            }
            [step] => one(step, back, run, control),
            _ => circle(&part, back, run, control),
        };
        // A file that is in its new place anyway, or could not leave its other
        // name, still needs the undo.
        let moved = result.is_ok() || !(back || run.keep) && has_moved(&part);
        now.iter().for_each(|step| done[*step] = moved);
        match result {
            Ok(()) => {
                outcome.done += part.iter().filter(|step| !is_aside(&step.to)).count();
                synced.extend(part.iter().filter_map(|step| step.way(back).1.parent()));
            }
            Err(_) if control.live.is_stopped() => outcome.stopped = true,
            Err(reason) => {
                let stays = part.iter().map(|step| step.way(back).0);
                let stays = stays.filter(|from| !is_aside(from));
                let problems = stays.map(|from| (from.to_owned(), reason.clone()));
                outcome.problems.extend(problems);
            }
        }
        control.files.0.store(at as u64, Ordering::Relaxed);
    }
    for folder in synced {
        sync_folder(folder);
    }
    (outcome, done)
}

/// Looks whether extra copies still have the file that they are a copy of.
struct Extras<'a> {
    /// Where the files of this run go.
    ways: HashMap<&'a Path, &'a Path>,
    seen: HashMap<&'a [PathBuf; 2], bool>,
}

impl<'a> Extras<'a> {
    fn new(steps: &'a [Move]) -> Self {
        Self {
            ways: steps.iter().map(|step| step.way(false)).collect(),
            seen: HashMap::new(),
        }
    }

    fn hold(&mut self, step: &'a Move) -> bool {
        let Some(files) = &step.extra else {
            return true;
        };
        // Either one can be in its new place already.
        let places = |file: &'a Path| {
            std::iter::successors(Some(file), |at| self.ways.get(at).copied()).take(3)
        };
        *self.seen.entry(files).or_insert_with(|| {
            places(&files[0]).any(|a| places(&files[1]).any(|b| a != b && same_content(a, b)))
        })
    }
}

/// The name a file has while others take the places in a circle.
fn is_aside(path: &Path) -> bool {
    let name = scan::name(path);
    name.starts_with(".sortwiz-") && name.ends_with(".part")
}

/// Whether a step, or a whole circle, was taken before. A circle that was cut
/// off counts too.
fn has_moved(steps: &[&Move]) -> bool {
    match steps {
        [step] => step.is_at(&step.to),
        _ => fs::symlink_metadata(&steps[0].to).is_ok() || has_traded(steps, false),
    }
}

/// Whether files have already traded places. If they all look the same, it
/// counts as no.
fn has_traded(steps: &[&Move], back: bool) -> bool {
    let is_at_old = |step: &&Move| {
        let from = step.way(back).0;
        is_aside(from) || step.is_at(from)
    };
    steps[1..].iter().all(|step| step.is_at(step.way(back).1)) && !steps.iter().all(is_at_old)
}

/// Files that trade places. All of them move, or all keep their names.
fn circle(steps: &[&Move], back: bool, run: &Run, control: &Control) -> Result<(), String> {
    let gone = |path: &Path| fs::symlink_metadata(path).is_err();
    let aside = steps[0].way(back).1;
    let mut next = 0;
    if !gone(aside) {
        // It was cut off in here. The place that is free says after which step.
        let free = steps.iter().position(|step| gone(step.way(back).0));
        next = free.ok_or_else(|| still_aside(aside))? + 1;
    } else if has_traded(steps, back) {
        // It was done before the last time stopped.
        return Ok(());
    }
    for (at, step) in steps.iter().enumerate().skip(next) {
        if let Err(reason) = one(step, back, run, control) {
            for step in steps[..at].iter().rev() {
                let (from, to) = step.way(back);
                let _ = rename_new(to, from);
            }
            return Err(if gone(aside) {
                format!("It trades names with other files, and one could not move. {reason}")
            } else {
                still_aside(aside)
            });
        }
    }
    Ok(())
}

fn still_aside(aside: &Path) -> String {
    format!(
        "Another file took its name, so one file is still called {}.",
        scan::name(aside)
    )
}

/// The name of a copy that is not complete yet. Only this run uses it.
fn part(run: &Run, to: &Path) -> PathBuf {
    to.with_file_name(format!(".sortwiz-{}.part", run.id))
}

/// Removes what a power cut left of a copy.
fn remove_parts(steps: &Steps, run: &Run) {
    let ways = steps
        .moves
        .iter()
        .flat_map(|step| [(&run.root, &step.from), (&run.target, &step.to)]);
    let parts: BTreeSet<_> = ways.map(|(base, path)| (base, part(run, path))).collect();
    for (base, part) in parts {
        if let Some(folder) = part.parent()
            && scan::link_out(base, folder).is_none()
        {
            let _ = fs::remove_file(part);
        }
    }
}

fn one(step: &Move, back: bool, run: &Run, control: &Control) -> Result<(), String> {
    let (from, to) = step.way(back);
    let source = if back { &run.target } else { &run.root };
    if let Some(link) = from
        .parent()
        .and_then(|folder| scan::link_out(source, folder))
    {
        return Err(format!(
            "Its source folder {} now leads elsewhere.",
            link.display()
        ));
    }
    // It was moved before the last time stopped, or it never left.
    if step.is_at(to) && !run.keep && !step.is_at(from) {
        return Ok(());
    }
    if (run.keep || back) && key(from) != key(to) && step.is_same(from, to) {
        return Ok(());
    }
    if !step.is_at(from) {
        return Err(if from.exists() {
            "It changed since the preview, so it was left where it is.".into()
        } else {
            "It is not there any more.".into()
        });
    }
    if let Some(folder) = to.parent() {
        let base = if back { &run.root } else { &run.target };
        if let Some(link) = scan::link_out(base, folder) {
            return Err(scan::leads_out(&link));
        }
        fs::create_dir_all(folder).map_err(|error| explain(&error))?;
    }
    if !run.keep {
        match rename_new(from, to) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == ErrorKind::CrossesDevices => {}
            Err(error) => return Err(explain(&error)),
        }
    }
    carry(step, back, run, control)
}

/// To another disk, or a copy: the file gets its name when it is complete and
/// checked. Only then the old one goes.
fn carry(step: &Move, back: bool, run: &Run, control: &Control) -> Result<(), String> {
    let (from, to) = step.way(back);
    let part = part(run, to);
    let _ = fs::remove_file(&part);
    let options = Options {
        verify: true,
        // One file at a time does not need more, and starts faster.
        threads: if step.size < (64 << 20) { 1 } else { 0 },
        live: Some(control.live.clone()),
        // On Windows and macOS only the copy of the system takes the extra data along.
        force_strategy: (!cfg!(target_os = "linux") && !extra_data(from).is_empty())
            .then_some(CopyStrategy::OsCopy),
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
        if !run.keep && loses(from, &part) {
            return Err(
                "Its tags or access rights would get lost on the way, so it was left where it is."
                    .into(),
            );
        }
        if !step.is_at(from) {
            return Err("It changed while it was copied, so it was left where it is.".into());
        }
        rename_new(&part, to).map_err(|error| explain(&error))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
        return result;
    }
    if !run.keep {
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

/// Whether the copy lacks something that a person can miss.
fn loses(from: &Path, copy: &Path) -> bool {
    /// Notes of the system or the browser, which come back or tell nothing about the file.
    const NOTES: [&str; 9] = [
        "security.selinux",
        "security.ima",
        "security.evm",
        "user.xdg.origin.url",
        "user.xdg.referrer.url",
        "com.apple.provenance",
        "com.apple.lastuseddate#PS",
        "com.apple.macl",
        ":Zone.Identifier:$DATA",
    ];
    let there = extra_data(copy);
    extra_data(from)
        .iter()
        .any(|name| !there.contains(name) && !NOTES.contains(&name.as_str()))
}

/// The names of what a file has besides its content: tags, comments, access rights.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn extra_data(path: &Path) -> Vec<String> {
    // Linux never has a longer list.
    let mut names = vec![0u8; 1 << 16];
    let length = rustix::fs::listxattr(path, &mut names[..]).unwrap_or(0);
    names[..length]
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect()
}

/// The streams of a file on Windows, without the one that is its content.
#[cfg(windows)]
fn extra_data(path: &Path) -> Vec<String> {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        FindClose, FindFirstStreamW, FindNextStreamW, FindStreamInfoStandard,
        WIN32_FIND_STREAM_DATA,
    };
    let Ok(path) = wide(path) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    // SAFETY: the path ends with a zero, `found` has the type that this kind of
    // search fills in, and the search is closed once.
    unsafe {
        let mut found: WIN32_FIND_STREAM_DATA = std::mem::zeroed();
        let into = (&raw mut found).cast();
        let search = FindFirstStreamW(path.as_ptr(), FindStreamInfoStandard, into, 0);
        if search == INVALID_HANDLE_VALUE {
            return names;
        }
        loop {
            let name = found.cStreamName.split(|letter| *letter == 0).next();
            names.push(String::from_utf16_lossy(name.unwrap_or_default()));
            if FindNextStreamW(search, (&raw mut found).cast()) == 0 {
                break;
            }
        }
        FindClose(search);
    }
    names.retain(|name| name != "::$DATA");
    names
}

fn remove_copies(moves: &[Move], control: &Control) -> (Outcome, Vec<bool>) {
    let mut outcome = Outcome::default();
    control.files.1.store(moves.len() as u64, Ordering::Relaxed);
    let mut done = vec![false; moves.len()];
    let gone = |step: &Move| fs::symlink_metadata(&step.to).is_err();
    // When all of them are gone, their disk is more likely to be away.
    let away = moves.iter().all(gone);
    for (at, step) in moves.iter().enumerate() {
        if control.stopped() {
            outcome.stopped = true;
            break;
        }
        // The copy only goes while the original is there and both are untouched.
        done[at] = if gone(step) {
            !away
        } else {
            step.is_same(&step.from, &step.to) && fs::remove_file(&step.to).is_ok()
        };
        if done[at] {
            outcome.done += 1;
        } else {
            let reason = if away {
                "It is not there any more."
            } else {
                "It changed since it was copied, so it was left where it is."
            };
            outcome.problems.push((step.to.clone(), reason.into()));
        }
        control.files.0.store(at as u64 + 1, Ordering::Relaxed);
    }
    (outcome, done)
}

/// Removes the folders the files came from, as far as nothing is left in them.
fn remove_empty<'a>(folders: impl Iterator<Item = &'a Path>, root: &Path) {
    let folders: BTreeSet<&Path> = folders.collect();
    // The inner ones come last in this order.
    for folder in folders.into_iter().rev() {
        let mut folder = folder;
        while folder != root
            && folder.starts_with(root)
            && scan::link_out(root, folder).is_none()
            && fs::remove_dir(folder).is_ok()
        {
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

/// A path as Windows wants it. Without this start it stops at 260 letters.
#[cfg(windows)]
fn wide(path: &Path) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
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
}

#[cfg(windows)]
fn rename_free(from: &Path, to: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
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
    use crate::scan::Kind;

    fn step(from: PathBuf, to: PathBuf, item: usize) -> Entry {
        Entry {
            item,
            state: plan::State::Move,
            moves: vec![(from, to)],
            unsure: None,
        }
    }

    /// The files of these steps as the preview read them.
    fn items(entries: &[Entry]) -> Vec<Item> {
        let read = |entry: &Entry| {
            let path = &entry.moves[0].0;
            let mut item = crate::facts::tests::item(path.to_str().unwrap(), Kind::Other, &[]);
            if let Ok(meta) = fs::metadata(path) {
                item.group.main.size = meta.len();
                item.group.main.changed = meta.modified().unwrap();
            }
            item
        };
        entries.iter().map(read).collect()
    }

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
            self.begin_to(moves, keep, self.folder.path())
        }

        fn begin_to(&self, moves: &[(&str, &str)], keep: bool, target: &Path) -> Run {
            let entries: Vec<_> = moves
                .iter()
                .enumerate()
                .map(|(item, (from, to))| step(self.at(from), self.at(to), item))
                .collect();
            let items = items(&entries);
            let plan = Plan {
                entries,
                problems: Vec::new(),
            };
            begin(
                &plan,
                &items,
                self.folder.path(),
                target,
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
        // The computer stopped after one file and in the middle of a copy.
        fs::create_dir_all(place.at("T")).unwrap();
        fs::rename(place.at("a"), place.at("T/a")).unwrap();
        fs::write(part(&run, &place.at("T/b")), "b").unwrap();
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
        let entries = vec![
            step(place.at("a"), other.path().join("x/a"), 0),
            step(place.at("sub/b"), other.path().join("b"), 1),
        ];
        let items = items(&entries);
        let plan = Plan {
            entries,
            problems: Vec::new(),
        };
        let mut run = begin(
            &plan,
            &items,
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

    #[test]
    fn an_empty_file_is_not_written_over_either() {
        let place = Box::new(&["a"]);
        let mut run = place.begin(&[("a", "T/a")], false);
        fs::create_dir_all(place.at("T")).unwrap();
        fs::write(place.at("T/a"), "").unwrap();
        assert_eq!(place.go(&mut run).problems.len(), 1);
        assert_eq!(place.all(), ["T/a=", "a=a"]);
    }

    #[test]
    fn a_change_since_the_preview_counts() {
        let place = Box::new(&["a", "b"]);
        let entries = vec![
            step(place.at("a"), place.at("T/a"), 0),
            step(place.at("b"), place.at("T/b"), 1),
        ];
        let items = items(&entries);
        let plan = Plan {
            entries,
            problems: Vec::new(),
        };
        // The preview is on the screen while somebody writes.
        fs::write(place.at("a"), "a new text").unwrap();
        let (root, history) = (place.folder.path(), place.history.path());
        let mut run = begin(&plan, &items, root, root, false, history).unwrap();
        assert_eq!(place.go(&mut run).problems.len(), 1);
        assert_eq!(place.all(), ["T/b=b", "a=a new text"]);
    }

    #[test]
    fn an_extra_copy_only_goes_aside_while_the_other_one_is_there() {
        for gone in [false, true] {
            let place = Box::new(&["a", "b", "x"]);
            for extra in ["a (1)", "b (1)"] {
                fs::copy(place.at(&extra[..1]), place.at(extra)).unwrap();
            }
            let mut entries: Vec<_> = [
                ("a", "T/a"),
                ("a (1)", "Duplicates/a (1)"),
                ("b (1)", "Duplicates/b (1)"),
                // It takes the place that the original had.
                ("x", "a"),
            ]
            .iter()
            .enumerate()
            .map(|(item, (from, to))| step(place.at(from), place.at(to), item))
            .collect();
            entries[1].state = plan::State::Extra(place.at("a"));
            entries[2].state = plan::State::Extra(place.at("b"));
            let items = items(&entries);
            let plan = Plan {
                entries,
                problems: Vec::new(),
            };
            if gone {
                fs::remove_file(place.at("b")).unwrap();
            }
            let (root, history) = (place.folder.path(), place.history.path());
            let mut run = begin(&plan, &items, root, root, false, history).unwrap();
            assert_eq!(place.go(&mut run).problems.len(), usize::from(gone));
            assert!(place.at("Duplicates/a (1)").is_file() && place.at("T/a").is_file());
            assert_eq!(place.at("b (1)").is_file(), gone);
        }
    }

    #[test]
    fn going_on_waits_for_the_disk() {
        let place = Box::new(&["a.txt"]);
        let disk = tempfile::tempdir().unwrap();
        // One folder was there before the run, the other one was not.
        fs::create_dir(disk.path().join("old")).unwrap();
        for name in ["old", "new"] {
            let target = disk.path().join(name);
            let entries = vec![step(place.at("a.txt"), target.join("x/a.txt"), 0)];
            let items = items(&entries);
            let problems = Vec::new();
            let plan = Plan { entries, problems };
            let (root, history) = (place.folder.path(), place.history.path());
            let mut run = begin(&plan, &items, root, &target, false, history).unwrap();
            let away = disk.path().with_extension("away");
            fs::rename(disk.path(), &away).unwrap();
            let said = go(&mut run, true, history, &Control::default()).unwrap_err();
            assert!(said.contains("Connect its disk"), "{said}");
            assert!(!disk.path().exists());
            assert_eq!(
                (run.state, place.all()),
                (State::Open, vec!["a.txt=a.txt".into()])
            );
            fs::rename(&away, disk.path()).unwrap();
            assert_eq!(place.go(&mut run).done, 1);
            place.undo(&mut run);
        }
    }

    #[test]
    fn an_undo_that_could_not_do_all_can_be_tried_again() {
        for keep in [false, true] {
            let place = Box::new(&["in/a", "in/b"]);
            let before = place.all();
            let mut run = place.begin(&[("in/a", "usb/a"), ("in/b", "usb/b")], keep);
            run.target = place.at("usb");
            assert_eq!(place.go(&mut run).done, 2);
            // The disk is away, and its folder with it.
            fs::rename(place.at("usb"), place.at("away")).unwrap();
            let control = Control::default();
            assert!(undo(&mut run, place.history.path(), &control).is_err());
            assert_eq!(run.state, State::Done);
            // The folder is there, but not what was in it.
            fs::create_dir(place.at("usb")).unwrap();
            assert_eq!(place.undo(&mut run).problems.len(), 2);
            assert_eq!(history(place.history.path())[0].state, State::Partly);
            let _ = fs::remove_dir(place.at("usb"));
            fs::rename(place.at("away"), place.at("usb")).unwrap();
            assert_eq!(place.undo(&mut run).problems, []);
            assert_eq!(history(place.history.path())[0].state, State::Undone);
            let _ = fs::remove_dir(place.at("usb"));
            assert_eq!(place.all(), before);
        }
    }

    #[test]
    fn a_copy_is_known_by_its_content() {
        let place = Box::new(&["a", "b"]);
        let mut run = place.begin(&[("a", "T/a"), ("b", "T/b")], true);
        // The same size and time, but not the same file.
        let time = fs::metadata(place.at("a")).unwrap().modified().unwrap();
        let other = |path: &str| {
            fs::create_dir_all(place.at("T")).unwrap();
            fs::write(place.at(path), "X").unwrap();
            let file = File::options().write(true).open(place.at(path)).unwrap();
            file.set_modified(time).unwrap();
        };
        other("T/a");
        let outcome = place.go(&mut run);
        assert_eq!((outcome.done, outcome.problems.len()), (1, 1));
        other("T/b");
        assert_eq!(place.undo(&mut run).done, 0);
        assert_eq!(place.all(), ["T/a=X", "T/b=X", "a=a", "b=b"]);
    }

    #[test]
    fn files_that_trade_places_all_move_or_all_stay() {
        let place = Box::new(&["a", "b2", "c33"]);
        let before = place.all();
        let moves = [("a", "b2"), ("b2", "c33"), ("c33", "a")];
        let circle = ["a=c33", "b2=a", "c33=b2"];
        // One of them changes just before its turn.
        let mut run = place.begin(&moves, false);
        fs::write(place.at("b2"), "new text").unwrap();
        let outcome = place.go(&mut run);
        assert_eq!((outcome.done, outcome.problems.len()), (0, 3));
        assert_eq!(place.all(), ["a=a", "b2=new text", "c33=c33"]);
        assert_eq!(place.undo(&mut run).problems, []);
        fs::write(place.at("b2"), "b2").unwrap();

        // Cut off after each step, and then on, back, or on with a stop at once.
        for cut in 0..=4 {
            for next in ["on", "back", "stop"] {
                let mut run = place.begin(&moves, false);
                let steps = read_steps(&run, place.history.path()).unwrap().moves;
                assert_eq!(steps.len(), 4);
                for step in &steps[..cut] {
                    rename_new(&step.from, &step.to).unwrap();
                }
                if next == "on" {
                    assert_eq!(place.go(&mut run).problems, []);
                    assert_eq!(place.all(), circle);
                } else if next == "stop" {
                    let control = Control::default();
                    control.live.stop();
                    let outcome = go(&mut run, true, place.history.path(), &control).unwrap();
                    assert!(outcome.stopped);
                    if cut == 0 {
                        assert_eq!(place.all(), before);
                    } else {
                        assert_eq!(place.all(), circle);
                    }
                }
                assert_eq!(place.undo(&mut run).problems, []);
                assert_eq!(place.all(), before);
            }
        }
    }

    #[test]
    fn undo_knows_what_moved_before_a_crash_and_a_stop() {
        for keep in [false, true] {
            let place = Box::new(&["a", "b", "c"]);
            let before = place.all();
            let moves = [("a", "T/a"), ("b", "T/b"), ("c", "T/c")];
            let mut run = place.begin(&moves, keep);
            assert_eq!(place.go(&mut run).done, 3);
            if !keep {
                fs::rename(place.at("T/c"), place.at("c")).unwrap();
            }
            // It goes on after a crash, and is stopped at once.
            let control = Control::default();
            control.live.stop();
            let outcome = go(&mut run, true, place.history.path(), &control).unwrap();
            assert!(outcome.stopped);
            assert_eq!(place.undo(&mut run).problems, []);
            assert_eq!((place.all(), run.state), (before, State::Undone));
        }
    }

    #[test]
    fn an_undo_that_was_cut_off_at_its_end_can_finish() {
        let place = Box::new(&["a"]);
        let mut run = place.begin(&[("a", "T/a")], false);
        run.target = place.at("T");
        assert_eq!(place.go(&mut run).done, 1);
        // The file is back and the folder is gone, but nobody wrote it down.
        fs::rename(place.at("T/a"), place.at("a")).unwrap();
        fs::remove_dir(place.at("T")).unwrap();
        run.state = State::Undoing;
        assert_eq!(place.undo(&mut run).problems, []);
        assert_eq!(run.state, State::Undone);
    }

    #[test]
    fn a_stop_waits_until_all_have_traded_places() {
        let names: Vec<String> = (0..400).map(|at| format!("{at:03}")).collect();
        let files: Vec<&str> = names.iter().map(String::as_str).collect();
        let place = Box::new(&files);
        let before = place.all();
        let moves: Vec<_> = files
            .chunks(2)
            .flat_map(|two| [(two[0], two[1]), (two[1], two[0])])
            .collect();
        // The stop comes at another moment each time.
        for _ in 0..20 {
            let mut run = place.begin(&moves, false);
            for back in [false, true] {
                let control = Control::default();
                std::thread::scope(|scope| {
                    scope.spawn(|| {
                        while control.files.0.load(Ordering::Relaxed) < 20
                            && !control.live.is_stopped()
                        {
                            std::hint::spin_loop();
                        }
                        control.live.stop();
                    });
                    let history = place.history.path();
                    let result = if back {
                        undo(&mut run, history, &control)
                    } else {
                        go(&mut run, true, history, &control)
                    };
                    control.live.stop();
                    result.unwrap();
                });
                assert!(!place.all().iter().any(|file| file.contains(".part")));
            }
            assert_eq!(place.undo(&mut run).problems, []);
            assert_eq!(place.all(), before);
        }
    }

    fn redirect(link: &Path, other: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(other, link).unwrap();
        #[cfg(windows)]
        {
            // A directory junction exercises the same check without needing
            // administrator rights or Windows developer mode for symlinks.
            let junction = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command"])
                .arg("New-Item -ItemType Junction -Path $env:SORTWIZ_LINK -Target $env:SORTWIZ_FOLDER -ErrorAction Stop | Out-Null")
                .env("SORTWIZ_LINK", link)
                .env("SORTWIZ_FOLDER", other)
                .status()
                .unwrap();
            assert!(junction.success());
            assert_eq!(link.canonicalize().unwrap(), other.canonicalize().unwrap());
        }
    }

    #[test]
    fn a_redirected_root_stops_resume_and_undo_before_cleanup() {
        let place = Box::new(&["a"]);
        let mut run = place.begin(&[("a", "T/a")], true);
        assert_eq!(place.go(&mut run).done, 1);
        let outside = tempfile::tempdir().unwrap();
        let other = outside.path().join("elsewhere");
        fs::rename(place.folder.path(), &other).unwrap();
        redirect(place.folder.path(), &other);
        let history = place.history.path();
        let control = Control::default();
        assert!(
            go(&mut run, true, history, &control)
                .unwrap_err()
                .contains("elsewhere")
        );
        assert!(
            undo(&mut run, history, &control)
                .unwrap_err()
                .contains("elsewhere")
        );
        assert_eq!(run.state, State::Done);
        assert_eq!(fs::read(other.join("T/a")).unwrap(), b"a");
        #[cfg(unix)]
        fs::remove_file(place.folder.path()).unwrap();
        #[cfg(windows)]
        fs::remove_dir(place.folder.path()).unwrap();
        fs::rename(&other, place.folder.path()).unwrap();
        assert_eq!(place.undo(&mut run).done, 1);
    }

    #[test]
    fn redirected_parent_stops_a_missing_target_and_a_completed_copy() {
        for copied in [false, true] {
            let place = Box::new(&["a"]);
            let parent = place.at("parent");
            let target = parent.join("sorted");
            fs::create_dir(&parent).unwrap();
            let mut run = place.begin_to(&[("a", "parent/sorted/a")], true, &target);
            if copied {
                assert_eq!(place.go(&mut run).done, 1);
            }
            let outside = tempfile::tempdir().unwrap();
            let other = outside.path().join("elsewhere");
            fs::rename(&parent, &other).unwrap();
            redirect(&parent, &other);
            let history = place.history.path();
            let control = Control::default();
            let saved = read_steps(&run, history).unwrap();
            if copied {
                let partial = part(&run, &target.join("a"));
                fs::write(&partial, "unrelated").unwrap();
                assert!(
                    undo(&mut run, history, &control)
                        .unwrap_err()
                        .contains("elsewhere")
                );
                assert_eq!(fs::read(other.join("sorted/a")).unwrap(), b"a");
                assert_eq!(fs::read(&partial).unwrap(), b"unrelated");
                assert_eq!(run.state, State::Done);
            } else {
                assert!(
                    go(&mut run, true, history, &control)
                        .unwrap_err()
                        .contains("elsewhere")
                );
                assert!(!other.join("sorted").exists());
                assert_eq!(run.state, State::Open);
            }
            // Legacy runs cannot establish which folder the link used to select.
            let mut legacy = serde_json::to_value(&saved).unwrap();
            legacy.as_object_mut().unwrap().remove("root_links");
            let legacy: Steps = serde_json::from_value(legacy).unwrap();
            assert!(check_roots(&legacy, &run).unwrap_err().contains("manually"));
        }
    }

    #[test]
    fn intentionally_linked_parent_can_still_be_used_while_unchanged() {
        let place = Box::new(&["a"]);
        let elsewhere = tempfile::tempdir().unwrap();
        redirect(&place.at("parent"), elsewhere.path());
        let target = place.at("parent/sorted");
        let mut run = place.begin_to(&[("a", "parent/sorted/a")], true, &target);
        assert_eq!(place.go(&mut run).done, 1);
        assert_eq!(fs::read(elsewhere.path().join("sorted/a")).unwrap(), b"a");
        assert_eq!(place.undo(&mut run).done, 1);
        assert!(!elsewhere.path().join("sorted").exists());
    }

    #[test]
    fn undo_does_not_remove_files_through_a_redirected_folder() {
        let place = Box::new(&["a"]);
        let mut run = place.begin(&[("a", "T/a")], true);
        assert_eq!(place.go(&mut run).done, 1);
        let outside = tempfile::tempdir().unwrap();
        let other = outside.path().join("elsewhere");
        fs::rename(place.at("T"), &other).unwrap();
        let partial = part(&run, &other.join("a"));
        fs::write(&partial, "unrelated").unwrap();
        redirect(&place.at("T"), &other);
        let result = undo(&mut run, place.history.path(), &Control::default());
        assert!(result.unwrap_err().contains("outside"));
        assert_eq!(run.state, State::Done);
        assert_eq!(fs::read(other.join("a")).unwrap(), b"a");
        assert_eq!(fs::read(&partial).unwrap(), b"unrelated");
        #[cfg(unix)]
        fs::remove_file(place.at("T")).unwrap();
        #[cfg(windows)]
        fs::remove_dir(place.at("T")).unwrap();
        fs::remove_file(&partial).unwrap();
        fs::rename(&other, place.at("T")).unwrap();
        assert_eq!(place.undo(&mut run).done, 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_came_after_the_preview_is_not_followed() {
        let place = Box::new(&["in/a", "in/b", "out/x"]);
        let moves = [("in/a", "in/T/a"), ("in/b", "in/U/b")];
        let mut run = place.begin(&moves, false);
        run.root = place.at("in");
        run.target = place.at("in");
        std::os::unix::fs::symlink(place.at("out"), place.at("in/T")).unwrap();
        // One that stays inside is fine.
        fs::create_dir(place.at("in/own")).unwrap();
        std::os::unix::fs::symlink("own", place.at("in/U")).unwrap();
        let outcome = place.go(&mut run);
        assert_eq!((outcome.done, outcome.problems.len()), (1, 1));
        assert!(place.at("in/a").is_file() && place.at("in/own/b").is_file());
        assert!(!place.at("out/a").exists());
    }

    /// The other disk is a real one here, `/dev/shm`.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_that_would_lose_its_tags_stays() {
        use rustix::fs::{XattrFlags, setxattr};
        let Ok(other) = tempfile::tempdir_in("/dev/shm") else {
            return;
        };
        let place = Box::new(&["a", "b", "c"]);
        let tag = |file: &str, name: &str| {
            setxattr(place.at(file), name, b"x", XattrFlags::empty()).is_ok()
        };
        if !tag("a", "user.xdg.tags") || !tag("b", "user.xdg.origin.url") {
            return;
        }
        let mut entries = Vec::new();
        for (item, name) in ["a", "b", "c"].iter().enumerate() {
            entries.push(step(place.at(name), other.path().join(name), item));
        }
        let items = items(&entries);
        let plan = Plan {
            entries,
            problems: Vec::new(),
        };
        let (root, history) = (place.folder.path(), place.history.path());
        let mut run = begin(&plan, &items, root, other.path(), false, history).unwrap();
        let outcome = place.go(&mut run);
        assert_eq!((outcome.done, outcome.problems.len()), (2, 1));
        assert_eq!(place.all(), ["a=a"]);
        assert_eq!(fs::read_dir(other.path()).unwrap().count(), 2);
    }

    #[cfg(windows)]
    #[test]
    fn the_streams_of_a_file_are_found() {
        let place = Box::new(&["a"]);
        assert_eq!(extra_data(&place.at("a")), Vec::<String>::new());
        // Joined to the folder, `a:note` would be a file on drive A.
        fs::write(format!("{}:note", place.at("a").display()), "x").unwrap();
        assert_eq!(extra_data(&place.at("a")), [":note:$DATA"]);
        fs::write(place.at("b"), "a").unwrap();
        assert!(loses(&place.at("a"), &place.at("b")));
    }
}
