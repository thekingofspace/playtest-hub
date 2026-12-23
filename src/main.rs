#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use playtest_hub::app::{HubApp, StartError};
use playtest_hub::config::{APP_NAME, APP_SLUG};
use playtest_hub::net;
use playtest_hub::store::{Folders, Store};

fn main() -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
        .expect("the bundled icon is a PNG");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id(APP_SLUG)
            .with_icon(icon)
            .with_inner_size([920.0, 640.0])
            .with_min_inner_size([680.0, 360.0]),
        ..Default::default()
    };
    eframe::run_native(
        APP_NAME,
        options,
        Box::new(|creation| {
            Ok(match Folders::for_user().and_then(Store::open) {
                Ok(store) => Box::new(HubApp::new(
                    &creation.egui_ctx,
                    store,
                    net::from_environment(),
                )),
                Err(error) => Box::new(StartError(format!("{error:#}"))),
            })
        }),
    )
}
