//! Debloat: turn off ads, suggestions, telemetry and idle services (all sections unlocked), and
//! remove built-in apps.

use std::collections::HashSet;

use eframe::egui::{self, RichText};

use crate::app::{bold, take, App, ConfirmKind, Job, Modal};
use crate::catalog::{BLOAT_APPS, DEBLOAT_CATEGORIES};
use crate::pages::tweaks;
use crate::ui;
use crate::win;

#[derive(Default)]
pub struct State {
    pub tab: usize,
    pub search: String,
    pub open: HashSet<String>,
    pub found: Vec<(String, String, String)>,
    pub sel: HashSet<String>,
    pub scan: Option<Job<Result<Vec<(String, String, String)>, String>>>,
    pub remove: Option<Job<(usize, Vec<String>)>>,
    pub scanned: bool,
    pub error: Option<String>,
}

pub fn poll(app: &mut App, ctx: &egui::Context) {
    if let Some(r) = take(&mut app.debloat.scan) {
        app.debloat.scanned = true;
        match r {
            Ok(v) => {
                app.debloat.sel = v.iter().map(|x| x.1.clone()).collect();
                app.debloat.found = v;
                app.debloat.error = None;
            }
            Err(e) => app.debloat.error = Some(e),
        }
    }
    if let Some((ok, errs)) = take(&mut app.debloat.remove) {
        let mut lines = vec![format!("{ok} app(s) removido(s).")];
        lines.extend(errs);
        app.modal = Some(Modal::Result { title: "Bloatware".into(), lines });
        start_scan(app, ctx);
    }
}

fn start_scan(app: &mut App, ctx: &egui::Context) {
    app.debloat.scan = Some(Job::spawn(ctx, || {
        let out = win::ps("Get-AppxPackage | ForEach-Object { \"$($_.Name)`t$($_.PackageFullName)\" }")?;
        let mut v = vec![];
        for l in out.lines() {
            let mut it = l.split('\t');
            let (Some(name), Some(full)) = (it.next(), it.next()) else { continue };
            if let Some((label, _)) = BLOAT_APPS.iter().find(|(_, pkg)| name.trim().eq_ignore_ascii_case(pkg)) {
                if !v.iter().any(|(_, n, _): &(String, String, String)| n == name.trim()) {
                    v.push((label.to_string(), name.trim().to_string(), full.trim().to_string()));
                }
            }
        }
        v.sort();
        Ok(v)
    }));
}

