//! The preview: the folders as they will be, every file with its old and new
//! place, and the files that stay.

use std::sync::Arc;

use eframe::egui::{self, Align, CornerRadius, Layout, Rect, Sense, Ui, UiBuilder, pos2, vec2};
use wiz_ui::{Button, Icon, Notice, icons};

use super::tree::Row;
use super::{Sorter, Tab, parts};
use crate::plan::State;

const ROW: f32 = 28.0;
const TALL: f32 = 46.0;
const STEP: f32 = 18.0;

impl Sorter {
    pub(super) fn preview(&mut self, ui: &mut Ui) {
        self.cut_off_note(ui);
        self.warnings(ui);
        let staying = self.staying();
        ui.horizontal(|ui| {
            let mut tab = |ui: &mut Ui, tab, icon, label: &str| {
                if ui.add(Button::tab(self.tab == tab, icon, label)).clicked() {
                    self.tab = tab;
                }
            };
            tab(ui, Tab::Folders, Icon::Folder, "New folders");
            tab(ui, Tab::Files, Icon::List, "Every file");
            if !staying.is_empty() {
                tab(
                    ui,
                    Tab::Staying,
                    Icon::Info,
                    &format!("Staying ({})", staying.len()),
                );
            }
        });
        ui.add_space(4.0);
        if self.tab == Tab::Staying && staying.is_empty() {
            self.tab = Tab::Folders;
        }
        match self.tab {
            Tab::Staying => self.staying_list(ui, &staying),
            _ if self.tree.count() == 0 => self.nothing(ui),
            Tab::Folders => self.folder_list(ui),
            Tab::Files => self.file_list(ui),
        }
    }

    /// They scroll, so that a low window keeps the tabs below them.
    fn warnings(&self, ui: &mut Ui) {
        let found = self.plan.problems.iter().chain(&self.notes);
        let mut texts = self
            .caution
            .into_iter()
            .chain(found.map(String::as_str))
            .peekable();
        if texts.peek().is_none() {
            return;
        }
        let room = (ui.available_height() * 0.4).max(wiz_ui::CONTROL_HEIGHT);
        egui::ScrollArea::vertical()
            .id_salt("warnings")
            .max_height(room)
            .min_scrolled_height(room)
            .show(ui, |ui| {
                for text in texts {
                    Notice::warning(text).show(ui);
                }
            });
    }

    fn nothing(&self, ui: &mut Ui) {
        if self.planned != self.wanted {
            return;
        }
        let text = if self.items.is_empty() {
            "There is nothing to sort here."
        } else {
            "Nothing has to move. Pick other folders on the left to sort it another way."
        };
        parts::centered(ui, 320.0, 0.3, |ui| {
            ui.add(egui::Label::new(parts::muted(ui, text)).wrap());
        });
    }

