//! The window's state and what a click does.

mod bar;
mod files;
mod kinds;
mod options;
mod parts;
mod runs;
#[cfg(test)]
mod tests;
mod tree;
mod view;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

use eframe::egui;
use wiz_ui::settings::SettingsState;
use wiz_ui::transfer::Speed;

use crate::facts::{self, Item};
use crate::online;
use crate::plan::{self, Plan, State};
use crate::scan::{self, Kind, Left};
use crate::settings::{Folders, Online, Settings};
use crate::work::{self, Control, Outcome, Run};
use tree::Tree;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Sort,
    History,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    Folders,
    Files,
    Staying,
}

/// What a run does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Sort,
    GoOn,
    Undo,
}

/// Reading a folder.
#[derive(Default)]
struct Reading {
    stop: AtomicBool,
    found: AtomicU64,
    read: AtomicU64,
}

struct Working {
    job: Job,
    run: Run,
    control: Arc<Control>,
    speed: Speed,
}

/// How the last run ended.
struct Ended {
    job: Job,
    run: Run,
    result: Result<Outcome, String>,
}

#[derive(Default)]
struct LookUp {
    stop: AtomicBool,
    count: (AtomicU64, AtomicU64),
}

struct Read {
    items: Vec<Item>,
    left: Vec<(PathBuf, Left)>,
    caution: Option<&'static str>,
}

enum Message {
    Read(u64, Read),
    LookedUp(u64, Vec<Item>, Vec<String>),
    Planned(u64, Plan, Tree),
    Worked(Run, Result<Outcome, String>),
    Picked {
        target: bool,
        folder: Option<PathBuf>,
    },
}

pub struct Sorter {
    context: egui::Context,
    send: mpsc::Sender<Message>,
    events: mpsc::Receiver<Message>,
    folders: Folders,
    pub settings: Settings,
    saved: Settings,
    problem: Option<String>,

    root: Option<PathBuf>,
    /// Another place for the sorted files.
    target: Option<PathBuf>,
    /// Counts the folders that were opened, so a late answer is dropped.
    run: u64,
    reading: Option<Arc<Reading>>,
    read: bool,
    items: Arc<Vec<Item>>,
    left: Vec<(PathBuf, Left)>,
    /// Why this folder may be better left alone.
    caution: Option<&'static str>,
    looking_up: Option<Arc<LookUp>>,
    /// The services the items on the screen were read with.
    asked: Online,
    notes: Vec<String>,

    plan: Plan,
    tree: Tree,
    /// What the plan was made for, and what it should be made for.
    planned: u64,
    wanted: u64,
    planning: Option<(u64, Arc<AtomicBool>)>,

    working: Option<Working>,
    ended: Option<Ended>,
    runs: Vec<Run>,
    details: bool,
    closing: bool,

    page: Page,
    tab: Tab,
    /// The folders in the preview that are open. None before the first look.
    open: Option<HashSet<String>>,
    /// The kinds whose pattern the person writes.
    writing: HashSet<Kind>,
    options: SettingsState,
}

impl Sorter {
    pub fn start(context: egui::Context, folders: Folders, root: Option<PathBuf>) -> Self {
        let (send, events) = mpsc::channel();
        let settings = Settings::load(&folders.config);
        let mut sorter = Self {
            context,
            send,
            events,
            saved: settings.clone(),
            settings,
            problem: None,
            root: None,
            target: None,
            run: 0,
            reading: None,
            read: false,
            items: Arc::default(),
            left: Vec::new(),
            caution: None,
            looking_up: None,
            asked: Online::default(),
            notes: Vec::new(),
            plan: Plan::default(),
            tree: Tree::default(),
            planned: 0,
            wanted: 0,
            planning: None,
            working: None,
            ended: None,
            runs: work::history(&folders.data),
            details: false,
            closing: false,
            page: Page::Sort,
            tab: Tab::Folders,
            open: None,
            writing: HashSet::new(),
            options: SettingsState::default(),
            folders,
        };
        if let Some(root) = root {
            sorter.open(root);
        }
        sorter
    }

    fn spawn(&self, work: impl FnOnce() -> Message + Send + 'static) {
        let (send, context) = (self.send.clone(), self.context.clone());
        std::thread::spawn(move || {
            // The window can be gone by now.
            let _ = send.send(work());
            context.request_repaint();
        });
    }

    pub fn open(&mut self, folder: PathBuf) {
        if self.working.is_some() {
            return;
        }
        let folder = if folder.is_dir() {
            folder
        } else {
            folder.parent().map(Path::to_owned).unwrap_or(folder)
        };
        let folder = std::path::absolute(&folder).unwrap_or(folder);
        self.page = Page::Sort;
        self.problem = match folder.is_dir() {
            true => scan::refuse(&folder),
            false => Some("This folder is not there.".into()),
        };
        if self.problem.is_some() {
            return;
        }
        if self.root.as_ref() != Some(&folder) {
            self.open = None;
            self.tab = Tab::Folders;
        }
        self.root = Some(folder);
        self.reload();
    }

