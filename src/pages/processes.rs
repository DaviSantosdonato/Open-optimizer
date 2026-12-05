//! Processos: what runs now (grouped, with CPU and memory), what is worth closing, and what
//! starts with Windows.

use eframe::egui::{self, RichText};

use crate::app::{bold, App, ConfirmKind, Modal};
use crate::pages::memory::{grouped, is_protected};
use crate::ui;
use crate::win;

#[derive(Default)]
pub struct State {
    pub search: String,
    pub show_all: bool,
    pub filter: usize,
}

pub fn kill(app: &mut App, ctx: &egui::Context, pids: &[u32], name: &str) {
    let ok = pids.iter().filter(|p| win::kill(**p)).count();
    app.live.refresh_procs_now();
    if ok > 0 {
        app.toast(ctx, format!("{name} foi encerrado."), true);
    } else {
        app.toast(ctx, format!("Não foi possível encerrar {name}. Ele pode exigir administrador."), false);
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    ui::page_header(ui, &p, "Processos", "O que roda e inicia sozinho no seu PC, quanto cada item pesa e o que dá para desligar.");
    let groups = grouped(app);
    let recommended: Vec<&(String, Vec<u32>, u64, f32, String)> = groups
        .iter()
        .filter(|g| !is_protected(&g.0))
        .filter(|g| g.2 > 500 * 1024 * 1024 || g.3 > 15.0)
        .filter(|g| !g.4.to_lowercase().contains(r"\windows\"))
        .collect();
    let rec_mem: u64 = recommended.iter().map(|g| g.2).sum();

    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::stat_tile(ui, &p, "Apps medidos", &groups.len().to_string(), p.text);
            ui::stat_tile(ui, &p, "Vale fechar", &recommended.len().to_string(), if recommended.is_empty() { p.success_ink } else { p.warning_ink });
            ui::stat_tile(ui, &p, "Memória a liberar", &ui::fmt_bytes(rec_mem), p.primary_ink);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui::primary_btn(ui, &p, &format!("Fechar recomendados ({})", recommended.len()), !recommended.is_empty()).clicked() {
                    let pids: Vec<u32> = recommended.iter().flat_map(|g| g.1.clone()).collect();
                    let names: Vec<String> = recommended.iter().map(|g| g.0.clone()).collect();
                    app.modal = Some(Modal::Confirm {
                        title: format!("Fechar {} apps recomendados?", names.len()),
                        body: format!("{}\n\nDá para abrir de novo quando quiser. Salve antes o que estiver aberto neles.", names.join(", ")),
                        action: "Fechar agora".into(),
                        kind: ConfirmKind::KillProcess(pids, names.join(", ")),
                    });
                }
            });
        });
        ui.add_space(4.0);
        ui::faint(
            ui,
            &p,
            if recommended.is_empty() { "Nada pesando agora. Seu PC está leve." } else { "Estes apps estão pesando agora e dá para abrir de novo quando quiser." },
        );
    });
    ui.add_space(12.0);

    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::title(ui, &p, "Aplicativos em execução");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui::search_box(ui, &p, &mut app.procs.search, "Buscar por nome, caminho ou PID", 220.0);
                ui::chips(ui, &p, &mut app.procs.filter, &["Todos", "Apps", "Sistema"]);
            });
        });
        ui::faint(ui, &p, "CPU é a média entre as leituras; memória é o conjunto de trabalho de todos os processos do app.");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_sized([260.0, 16.0], egui::Label::new(RichText::new("Aplicativo").size(12.0).color(p.text3)));
            ui.add_sized([70.0, 16.0], egui::Label::new(RichText::new("CPU").size(12.0).color(p.text3)));
            ui.add_sized([90.0, 16.0], egui::Label::new(RichText::new("Memória").size(12.0).color(p.text3)));
            ui.label(RichText::new("Caminho").size(12.0).color(p.text3));
        });
        let q = app.procs.search.to_lowercase();
        let filtered: Vec<_> = groups
            .iter()
            .filter(|g| q.is_empty() || g.0.to_lowercase().contains(&q) || g.4.to_lowercase().contains(&q) || g.1.iter().any(|p| p.to_string() == q))
            .filter(|g| match app.procs.filter {
                1 => !is_protected(&g.0),
                2 => is_protected(&g.0),
                _ => true,
            })
            .collect();
        let limit = if app.procs.show_all { filtered.len() } else { 25.min(filtered.len()) };
        let mut kill: Option<(Vec<u32>, String)> = None;
        for g in filtered.iter().take(limit) {
            ui.separator();
            ui.horizontal(|ui| {
                ui.add_sized([260.0, 20.0], egui::Label::new(RichText::new(format!("{}  ({})", g.0, g.1.len())).family(bold())).truncate());
                let cpu_col = if g.3 > 25.0 { p.danger_ink } else if g.3 > 8.0 { p.warning_ink } else { p.text };
                ui.add_sized([70.0, 20.0], egui::Label::new(RichText::new(format!("{:.1}%", g.3)).color(cpu_col)));
                let mem_col = if g.2 > 1024 * 1024 * 1024 { p.danger_ink } else if g.2 > 400 * 1024 * 1024 { p.warning_ink } else { p.text };
                ui.add_sized([90.0, 20.0], egui::Label::new(RichText::new(ui::fmt_bytes(g.2)).color(mem_col)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if is_protected(&g.0) {
                        ui::pill(ui, "Protegido", p.text3, p.bg2);
                    } else if ui.small_button(format!("Encerrar todos ({})", g.1.len())).clicked() {
                        kill = Some((g.1.clone(), g.0.clone()));
                    }
                    if !g.4.is_empty() && ui.small_button("📂").on_hover_text("Mostrar no Explorador").clicked() {
                        win::open_path(&format!("/select,{}", g.4));
                    }
                    ui.add(egui::Label::new(RichText::new(&g.4).size(12.0).color(p.text3)).truncate());
                });
            });
        }
        if filtered.is_empty() {
            ui::muted(ui, &p, "Nenhum aplicativo encontrado.");
        }
        if filtered.len() > 25 {
            let label = if app.procs.show_all { "Mostrar menos".to_string() } else { format!("Mostrar todos ({})", filtered.len()) };
            if ui.button(label).clicked() {
                app.procs.show_all = !app.procs.show_all;
            }
        }
        if let Some((pids, name)) = kill {
            app.modal = Some(Modal::Confirm {
                title: format!("Encerrar {name}?"),
                body: format!("Isso fecha imediatamente todos os processos de {name}. Qualquer trabalho não salvo será perdido."),
                action: "Encerrar processo".into(),
                kind: ConfirmKind::KillProcess(pids, name),
            });
        }
    });
    ui.add_space(12.0);
    crate::pages::apps::startup_card(app, ui);
    let _ = bold;
}
