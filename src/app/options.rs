//! Settings: what counts for every folder, and the online services.

use eframe::egui::{self, Ui};
use wiz_ui::settings::{SettingsPage, settings_card, settings_view};
use wiz_ui::{checkbox, radio_value};

use super::{Sorter, parts};
use crate::online::ACOUSTID_APP;
use crate::settings::Copies;

const PAGES: [SettingsPage<'static>; 2] = [
    SettingsPage {
        id: "sorting",
        title: "Sorting",
        keywords: &[
            "copies",
            "duplicates",
            "empty folders",
            "subfolders",
            "places",
        ],
    },
    SettingsPage {
        id: "online",
        title: "Online services",
        keywords: &[
            "music",
            "series",
            "films",
            "acoustid",
            "musicbrainz",
            "tmdb",
            "tvmaze",
            "key",
        ],
    },
];

impl Sorter {
    pub(super) fn options_page(&mut self, ui: &mut Ui) {
        let mut state = self.options.clone();
        settings_view(ui, &mut state, &PAGES, |ui, page| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| match page {
                    "online" => self.online_page(ui),
                    _ => self.sorting_page(ui),
                });
        });
        self.options = state;
    }

    fn sorting_page(&mut self, ui: &mut Ui) {
        let settings = &mut self.settings;
        settings_card(
            ui,
            "Files with the same content",
            Some("Nothing is ever deleted."),
            |ui| {
                radio_value(
                    ui,
                    &mut settings.copies,
                    Copies::Aside,
                    "Put the extra ones in a folder called Duplicates",
                );
                radio_value(
                    ui,
                    &mut settings.copies,
                    Copies::Stay,
                    "Leave the extra ones where they are",
                );
                radio_value(
                    ui,
                    &mut settings.copies,
                    Copies::Sort,
                    "Sort them like all other files",
                );
            },
        );
        settings_card(ui, "Folders", None, |ui| {
            checkbox(
                ui,
                &mut settings.deep,
                "Sort the files in folders inside the folder too",
            );
            checkbox(
                ui,
                &mut settings.tidy,
                "Remove folders that are empty afterwards",
            );
        });
        settings_card(ui, "Places", None, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label("Towns and countries come from");
                ui.hyperlink_to("GeoNames", "https://www.geonames.org");
                ui.label("(CC BY 4.0). Your photos are not sent anywhere.");
            });
        });
    }

    fn online_page(&mut self, ui: &mut Ui) {
        let online = &mut self.settings.online;
        let text = "Only names are sent, or the fingerprint of a song. Your files stay here.";
        ui.add(egui::Label::new(parts::muted(ui, text)).wrap());
        ui.add_space(4.0);
        settings_card(
            ui,
            "Music",
            Some("Finds the album, the artist and the year."),
            |ui| {
                checkbox(ui, &mut online.music, "Look up songs without an album");
                if online.music {
                    ui.add_space(4.0);
                    let text =
                        "Songs without a name can be recognized by their sound with a free key.";
                    ui.add(egui::Label::new(parts::muted(ui, text)).wrap());
                    key(
                        ui,
                        "Your AcoustID key",
                        &mut online.acoustid_user,
                        "https://acoustid.org/api-key",
                    );
                    if ACOUSTID_APP.is_none() {
                        let page = "https://acoustid.org/new-application";
                        key(
                            ui,
                            "AcoustID application key",
                            &mut online.acoustid_app,
                            page,
                        );
                    }
                }
                credit(ui, "MusicBrainz", "https://musicbrainz.org");
            },
        );
        settings_card(
            ui,
            "Series",
            Some("Finds the titles of the episodes."),
            |ui| {
                checkbox(ui, &mut online.series, "Look up series");
                credit(ui, "TVmaze (CC BY-SA)", "https://www.tvmaze.com");
            },
        );
        settings_card(ui, "Films", Some("Finds the right title and year."), |ui| {
            checkbox(ui, &mut online.films, "Look up films");
            if online.films {
                key(
                    ui,
                    "Your TMDB key",
                    &mut online.tmdb,
                    "https://www.themoviedb.org/settings/api",
                );
            }
            let text = "This product uses the TMDB API but is not endorsed or certified by TMDB.";
            ui.add(egui::Label::new(parts::muted(ui, text).small()).wrap());
        });
    }
}

fn key(ui: &mut Ui, label: &str, text: &mut String, page: &str) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.hyperlink_to("Get one", page);
    });
    let field = wiz_ui::text_edit(ui, text)
        .password(true)
        .desired_width(360.0);
    let response = ui.add(field);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, label));
}

fn credit(ui: &mut Ui, name: &str, page: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(parts::muted(ui, "Data from").small());
        ui.hyperlink_to(egui::RichText::new(name).small(), page);
    });
}