pub fn remove(app: &mut App, ctx: &egui::Context, pkgs: Vec<String>) {
    let rp = app.settings.restore_point && app.admin;
    app.debloat.remove = Some(Job::spawn(ctx, move || {
        let mut errs = vec![];
        if rp {
            if let Err(e) = crate::engine::create_restore_point() {
                errs.push(format!("Ponto de restauração não criado: {e}"));
            }
        }
        let mut ok = 0;
        for name in &pkgs {
            let script = format!(
                "Get-AppxPackage -Name '{name}' | Remove-AppxPackage -ErrorAction Stop; \
                 try {{ Get-AppxProvisionedPackage -Online | Where-Object DisplayName -eq '{name}' | Remove-AppxProvisionedPackage -Online -ErrorAction SilentlyContinue | Out-Null }} catch {{}}"
            );
            match win::ps(&script) {
                Ok(_) => ok += 1,
                Err(e) => errs.push(format!("{name}: {e}")),
            }
        }
        (ok, errs)
    }));
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    ui::page_header(ui, &p, "Debloat", "O que o Windows já veio empurrando. Desligue anúncios, sugestões e serviços que você não usa.");
    ui::segmented(ui, &p, &mut app.debloat.tab, &["Recursos", "Bloatware"]);
    ui.add_space(12.0);
    if app.debloat.tab == 0 {
        let cats: Vec<&str> = DEBLOAT_CATEGORIES.iter().map(|c| c.id).collect();
        let (a, n) = app.count_in(&cats);
        let wide = ui.available_width() > 900.0;
        let actions = |ui: &mut egui::Ui, app: &mut App| {
            let pending = app.pending_in(&cats, true);
            let all = app.pending_in(&cats, false).len();
            if ui::primary_btn(ui, &p, "Aplicar os sem risco", !pending.is_empty() && !app.tweak_busy()).clicked() {
                app.modal = Some(Modal::ConfirmApplyAll { skipped: all - pending.len(), ids: pending, title: "Aplicar o Debloat sem risco".into() });
            }
            if ui.small_button("Fechar tudo").clicked() {
                app.debloat.open.clear();
            }
            if ui.small_button("Abrir tudo").clicked() {
                app.debloat.open = cats.iter().map(|c| c.to_string()).collect();
            }
        };
        ui.horizontal(|ui| {
            ui::search_box(ui, &p, &mut app.debloat.search, "Buscar recurso…", 240.0);
            ui::pill(ui, &format!("{a} de {n} aplicados"), p.text2, p.bg2);
            if wide {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| actions(ui, app));
            }
        });
        if !wide {
            // narrow window: the actions go to a row of their own, still on the right
            ui.add_space(8.0);
            let w = ui.available_width();
            ui.allocate_ui_with_layout(egui::vec2(w, 32.0), egui::Layout::right_to_left(egui::Align::Center), |ui| actions(ui, app));
        }
        ui.add_space(10.0);
        let q = app.debloat.search.to_lowercase();
        let mut any = false;
        for c in DEBLOAT_CATEGORIES {
            let ids: Vec<String> = app
                .tweaks
                .iter()
                .filter(|t| t.cat == c.id)
                .filter(|t| q.is_empty() || t.title.to_lowercase().contains(&q) || t.desc.to_lowercase().contains(&q))
                .map(|t| t.id.to_string())
                .collect();
            if ids.is_empty() {
                continue;
            }
            any = true;
            let (a, n) = app.count_in(&[c.id]);
            let open = !q.is_empty() || app.debloat.open.contains(c.id);
            let r = ui.scope(|ui| tweaks::category_block(app, ui, c.name, c.hint, a, n, &ids, open, None)).response;
            if ui.interact(egui::Rect::from_min_size(r.rect.min, egui::vec2(r.rect.width(), 56.0)), ui.scope_id().with(("db", c.id)), egui::Sense::click()).clicked() {
                if !app.debloat.open.remove(c.id) {
                    app.debloat.open.insert(c.id.to_string());
                }
            }
            ui.add_space(8.0);
        }
        if !any {
            ui::muted(ui, &p, &format!("Nenhum recurso encontrado para \u{201c}{}\u{201d}.", app.debloat.search));
        }
        return;
    }
    // bloatware
    if !app.debloat.scanned && app.debloat.scan.is_none() {
        start_scan(app, &ctx);
    }
    ui::card_tinted(ui, p.warning_subtle, p.warning, |ui| {
        ui.label(RichText::new("Sem volta pelo Histórico").family(bold()).color(p.warning_ink));
        ui::muted(ui, &p, "Um app removido só volta pela Microsoft Store. Store, Terminal, Edge e outros pacotes críticos nunca entram na lista. Um ponto de restauração é criado antes de remover.");
    });
    ui.add_space(10.0);
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::title(ui, &p, &format!("{} app(s) encontrado(s)", app.debloat.found.len()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let busy = app.debloat.remove.is_some();
                let n = app.debloat.sel.len();
                if ui::danger_btn(ui, &p, if busy { "Removendo…" } else { "Remover selecionados" }, n > 0 && !busy).clicked() {
                    let pkgs: Vec<String> = app.debloat.sel.iter().cloned().collect();
                    app.modal = Some(Modal::Confirm {
                        title: format!("Remover {n} app(s)?"),
                        body: "Eles serão desinstalados deste PC e retirados da imagem do Windows, para não voltarem em atualizações. O Histórico não desfaz uma remoção.".into(),
                        action: "Remover".into(),
                        kind: ConfirmKind::RemoveBloat(pkgs),
                    });
                }
                if ui.small_button("Desmarcar tudo").clicked() {
                    app.debloat.sel.clear();
                }
                if ui.small_button("Marcar tudo").clicked() {
                    app.debloat.sel = app.debloat.found.iter().map(|x| x.1.clone()).collect();
                }
                if ui.small_button("Analisar").clicked() {
                    start_scan(app, &ctx);
                }
                if app.debloat.scan.is_some() || busy {
                    ui.spinner();
                }
            });
        });
        if let Some(e) = &app.debloat.error {
            ui::faint(ui, &p, e);
        }
        if app.debloat.scanned && app.debloat.found.is_empty() {
            ui::muted(ui, &p, "Nenhum bloatware encontrado. Este Windows já está limpo.");
        }
        for (label, name, _) in app.debloat.found.clone() {
            ui.separator();
            ui.horizontal(|ui| {
                let mut s = app.debloat.sel.contains(&name);
                if ui.checkbox(&mut s, RichText::new(&label).family(bold())).changed() {
                    if s {
                        app.debloat.sel.insert(name.clone());
                    } else {
                        app.debloat.sel.remove(&name);
                    }
                }
                ui::faint(ui, &p, &name);
            });
        }
    });
}
