//! The frame of the window: the header, the pages and the keyboard.

use std::sync::atomic::Ordering;

use eframe::egui::{self, Frame, Key, Margin, Modifiers, Ui, vec2};
use wiz_ui::{Button, Header, Icon, icons, motion};

use super::{Job, Page, Sorter, parts};

/// Below this width the choices go above the preview.
const NARROW: f32 = 760.0;

impl Sorter {
    pub fn render(&mut self, ui: &mut Ui) {
        self.keyboard(ui.ctx());
        let palette = wiz_ui::palette(ui.ctx());
        Header::new(crate::PRODUCT)
            .window()
            .title(crate::NAME)
            .show_inside(ui, |bar| {
                bar.trailing(|ui| {
                    for (page, icon, label) in [
                        (Page::Settings, Icon::Settings, "Settings"),
                        (Page::History, Icon::Recent, "History"),
                    ] {
                        if ui
                            .add(Button::tab(self.page == page, icon, label).icon_only())
                            .clicked()
                        {
                            self.page = if self.page == page { Page::Sort } else { page };
                        }
                    }
                });
            });
        let frame = |fill, margin| Frame::new().fill(fill).inner_margin(Margin::same(margin));
        if let Some(problem) = self.problem.clone() {
            egui::Panel::top("sortwiz-problem")
                .frame(frame(palette.bg, 10))
                .show_inside(ui, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(Button::icon(Icon::Close, "Hide this message"))
                            .clicked()
                        {
                            self.problem = None;
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            parts::warning(ui, &problem);
                        });
                    });
                });
        }
        let sorting = self.page == Page::Sort && self.working.is_none() && self.ended.is_none();
        let choosing = sorting && self.root.is_some();
        if choosing {
            egui::Panel::top("sortwiz-places")
                .frame(frame(palette.bg, 10))
                .show_inside(ui, |ui| self.places(ui));
            egui::Panel::bottom("sortwiz-go")
                .frame(frame(palette.bg, 12))
                .show_inside(ui, |ui| self.bottom(ui));
            if self.read {
                let wide = ui.available_width() >= NARROW;
                let panel = if wide {
                    egui::Panel::left("sortwiz-kinds").exact_size(312.0)
                } else {
                    egui::Panel::top("sortwiz-kinds-top")
                        .exact_size((ui.available_height() * 0.45).max(120.0))
                };
                panel
                    .resizable(false)
                    .frame(frame(palette.bg, 10))
                    .show_inside(ui, |ui| self.kinds_list(ui));
            }
        }
        let margin = if ui.available_width() < NARROW {
            12
        } else {
            18
        };
        egui::CentralPanel::default()
            .frame(frame(palette.panel, margin))
            .show_inside(ui, |ui| {
                let key = (
                    self.page,
                    self.working.is_some(),
                    self.ended.is_some(),
                    self.root.is_some(),
                );
                let progress = motion::enter(ui.ctx(), "sortwiz-page", key);
                motion::show(ui, progress, vec2(0.0, 6.0), |ui| match self.page {
                    Page::History => self.history_page(ui),
                    Page::Settings => self.options_page(ui),
                    Page::Sort if self.working.is_some() => self.working_page(ui),
                    Page::Sort if self.ended.is_some() => self.ended_page(ui),
                    Page::Sort if self.root.is_none() => self.empty_page(ui),
                    Page::Sort if self.reading.is_some() => self.reading_page(ui),
                    Page::Sort => self.preview(ui),
                });
            });
        self.drop_hint(ui);
    }

    fn keyboard(&mut self, context: &egui::Context) {
        let dropped = context.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .find_map(|file| file.path.clone())
        });
        if let Some(path) = dropped {
            self.open(path);
        }
        let pressed = |modifiers, key| context.input_mut(|input| input.consume_key(modifiers, key));
        if pressed(Modifiers::COMMAND, Key::O) && self.working.is_none() {
            self.pick(false);
        }
        if pressed(Modifiers::NONE, Key::F5) {
            self.reload();
        }
        if !context.text_edit_focused()
            && !egui::Popup::is_any_open(context)
            && pressed(Modifiers::NONE, Key::Escape)
        {
            self.page = Page::Sort;
        }
    }

    fn drop_hint(&self, ui: &Ui) {
        let over = ui.ctx().input(|input| !input.raw.hovered_files.is_empty());
        if over && self.working.is_none() {
            let palette = wiz_ui::palette(ui.ctx());
            let area = ui.ctx().content_rect().shrink(10.0);
            let painter = ui.ctx().layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                "sortwiz-drop".into(),
            ));
            painter.rect(
                area,
                10,
                palette.bg.gamma_multiply(0.85),
                (2.0, palette.accent),
                egui::StrokeKind::Inside,
            );
            painter.text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                "Drop the folder to sort it",
                wiz_ui::fonts::font(ui.ctx(), 20.0, 600.0),
                palette.text,
            );
        }
    }

    fn empty_page(&mut self, ui: &mut Ui) {
        self.cut_off_note(ui);
        parts::centered(ui, 420.0, 0.2, |ui| {
            let palette = wiz_ui::palette(ui.ctx());
            icons::show(ui, Icon::Folder, 44.0, palette.accent);
            ui.add_space(12.0);
            parts::heading(ui, "Which folder needs sorting?");
            ui.add_space(4.0);
            let text =
                "Drop it here or choose it. You see where every file goes before anything moves.";
            ui.add(egui::Label::new(parts::muted(ui, text)).wrap());
            ui.add_space(16.0);
            if ui
                .add(Button::primary(Icon::Folder, "Choose a folder"))
                .clicked()
            {
                self.pick(false);
            }
        });
    }

    fn reading_page(&mut self, ui: &mut Ui) {
        let Some(reading) = self.reading.clone() else {
            return;
        };
        let count = |count: &std::sync::atomic::AtomicU64| count.load(Ordering::Relaxed) as usize;
        let (found, read) = (count(&reading.found), count(&reading.read));
        parts::centered(ui, 340.0, 0.3, |ui| {
            parts::heading(ui, "Looking at your files");
            ui.add_space(4.0);
            let text = if read == 0 {
                format!("{} found", parts::files(found))
            } else {
                format!(
                    "{} of {} read",
                    parts::files(read),
                    parts::count(found, "file", "files")
                )
            };
            ui.label(parts::muted(ui, text));
            ui.add_space(12.0);
            wiz_ui::activity_bar(ui);
            ui.add_space(16.0);
            if ui.add(Button::secondary(Icon::Close, "Cancel")).clicked() {
                self.stop_reading();
                self.run += 1;
                self.root = None;
            }
        });
    }

    /// Offers to finish what a crash or a power cut stopped.
    pub(super) fn cut_off_note(&mut self, ui: &mut Ui) {
        let Some(run) = self.cut_off().cloned() else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            let accent = wiz_ui::palette(ui.ctx()).accent;
            icons::show(ui, Icon::Warning, 14.0, accent);
            ui.label(format!(
                "Sorting {} was cut off.",
                crate::scan::name(&run.root)
            ));
            if run.state == crate::work::State::Open
                && ui.add(Button::quiet(Icon::Play, "Go on")).clicked()
            {
                self.work(run.clone(), Job::GoOn);
            }
            if ui
                .add(Button::quiet(Icon::Back, "Put the files back"))
                .clicked()
            {
                self.work(run, Job::Undo);
            }
        });
    }
}
