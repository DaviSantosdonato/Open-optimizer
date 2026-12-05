pub mod apps;
pub mod cleanup;
pub mod dashboard;
pub mod debloat;
pub mod drivers;
pub mod games;
pub mod hardware;
pub mod inputlag;
pub mod memory;
pub mod network;
pub mod personalize;
pub mod processes;
pub mod settings;
pub mod tweaks;
pub mod updates;

use eframe::egui;

use crate::app::App;

/// Collect finished background work for every page.
pub fn poll_all(app: &mut App, ctx: &egui::Context) {
    dashboard::poll(app, ctx);
    memory::poll(app, ctx);
    cleanup::poll(app, ctx);
    network::poll(app, ctx);
    apps::poll(app, ctx);
    games::poll(app, ctx);
    drivers::poll(app, ctx);
    hardware::poll(app, ctx);
    debloat::poll(app, ctx);
    updates::poll(app, ctx);
    settings::poll(app, ctx);
}
