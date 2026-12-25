//! Above the preview: from where to where. Below it: what will happen.

use std::sync::atomic::Ordering;

use eframe::egui::{Align, Layout, Ui};
use wiz_ui::{Button, Icon};

use super::{Sorter, parts};
use crate::plan::State;
use crate::scan;

impl Sorter {
    pub(super) fn places(&mut self, ui: &mut Ui) {
        let Some(root) = self.root.clone() else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            let from = ui.add(Button::secondary(Icon::Folder, &short_name(&root)));
            if from
                .on_hover_text(format!("{}\nChoose another folder", root.display()))
                .clicked()
            {
                self.pick(false);
            }
            let ways = ["Move files", "Copy files"];
            let now = usize::from(self.settings.keep);
            if let Some(way) = parts::choose(ui, Icon::Forward, ways[now], &ways) {
                self.settings.keep = way == 1;
            }
            let target = self.target.clone();
            let name = target
                .as_deref()
                .map_or("into the same folder".to_owned(), |t| {
                    format!("into {}", short_name(t))
                });
            let (button, _) = wiz_ui::button::menu(ui, Button::quiet(Icon::Folder, &name), |ui| {
                if ui
                    .add(Button::tab(
                        target.is_none(),
                        Icon::Folder,
                        "The same folder",
                    ))
                    .clicked()
                {
                    self.same_target();
                    ui.close();
                }
                if ui
                    .add(Button::tab(target.is_some(), Icon::Open, "Another folder"))
                    .clicked()
                {
                    self.pick(true);
                    ui.close();
                }
            });
            if let Some(target) = &target {
                button.on_hover_text(target.display().to_string());
            }
            if ui
                .add(Button::icon(Icon::Refresh, "Read the folder again (F5)"))
                .clicked()
            {
                self.reload();
            }
        });
    }

    pub(super) fn bottom(&mut self, ui: &mut Ui) {
        let moving = self.tree.count();
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let ready = self.ready() && moving > 0;
            let label = if moving > 0 {
                format!(
                    "{} {}",
                    if self.settings.keep { "Copy" } else { "Sort" },
                    parts::files(moving)
                )
            } else {
                "Sort".to_owned()
            };
            if ui
                .add_enabled(ready, Button::primary(Icon::Check, &label))
                .clicked()
            {
                self.sort();
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let text = self.summary(moving);
                parts::one_line(ui, parts::muted(ui, text));
            });
        });
        if self.looking_up.is_some() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    fn summary(&self, moving: usize) -> String {
        if self.reading.is_some() {
            return String::new();
        }
        if let Some(looking) = &self.looking_up {
            let read = |count: &std::sync::atomic::AtomicU64| count.load(Ordering::Relaxed);
            return format!(
                "Asking online: {} of {}",
                read(&looking.count.0),
                read(&looking.count.1)
            );
        }
        let count = |wanted: fn(&State) -> bool| {
            self.plan
                .entries
                .iter()
                .filter(|entry| wanted(&entry.state))
                .count()
        };
        let mut words = Vec::new();
        let right = count(|state| *state == State::Right);
        if right > 0 {
            words.push(if moving == 0 && right == self.items.len() {
                "Everything is where it should be".to_owned()
            } else {
                format!("{} already in place", parts::files(right))
            });
        }
        let extra = self
            .plan
            .entries
            .iter()
            .filter(|e| matches!(e.state, State::Extra(_)) && !e.moves.is_empty())
            .count();
        if extra > 0 {
            words.push(format!(
                "{} to {}",
                parts::count(extra, "extra copy goes", "extra copies go"),
                scan::DUPLICATES
            ));
        }
        let unsure = self
            .plan
            .entries
            .iter()
            .filter(|entry| entry.unsure.is_some())
            .count();
        if unsure > 0 {
            words.push(format!("{} with an unsure date", parts::files(unsure)));
        }
        if words.is_empty() && self.items.is_empty() && self.read {
            words.push("No files to sort in this folder".into());
        }
        words.join(" · ")
    }
}

/// The name of the folder, or the whole path for a disk.
fn short_name(path: &std::path::Path) -> String {
    let name = scan::name(path);
    let name = if name.is_empty() {
        path.display().to_string()
    } else {
        name
    };
    if name.chars().count() > 32 {
        return name.chars().take(31).chain(['…']).collect();
    }
    name
}

/// Opens a folder in the file manager of the system.
pub fn show_folder(folder: &std::path::Path) {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Ok(mut child) = std::process::Command::new(program).arg(folder).spawn() {
        // Nobody else waits for it to end.
        std::thread::spawn(move || child.wait());
    }
}
