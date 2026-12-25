#![windows_subsystem = "windows"]

mod app;
mod facts;
mod names;
mod online;
mod pattern;
mod place;
mod plan;
mod scan;
mod settings;
mod sound;
mod work;

use std::path::PathBuf;

use eframe::egui;

const PRODUCT: wiz_ui::Product = wiz_ui::Product::SortWiz;
const NAME: &str = "SortWiz";

fn main() {
    let mut arguments = std::env::args_os().skip(1);
    match (arguments.next(), arguments.next()) {
        (None, _) => window(None),
        (Some(word), None) if word == "--version" => {
            println!("sortwiz {}", env!("CARGO_PKG_VERSION"))
        }
        (Some(word), _) if word.to_string_lossy().starts_with('-') => usage(),
        (Some(folder), None) => window(Some(folder.into())),
        _ => usage(),
    }
}

fn usage() {
    eprintln!("Usage: sortwiz [folder | --version]");
    std::process::exit(2);
}

fn window(folder: Option<PathBuf>) {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/sortwiz.png"))
        .unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: wiz_ui::frameless(egui::ViewportBuilder::default())
            .with_app_id("com.batchrouter.SortWiz")
            .with_title(NAME)
            .with_icon(icon)
            .with_resizable(true)
            .with_drag_and_drop(true)
            .with_inner_size([1040.0, 720.0])
            .with_min_inner_size([520.0, 460.0]),
        centered: true,
        persist_window: false,
        ..Default::default()
    };
    let result = eframe::run_native(
        NAME,
        options,
        Box::new(|creation| {
            wiz_ui::configure_product(&creation.egui_ctx, PRODUCT);
            Ok(Box::new(app::Sorter::start(
                creation.egui_ctx.clone(),
                settings::folders(),
                folder,
            )))
        }),
    );
    if let Err(error) = result {
        eprintln!("Could not start {NAME} ({error}).");
        std::process::exit(1);
    }
}
