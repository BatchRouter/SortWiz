use super::*;
use eframe::egui::{RawInput, pos2, vec2};
use std::fs;
use std::time::{Duration, Instant};

struct Window {
    context: egui::Context,
    sorter: Sorter,
    folder: tempfile::TempDir,
    _own: tempfile::TempDir,
}

fn window(files: &[&str]) -> Window {
    let folder = tempfile::tempdir().unwrap();
    for file in files {
        let path = folder.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, file).unwrap();
    }
    let own = tempfile::tempdir().unwrap();
    let place = |name: &str| own.path().join(name);
    let folders = Folders {
        config: place("config"),
        data: place("data"),
        cache: place("cache"),
    };
    let context = egui::Context::default();
    wiz_ui::configure_product_local(&context, crate::PRODUCT);
    let sorter = Sorter::start(context.clone(), folders, Some(folder.path().to_owned()));
    Window {
        context,
        sorter,
        folder,
        _own: own,
    }
}

impl Window {
    fn frame(&mut self, width: f32) {
        let input = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                pos2(0.0, 0.0),
                vec2(width, 600.0),
            )),
            ..Default::default()
        };
        self.sorter.poll();
        let _ = self.context.run_ui(input, |ui| self.sorter.render(ui));
        self.sorter.save();
        self.sorter.replan();
    }

    /// Draws until it is so.
    fn until(&mut self, what: &str, done: impl Fn(&Sorter) -> bool) {
        let start = Instant::now();
        while !done(&self.sorter) {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "waited too long: {what}"
            );
            self.frame(1000.0);
            std::thread::sleep(Duration::from_millis(5));
        }
        self.frame(1000.0);
        self.frame(540.0);
    }

    fn there(&self, path: &str) -> bool {
        self.folder.path().join(path).is_file()
    }
}

#[test]
fn a_folder_is_sorted_and_put_back() {
    let mut window = window(&[
        "IMG_20240712_153012.jpg",
        "Robyn - Honey.mp3",
        "faktura.pdf",
        "deep/logo.png",
        "x.crdownload",
    ]);
    window.until("the plan", |sorter| sorter.ready());
    assert_eq!(window.sorter.tree.count(), 4);
    assert_eq!(window.sorter.staying().len(), 1);
    // Every tab and page can be drawn with files in it.
    assert!(window.sorter.open.as_ref().unwrap().contains("Photos/2024"));
    window.sorter.writing.insert(Kind::Photo);
    window.sorter.settings.rules.push(Default::default());
    for tab in [Tab::Files, Tab::Staying, Tab::Folders] {
        window.sorter.tab = tab;
        window.frame(1000.0);
        window.frame(540.0);
    }
    for page in [Page::Settings, Page::History, Page::Sort] {
        window.sorter.page = page;
        window.frame(1000.0);
    }
    window.until("the plan again", |sorter| sorter.ready());

    window.sorter.sort();
    assert!(window.sorter.working.is_some());
    window.until("sorting", |sorter| sorter.ended.is_some());
    assert!(window.there("Photos/2024/2024-07-12/IMG_20240712_153012.jpg"));
    assert!(window.there("Music/Robyn/Singles/Honey.mp3"));
    assert!(window.there("Documents/Invoices/faktura.pdf"));
    assert!(window.there("Pictures/logo.png") && window.there("x.crdownload"));
    assert!(!window.folder.path().join("deep").exists());

    let run = window.sorter.runs[0].clone();
    window.sorter.page = Page::History;
    window.frame(1000.0);
    window.sorter.work(run, Job::Undo);
    window.until("putting back", |sorter| sorter.ended.is_some());
    assert!(window.there("Robyn - Honey.mp3") && window.there("deep/logo.png"));
    assert!(!window.folder.path().join("Music").exists());
    assert!(window.sorter.cut_off().is_none());
}

#[test]
fn a_change_makes_a_new_plan_before_anything_can_start() {
    let mut window = window(&["a.zip", "b.ttf"]);
    window.until("the plan", |sorter| sorter.ready());
    window.sorter.settings.order_mut(Kind::Archive).on = false;
    window.sorter.save();
    assert!(!window.sorter.ready());
    window.sorter.sort();
    assert!(window.sorter.working.is_none());
    window.until("the new plan", |sorter| sorter.ready());
    assert_eq!(window.sorter.tree.count(), 1);
    assert_eq!(window.sorter.staying()[0].1, "Archives are switched off.");
}

#[test]
fn system_folders_are_not_opened() {
    let mut window = window(&["a.zip"]);
    window.until("the plan", |sorter| sorter.ready());
    window.sorter.open(PathBuf::from(if cfg!(windows) {
        "C:\\Windows"
    } else {
        "/etc"
    }));
    assert!(window.sorter.problem.is_some());
    assert_eq!(window.sorter.root.as_deref(), Some(window.folder.path()));
    window.frame(1000.0);
}

#[test]
fn a_plan_that_takes_long_is_not_given_up() {
    let mut window = window(&["IMG_20240712_153012.jpg"]);
    window.until("the plan", |sorter| sorter.ready());
    let stop = Arc::new(AtomicBool::new(false));
    window.sorter.wanted += 1;
    window.sorter.planning = Some((window.sorter.wanted, stop.clone()));
    window.frame(1000.0);
    window.frame(1000.0);
    assert!(!stop.load(Ordering::Relaxed));
    // The settings changed, so this plan is not wanted any more.
    window.sorter.wanted += 1;
    window.frame(1000.0);
    assert!(stop.load(Ordering::Relaxed));
}

#[test]
fn a_chosen_project_gets_a_warning() {
    let mut window = window(&["Cargo.toml", "src/main.rs"]);
    window.until("the plan", |sorter| sorter.ready());
    assert!(window.sorter.caution.is_some());
    // It is a warning. The person decides.
    assert_eq!(window.sorter.tree.count(), 2);
}

#[test]
fn an_undo_with_problems_says_so() {
    let mut window = window(&["a.zip", "b.zip"]);
    window.until("the plan", |sorter| sorter.ready());
    window.sorter.sort();
    window.until("sorting", |sorter| sorter.ended.is_some());
    fs::write(window.folder.path().join("Archives/a.zip"), "edited since").unwrap();
    window.sorter.work(window.sorter.runs[0].clone(), Job::Undo);
    window.until("putting back", |sorter| sorter.ended.is_some());
    let ended = window.sorter.ended.as_ref().unwrap();
    assert_eq!(runs::title(ended), "Put back, except some");
    assert_eq!(window.sorter.runs[0].state, work::State::Partly);
    // Nothing was cut off, so nothing asks for it at every start.
    assert!(window.sorter.cut_off().is_none());
}