    fn folder_list(&mut self, ui: &mut Ui) {
        let mut turned = None;
        let count = self.tree.rows.len();
        list(ui, "folders", ROW, count, |ui, at, rect| {
            match &self.tree.rows[at] {
                Row::Folder {
                    depth,
                    path,
                    name,
                    count,
                    open,
                } => {
                    let response = ui.interact(rect, ui.id().with(path), Sense::click());
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::CollapsingHeader,
                            true,
                            *open,
                            name,
                        )
                    });
                    let palette = wiz_ui::palette(ui.ctx());
                    if response.hovered() || response.has_focus() {
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(6), palette.hover);
                    }
                    let mut line = line(ui, rect, *depth);
                    let chevron = if *open {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    };
                    icons::show(&mut line, chevron, 14.0, palette.muted);
                    icons::show(&mut line, Icon::Folder, 16.0, palette.accent);
                    line.label(parts::strong(&line, name));
                    line.label(parts::muted(&line, count.to_string()));
                    if response.clicked() {
                        turned = Some((path.clone(), *open));
                    }
                }
                Row::File {
                    depth,
                    name,
                    entry,
                    at,
                } => {
                    let (old, why) = self.tell(*entry, *at);
                    let mut line = line(ui, rect, *depth);
                    let palette = wiz_ui::palette(line.ctx());
                    line.add_space(18.0);
                    let kind = self.kind_of(*entry);
                    icons::show(&mut line, kind, 14.0, palette.muted);
                    if let Some(why) = why {
                        icons::show(&mut line, Icon::Warning, 13.0, palette.accent)
                            .on_hover_text(&*why);
                    }
                    let renamed = crate::scan::name(std::path::Path::new(&old)) != *name;
                    line.label(name.as_str());
                    if renamed {
                        let text = format!("was {}", crate::scan::name(std::path::Path::new(&old)));
                        parts::one_line(&mut line, parts::muted(ui, text)).on_hover_text(old);
                    }
                }
            }
        });
        if let Some((path, was_open)) = turned {
            let open = self.open.get_or_insert_default();
            if was_open {
                open.remove(&path)
            } else {
                open.insert(path)
            };
            self.tree.show(open);
        }
    }

    fn file_list(&mut self, ui: &mut Ui) {
        let moves: Vec<(usize, usize)> = self
            .plan
            .entries
            .iter()
            .enumerate()
            .flat_map(|(entry, step)| (0..step.moves.len()).map(move |at| (entry, at)))
            .collect();
        list(ui, "files", TALL, moves.len(), |ui, row, rect| {
            let (entry, at) = moves[row];
            let to = self.short(&self.plan.entries[entry].moves[at].1);
            let (old, why) = self.tell(entry, at);
            let palette = wiz_ui::palette(ui.ctx());
            let icon =
                Rect::from_center_size(pos2(rect.left() + 14.0, rect.center().y), vec2(18.0, 18.0));
            icons::paint(
                ui.painter(),
                icon,
                self.kind_of(entry),
                palette.accent,
                palette.accent,
            );
            let area = Rect::from_min_max(rect.min + vec2(34.0, 4.0), rect.max);
            let mut lines = ui.new_child(
                UiBuilder::new()
                    .max_rect(area)
                    .layout(Layout::top_down(Align::Min)),
            );
            lines.spacing_mut().item_spacing.y = 1.0;
            parts::one_line(&mut lines, egui::RichText::new(to));
            let below = match why {
                Some(why) => format!("{old} · {why}"),
                None => old,
            };
            parts::one_line(&mut lines, parts::muted(ui, below).small());
        });
    }

    fn staying_list(&self, ui: &mut Ui, staying: &[(std::path::PathBuf, String)]) {
        list(ui, "staying", TALL, staying.len(), |ui, at, rect| {
            let (path, why) = &staying[at];
            let area = Rect::from_min_max(rect.min + vec2(8.0, 4.0), rect.max);
            let mut lines = ui.new_child(
                UiBuilder::new()
                    .max_rect(area)
                    .layout(Layout::top_down(Align::Min)),
            );
            lines.spacing_mut().item_spacing.y = 1.0;
            parts::one_line(&mut lines, egui::RichText::new(self.short(path)));
            parts::one_line(&mut lines, parts::muted(ui, why.as_str()).small());
        });
    }

    fn kind_of(&self, entry: usize) -> Icon {
        let item = self
            .plan
            .entries
            .get(entry)
            .and_then(|entry| self.items.get(entry.item));
        item.map_or(Icon::File, |item| item.kind().icon())
    }

    /// The old place, and what to know about this move.
    fn tell(&self, entry: usize, at: usize) -> (String, Option<Arc<str>>) {
        let entry = &self.plan.entries[entry];
        let why = match &entry.state {
            State::Extra(original) => Some(format!("The same as {}", self.short(original)).into()),
            _ => entry.unsure.map(Arc::from),
        };
        (self.short(&entry.moves[at].0), why)
    }
}

/// Only draws the rows that can be seen, so a hundred thousand are no problem.
fn list(
    ui: &mut Ui,
    id: &str,
    height: f32,
    count: usize,
    mut row: impl FnMut(&mut Ui, usize, Rect),
) {
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .show_rows(ui, height, count, |ui, rows| {
            for at in rows {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                row(ui, at, rect);
            }
        });
}

fn line(ui: &mut Ui, rect: Rect, depth: usize) -> Ui {
    let area = Rect::from_min_max(rect.min + vec2(6.0 + depth as f32 * STEP, 0.0), rect.max);
    let mut line = ui.new_child(
        UiBuilder::new()
            .max_rect(area)
            .layout(Layout::left_to_right(Align::Center)),
    );
    line.spacing_mut().item_spacing.x = 6.0;
    // Text on a row must not take the click from it.
    line.style_mut().interaction.selectable_labels = false;
    line
}
