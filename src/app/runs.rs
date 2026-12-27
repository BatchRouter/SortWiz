//! While files move, what came out of it, and all runs before.

use chrono::{DateTime, Local};
use eframe::egui::{self, Align, Layout, Ui};
use wiz_ui::transfer::{self, Transfer};
use wiz_ui::{Button, Empty, Icon, icons};

use super::{Ended, Job, Sorter, bar, parts};
use crate::scan;
use crate::work::{Run, State};

impl Sorter {
    pub(super) fn working_page(&mut self, ui: &mut Ui) {
        let Some(working) = &mut self.working else {
            return;
        };
        let (live, amount) = (&working.control.live, working.control.amount());
        let now = ui.input(|input| input.time);
        working.speed.record(now, amount, live.is_paused());
        let name = scan::name(&working.run.root);
        let title = match working.job {
            Job::Undo => "Putting the files back".to_owned(),
            _ if working.run.keep => format!("Copying {}", parts::files(working.run.files)),
            _ => format!("Sorting {}", parts::files(working.run.files)),
        };
        let places = if working.run.root == working.run.target {
            format!("In {name}")
        } else {
            format!("From {name} to {}", scan::name(&working.run.target))
        };
        let state = if live.is_stopped() {
            transfer::State::Stopping
        } else if live.is_paused() {
            transfer::State::Paused
        } else {
            transfer::State::Running
        };
        let current = live.current().display().to_string();
        let view = Transfer {
            title: &title,
            places: &places,
            current: &current,
            amount,
            speed: &working.speed,
            state,
            can_pause: true,
        };
        let details = &mut self.details;
        parts::centered(ui, 520.0, 0.12, |ui| match view.show(ui, details) {
            Some(transfer::Action::Pause) => live.pause(),
            Some(transfer::Action::Resume) => live.resume(),
            Some(transfer::Action::Stop) => live.stop(),
            _ => {}
        });
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
    }

    pub(super) fn ended_page(&mut self, ui: &mut Ui) {
        let Some(ended) = &self.ended else { return };
        let (run, job) = (ended.run.clone(), ended.job);
        let title = title(ended);
        let (text, problems) = match &ended.result {
            Err(problem) => (problem.clone(), Vec::new()),
            Ok(outcome) => {
                let done = parts::files(outcome.done);
                let verb = match job {
                    Job::Undo if run.keep => "copies are removed",
                    Job::Undo => "are where they were before",
                    _ if run.keep => "have a sorted copy",
                    _ => "are in their new folders",
                };
                (format!("{done} {verb}."), outcome.problems.clone())
            }
        };
        let undo = job != Job::Undo && run.state == State::Done;
        let mut again = false;
        let mut back = false;
        parts::centered(
            ui,
            560.0,
            if problems.is_empty() { 0.2 } else { 0.05 },
            |ui| {
                let palette = wiz_ui::palette(ui.ctx());
                let good = problems.is_empty() && ended.result.is_ok();
                icons::show(
                    ui,
                    if good { Icon::Check } else { Icon::Warning },
                    40.0,
                    palette.accent,
                );
                ui.add_space(10.0);
                parts::heading(ui, title);
                ui.add_space(4.0);
                ui.add(egui::Label::new(parts::muted(ui, text)).wrap());
                ui.add_space(16.0);
                parts::buttons(ui, "ended", |ui| {
                    if ui
                        .add(Button::primary(Icon::Open, "Open the folder"))
                        .clicked()
                    {
                        bar::show_folder(&run.target);
                    }
                    if undo
                        && ui
                            .add(Button::secondary(Icon::Back, "Put everything back"))
                            .clicked()
                    {
                        back = true;
                    }
                    if ui
                        .add(Button::quiet(Icon::Folder, "Sort another folder"))
                        .clicked()
                    {
                        again = true;
                    }
                });
                if !problems.is_empty() {
                    ui.add_space(20.0);
                    let title = parts::count(problems.len(), "file stayed", "files stayed");
                    ui.label(parts::strong(ui, &title));
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                for (path, why) in problems.iter().take(500) {
                                    parts::one_line(ui, egui::RichText::new(self.short(path)));
                                    parts::one_line(ui, parts::muted(ui, why.as_str()).small());
                                }
                            });
                        });
                }
            },
        );
        if back {
            self.work(run, Job::Undo);
        } else if again {
            self.ended = None;
            self.root = None;
            self.target = None;
        }
    }

    pub(super) fn history_page(&mut self, ui: &mut Ui) {
        if self.runs.is_empty() {
            let text = "Folders you sort show up here, and you can put them back.";
            Empty::new(Icon::Recent, "History", text).show(ui);
            return;
        }
        parts::heading(ui, "History");
        ui.add_space(4.0);
        let mut chosen: Option<(Run, Job)> = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for run in &self.runs {
                    ui.push_id(run.id, |ui| {
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let free = self.working.is_none();
                                if run.state != State::Undone {
                                    let back = Button::secondary(Icon::Back, "Put back");
                                    if ui.add_enabled(free, back).clicked() {
                                        chosen = Some((run.clone(), Job::Undo));
                                    }
                                }
                                if run.state == State::Open {
                                    let on = Button::secondary(Icon::Play, "Go on");
                                    if ui.add_enabled(free, on).clicked() {
                                        chosen = Some((run.clone(), Job::GoOn));
                                    }
                                }
                                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    parts::one_line(ui, parts::strong(ui, &scan::name(&run.root)))
                                        .on_hover_text(run.root.display().to_string());
                                    parts::one_line(ui, parts::muted(ui, describe(run)));
                                });
                            });
                        });
                        ui.add_space(4.0);
                        ui.separator();
                    });
                }
            });
        if let Some((run, job)) = chosen {
            self.work(run, job);
        }
    }
}

pub(super) fn title(ended: &Ended) -> &'static str {
    let Ok(outcome) = &ended.result else {
        return "It did not work";
    };
    match (ended.job, outcome.problems.is_empty()) {
        _ if outcome.stopped => "Stopped",
        (Job::Undo, true) => "Everything is back",
        (Job::Undo, false) => "Put back, except some",
        (_, true) => "Sorted",
        (_, false) => "Sorted, except some",
    }
}

fn describe(run: &Run) -> String {
    let when = DateTime::from_timestamp(run.id as i64, 0)
        .map(|time| {
            time.with_timezone(&Local)
                .format("%-d %B %Y, %H:%M")
                .to_string()
        })
        .unwrap_or_default();
    let what = if run.keep { "copied" } else { "sorted" };
    let state = match run.state {
        State::Open => " · cut off",
        State::Undoing | State::Partly => " · only partly put back",
        State::Undone => " · put back",
        State::Done => "",
    };
    format!("{when} · {} {what}{state}", parts::files(run.files))
}
