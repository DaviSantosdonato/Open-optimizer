//! Input Lag: the path a click takes until it becomes an image, stage by stage.

use eframe::egui::{self, RichText};

use crate::app::{bold, App, TweakAction};
use crate::catalog::INPUT_LAG_STAGES;
use crate::engine::TState;
use crate::pages::tweaks;
use crate::ui;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    ui::page_header(ui, &p, "Input Lag", "O caminho que o seu clique percorre até virar imagem na tela, e o que dá para encurtar em cada etapa dele.");
    let all: Vec<&str> = INPUT_LAG_STAGES.iter().flat_map(|s| s.2.iter().copied()).collect();
    let applied = all.iter().filter(|i| app.is_applied(i)).count();
    let total = all.iter().filter(|i| app.is_supported(i)).count();
    let pending: Vec<String> = all.iter().filter(|i| matches!(app.statuses.get(**i), Some(TState::NotApplied))).map(|s| s.to_string()).collect();
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui::section_label(ui, &p, "Ajustes ativos");
                let status = if applied == 0 { "Nada otimizado" } else if applied >= total { "Cadeia otimizada" } else { "Parcialmente otimizado" };
                ui.label(RichText::new(status).size(22.0).family(bold()));
                ui::faint(ui, &p, "Guarda um backup de cada valor e deixa toda mudança reversível no Histórico.");
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let all_done = pending.is_empty();
                if ui::pill_btn(ui, &p, if all_done { "Tudo aplicado" } else { "Aplicar tudo" }, !all_done && !app.tweak_busy()).clicked() {
                    let ctx = ui.ctx().clone();
                    app.start_tweaks(&ctx, pending.clone(), TweakAction::Apply);
                }
                if ui::ghost_btn(ui, &p, "Atualizar", true).clicked() {
                    app.refresh_statuses();
                }
                ui::stat_tile(ui, &p, "aplicados", &format!("{applied}/{total}"), p.success_ink);
            });
        });
        ui.add_space(8.0);
        // chain
        ui.horizontal(|ui| {
            for (i, (name, _, ids)) in INPUT_LAG_STAGES.iter().enumerate() {
                let a = ids.iter().filter(|x| app.is_applied(x)).count();
                let n = ids.len();
                let (fg, bg) = if a == n { (p.success_ink, p.success_subtle) } else if a > 0 { (p.warning_ink, p.warning_subtle) } else { (p.text2, p.bg2) };
                ui::pill(ui, &format!("{}. {name}  {a}/{n}", i + 1), fg, bg);
                if i + 1 < INPUT_LAG_STAGES.len() {
                    ui.label(RichText::new("→").color(p.text3));
                }
            }
        });
    });
    ui.add_space(12.0);
    for (i, (name, hint, ids)) in INPUT_LAG_STAGES.iter().enumerate() {
        tweaks::group_card(app, ui, &format!("{}. {name}", i + 1), hint, ids);
        ui.add_space(10.0);
    }
}