    /// Reads the folder again.
    pub fn reload(&mut self) {
        let Some(root) = self.root.clone().filter(|_| self.working.is_none()) else {
            return;
        };
        self.stop_reading();
        self.run += 1;
        self.asked = self.settings.online.clone();
        self.ended = None;
        self.read = false;
        self.items = Arc::default();
        self.left.clear();
        self.caution = None;
        self.notes.clear();
        self.plan = Plan::default();
        self.tree = Tree::default();
        let reading = Arc::new(Reading::default());
        self.reading = Some(reading.clone());
        let (run, deep) = (self.run, self.settings.deep);
        self.spawn(move || {
            let found = scan::scan(&root, deep, &reading.stop, &reading.found);
            let mut items = facts::read(found.groups, &reading.stop, &reading.read);
            plan::find_copies(&mut items, &reading.stop);
            Message::Read(
                run,
                Read {
                    items,
                    left: found.left,
                    caution: scan::caution(&root),
                },
            )
        });
    }

    fn stop_reading(&mut self) {
        if let Some(reading) = self.reading.take() {
            reading.stop.store(true, Ordering::Relaxed);
        }
        if let Some(looking) = self.looking_up.take() {
            looking.stop.store(true, Ordering::Relaxed);
        }
    }

    fn poll(&mut self) {
        while let Ok(message) = self.events.try_recv() {
            match message {
                Message::Read(run, read) if run == self.run => {
                    self.reading = None;
                    self.read = true;
                    self.items = Arc::new(read.items);
                    self.left = read.left;
                    self.caution = read.caution;
                    self.wanted += 1;
                    self.look_up();
                }
                Message::LookedUp(run, items, notes) if run == self.run => {
                    self.looking_up = None;
                    self.items = Arc::new(items);
                    self.notes = notes;
                    self.wanted += 1;
                }
                Message::Planned(planned, plan, tree) => {
                    self.planning = None;
                    if planned == self.wanted {
                        self.planned = planned;
                        self.plan = plan;
                        self.tree = tree;
                        let open = self.open.get_or_insert_with(|| self.tree.first_look());
                        self.tree.show(open);
                    }
                }
                Message::Worked(run, result) => {
                    let job = self.working.take().map_or(Job::Sort, |working| working.job);
                    self.runs = work::history(&self.folders.data);
                    self.ended = Some(Ended { job, run, result });
                    self.items = Arc::default();
                    self.plan = Plan::default();
                    self.read = false;
                }
                Message::Picked {
                    target: false,
                    folder: Some(folder),
                } => self.open(folder),
                Message::Picked {
                    target: true,
                    folder: Some(folder),
                } => {
                    self.problem = scan::refuse(&folder);
                    if self.problem.is_none() {
                        self.target =
                            Some(folder).filter(|folder| Some(folder) != self.root.as_ref());
                        self.wanted += 1;
                    }
                }
                Message::Picked { .. } | Message::Read(..) | Message::LookedUp(..) => {}
            }
        }
    }

    /// Asks the services that are switched on.
    fn look_up(&mut self) {
        let online = self.settings.online.clone();
        if !(online.music || online.series || online.films)
            || !self.read
            || self.looking_up.is_some()
        {
            return;
        }
        let looking = Arc::new(LookUp::default());
        self.looking_up = Some(looking.clone());
        self.notes.clear();
        let (run, cache, mut items) = (self.run, self.folders.cache.clone(), (*self.items).clone());
        self.spawn(move || {
            let notes = online::look_up(&mut items, &online, &cache, &looking.stop, &looking.count);
            Message::LookedUp(run, items, notes)
        });
    }

    fn target(&self) -> Option<&PathBuf> {
        self.target.as_ref().or(self.root.as_ref())
    }

