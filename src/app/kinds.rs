//! What to do with each kind of file, and the person's own rules.

use eframe::egui::{self, Align, Layout, Ui};
use wiz_ui::{Button, Icon, icons};

use super::{Sorter, parts};
use crate::facts::FACTS;
use crate::scan::Kind;
use crate::settings::{self, Rule};

const OWN: &str = "Write my own";

impl Sorter {
    pub(super) fn kinds_list(&mut self, ui: &mut Ui) {
        let kinds = self.kinds();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (kind, count) in kinds {
                    ui.push_id(kind, |ui| self.kind(ui, kind, count));
                    ui.add_space(6.0);
                }
                ui.separator();
                self.rules(ui);
            });
    }

    fn kind(&mut self, ui: &mut Ui, kind: Kind, count: usize) {
        let mut order = self.settings.order(kind);
        let before = order.clone();
        ui.horizontal(|ui| {
            let palette = wiz_ui::palette(ui.ctx());
            icons::show(
                ui,
                kind.icon(),
                18.0,
                if order.on {
                    palette.accent
                } else {
                    palette.muted
                },
            );
            ui.label(parts::strong(ui, kind.name()));
            ui.label(parts::muted(ui, count.to_string()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(44.0, wiz_ui::CONTROL_HEIGHT),
                    egui::Sense::hover(),
                );
                let label = format!("Sort {}", kind.name());
                // The name is on the left already, so only the switch is drawn.
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
                    let wide =
                        egui::Rect::from_min_max(rect.min - egui::vec2(400.0, 0.0), rect.max);
                    wiz_ui::switch_at(ui, wide.intersect(rect), &mut order.on, &label);
                });
            });
        });
        if order.on {
            let written = self.writing.contains(&kind);
            let layouts = settings::layouts(kind);
            let mut now = named(layouts, &order.folders);
            if written {
                now = OWN;
            }
            let mut choices: Vec<&str> = layouts.iter().map(|(name, _)| *name).collect();
            choices.push(OWN);
            let names = settings::names(kind);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(2.0, 0.0);
                if let Some(at) = parts::choose(ui, Icon::Folder, now, &choices) {
                    match layouts.get(at) {
                        Some((_, pattern)) => {
                            order.folders = (*pattern).to_owned();
                            self.writing.remove(&kind);
                        }
                        None => {
                            self.writing.insert(kind);
                        }
                    }
                }
                if !written {
                    let choices: Vec<&str> = names.iter().map(|(name, _)| *name).collect();
                    if let Some(at) =
                        parts::choose(ui, Icon::Edit, named(names, &order.name), &choices)
                    {
                        order.name = names[at].1.to_owned();
                    }
                }
            });
            if written || now == OWN {
                pattern(ui, "Folders", &mut order.folders);
                pattern(ui, "Name of the file", &mut order.name);
            }
        }
        if order != before {
            *self.settings.order_mut(kind) = order;
        }
    }

    fn rules(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(parts::strong(ui, "My own rules"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(Button::icon(Icon::Plus, "Add a rule")).clicked() {
                    self.settings.rules.push(Rule::default());
                }
            });
        });
        if self.settings.rules.is_empty() {
            let text = "Files with certain words can go to a folder of their own.";
            ui.add(egui::Label::new(parts::muted(ui, text)).wrap());
        }
        let mut gone = None;
        for (at, rule) in self.settings.rules.iter_mut().enumerate() {
            ui.push_id(("rule", at), |ui| {
                ui.horizontal(|ui| {
                    ui.label("Has the word");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(Button::icon(Icon::Trash, "Remove this rule"))
                            .clicked()
                        {
                            gone = Some(at);
                        }
                    });
                });
                field(
                    ui,
                    &mut rule.words,
                    "ikea, furniture",
                    "Words, separated by commas",
                );
                pattern(ui, "Goes to", &mut rule.folders);
                ui.add_space(6.0);
            });
        }
        if let Some(at) = gone {
            self.settings.rules.remove(at);
        }
    }
}

fn named<'a>(list: &[(&'a str, &str)], pattern: &str) -> &'a str {
    list.iter()
        .find(|(_, known)| *known == pattern)
        .map_or(OWN, |(name, _)| name)
}

fn field(ui: &mut Ui, text: &mut String, hint: &str, label: &str) -> egui::Response {
    let response = ui.add(
        wiz_ui::text_edit(ui, text)
            .hint_text(hint)
            .desired_width(f32::INFINITY),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, label));
    response
}

/// A pattern to write, with the facts to put in and what is wrong with it.
fn pattern(ui: &mut Ui, label: &str, text: &mut String) {
    ui.push_id(label, |ui| {
        ui.horizontal(|ui| {
            ui.label(parts::muted(ui, label));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                wiz_ui::button::menu(ui, Button::quiet(Icon::Plus, "Fact"), |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(320.0)
                        .show(ui, |ui| {
                            for (fact, example) in FACTS {
                                let button = ui.add(Button::tab(false, Icon::Text, fact));
                                if button.on_hover_text(*example).clicked() {
                                    *text += &format!("{{{fact}}}");
                                    ui.close();
                                }
                            }
                        });
                });
            });
        });
        field(ui, text, "Photos/{year}/{month}", label);
        if !text.trim().is_empty()
            && let Err(problem) = settings::read(text)
        {
            parts::warning(ui, &problem.to_string());
        }
    });
}