    /// Makes the plan again when something changed. One at a time.
    fn replan(&mut self) {
        if self.planned == self.wanted || !self.read {
            return;
        }
        if let Some((plan, stop)) = &self.planning {
            // Only a plan that nobody wants any more is given up.
            if *plan != self.wanted {
                stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        let Some(target) = self.target().cloned() else {
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        self.planning = Some((self.wanted, stop.clone()));
        let (wanted, items, settings) = (self.wanted, self.items.clone(), self.settings.clone());
        self.spawn(move || {
            let plan = plan::make(&items, &target, &settings, &stop);
            let tree = Tree::of(&plan, &target);
            Message::Planned(wanted, plan, tree)
        });
    }

    /// Whether the plan on the screen is the one that would be carried out.
    fn ready(&self) -> bool {
        self.read
            && self.planned == self.wanted
            && self.looking_up.is_none()
            && self.working.is_none()
    }

    pub fn sort(&mut self) {
        let (Some(root), Some(target)) = (self.root.clone(), self.target().cloned()) else {
            return;
        };
        if !self.ready() || self.plan.moving().next().is_none() {
            return;
        }
        match work::begin(
            &self.plan,
            &self.items,
            &root,
            &target,
            self.settings.keep,
            &self.folders.data,
        ) {
            Ok(run) => self.work(run, Job::Sort),
            Err(problem) => self.problem = Some(problem),
        }
    }

    pub fn work(&mut self, mut run: Run, job: Job) {
        if self.working.is_some() {
            return;
        }
        let lock = match work::lock(&self.folders.data) {
            Ok(lock) => lock,
            Err(problem) => return self.problem = Some(problem),
        };
        self.stop_reading();
        self.problem = None;
        self.ended = None;
        self.page = Page::Sort;
        self.root = Some(run.root.clone());
        let control = Arc::new(Control::default());
        self.working = Some(Working {
            job,
            run: run.clone(),
            control: control.clone(),
            speed: Speed::default(),
        });
        let (history, tidy) = (self.folders.data.clone(), self.settings.tidy);
        self.spawn(move || {
            let result = match job {
                Job::Sort | Job::GoOn => work::go(&mut run, tidy, &history, &control),
                Job::Undo => work::undo(&mut run, &history, &control),
            };
            drop(lock);
            Message::Worked(run, result)
        });
    }

    /// A run that a crash or a power cut ended, unless another window works.
    fn cut_off(&self) -> Option<&Run> {
        if self.working.is_some() {
            return None;
        }
        self.runs
            .iter()
            .find(|run| matches!(run.state, work::State::Open | work::State::Undoing))
    }

    pub fn pick(&self, target: bool) {
        let mut dialog = rfd::FileDialog::new();
        if let Some(folder) = self
            .target
            .as_ref()
            .filter(|_| target)
            .or(self.root.as_ref())
        {
            dialog = dialog.set_directory(folder);
        }
        // macOS only opens it from the thread of the window.
        if cfg!(target_os = "macos") {
            let _ = self.send.send(Message::Picked {
                target,
                folder: dialog.pick_folder(),
            });
        } else {
            self.spawn(move || Message::Picked {
                target,
                folder: dialog.pick_folder(),
            });
        }
    }

    pub fn same_target(&mut self) {
        self.target = None;
        self.wanted += 1;
    }

    /// How many groups there are of each kind.
    fn kinds(&self) -> BTreeMap<Kind, usize> {
        let mut kinds = BTreeMap::new();
        for item in self.items.iter() {
            *kinds.entry(item.kind()).or_default() += 1;
        }
        kinds
    }

    /// The files that do not move, and why.
    fn staying(&self) -> Vec<(PathBuf, String)> {
        let stays = self
            .plan
            .entries
            .iter()
            .filter(|entry| entry.moves.is_empty())
            .filter_map(|entry| {
                let item = self.items.get(entry.item)?;
                let why = match &entry.state {
                    State::Off => format!("{} are switched off.", item.kind().name()),
                    State::Missing(fact) => format!("Nothing says its {fact}."),
                    State::Same(path) | State::Extra(path) => {
                        format!("The same as {}.", self.short(path))
                    }
                    State::Link(link) => scan::leads_out(link),
                    State::Move | State::Right => return None,
                };
                Some((item.group.main.path.clone(), why))
            });
        let left = self
            .left
            .iter()
            .map(|(path, why)| (path.clone(), why.reason().to_owned()));
        left.chain(stays).collect()
    }

    /// The path from the folder that is sorted.
    fn short(&self, path: &Path) -> String {
        let inside = self
            .root
            .iter()
            .chain(&self.target)
            .find_map(|root| path.strip_prefix(root).ok());
        inside.unwrap_or(path).to_string_lossy().into_owned()
    }

    fn save(&mut self) {
        if self.settings != self.saved {
            let before = std::mem::replace(&mut self.saved, self.settings.clone());
            if let Err(problem) = self.settings.save(&self.folders.config) {
                self.problem = Some(problem);
            }
            if before.deep != self.settings.deep {
                self.reload();
            }
            self.wanted += 1;
        }
    }

    /// Lets the file at hand finish before the window goes.
    fn guard_close(&mut self) {
        let asked = self
            .context
            .input(|input| input.viewport().close_requested());
        if let Some(working) = &self.working {
            if asked {
                self.context
                    .send_viewport_cmd(egui::ViewportCommand::CancelClose);
                working.control.live.stop();
                self.closing = true;
            }
        } else if self.closing {
            self.context.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for Sorter {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll();
        self.guard_close();
        self.render(ui);
        self.save();
        // Not for every letter of a key, but when the person is done.
        if self.read && self.page != Page::Settings && self.asked != self.settings.online {
            self.reload();
        }
        self.replan();
    }
}
