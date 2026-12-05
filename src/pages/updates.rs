//! Atualizações: the graphics driver, programs with new versions (winget) and driver updates.

use std::collections::HashSet;

use eframe::egui::{self, RichText};

use crate::app::{bold, take, App, ConfirmKind, Job, Modal};
use crate::pages::drivers;
use crate::ui;
use crate::win;

#[derive(Clone)]
pub struct Upgrade {
    pub name: String,
    pub id: String,
    pub version: String,
    pub available: String,
    pub source: String,
}

impl Upgrade {
    pub fn severity(&self) -> usize {
        let a: Vec<&str> = self.version.split('.').collect();
        let b: Vec<&str> = self.available.split('.').collect();
        if a.first() != b.first() {
            0
        } else if a.get(1) != b.get(1) {
            1
        } else {
            2
        }
    }
}

#[derive(Default)]
pub struct State {
    pub tab: usize,
    pub list: Vec<Upgrade>,
    pub sel: HashSet<String>,
    pub job: Option<Job<Result<Vec<Upgrade>, String>>>,
    pub upd_job: Option<Job<Vec<String>>>,
    pub checked: bool,
    pub error: Option<String>,
    pub search: String,
    pub filter: usize,
}

fn parse_winget(out: &str) -> Vec<Upgrade> {
    let lines: Vec<&str> = out.lines().map(|l| l.trim_end_matches('\r')).collect();
    let Some(dash) = lines.iter().position(|l| l.trim_start().starts_with("---")) else { return vec![] };
    if dash == 0 {
        return vec![];
    }
    // the header may carry progress-spinner junk before it; keep the last segment
    let header: Vec<char> = lines[dash - 1].rsplit('\r').next().unwrap_or("").chars().collect();
    let mut starts = vec![];
    for i in 0..header.len() {
        if header[i] != ' ' && (i == 0 || header[i - 1] == ' ') {
            starts.push(i);
        }
    }
    if starts.len() < 4 {
        return vec![];
    }
    let mut out_v = vec![];
    for l in &lines[dash + 1..] {
        let c: Vec<char> = l.chars().collect();
        if c.len() < starts[2] || l.trim().is_empty() {
            continue;
        }
        let col = |k: usize| -> String {
            let a = starts[k].min(c.len());
            let b = starts.get(k + 1).copied().unwrap_or(c.len()).min(c.len());
            c[a..b].iter().collect::<String>().trim().to_string()
        };
        let id = col(1);
        if id.is_empty() || id.contains(' ') {
            continue;
        }
        out_v.push(Upgrade { name: col(0), id, version: col(2), available: col(3), source: if starts.len() > 4 { col(4) } else { String::new() } });
    }
    out_v
}

pub fn poll(app: &mut App, ctx: &egui::Context) {
    if let Some(r) = take(&mut app.upd.job) {
        app.upd.checked = true;
        match r {
            Ok(v) => {
                app.upd.sel = v.iter().filter(|u| !app.settings.ignored_software.contains(&u.id)).map(|u| u.id.clone()).collect();
                app.upd.list = v;
                app.upd.error = None;
            }
            Err(e) => app.upd.error = Some(e),
        }
    }
    if let Some(lines) = take(&mut app.upd.upd_job) {
        app.modal = Some(Modal::Result { title: "Atualizador de software".into(), lines });
        let c = ctx.clone();
        check(app, &c);
    }
}

fn check(app: &mut App, ctx: &egui::Context) {
    app.upd.job = Some(Job::spawn(ctx, || {
        let out = win::cmd("winget.exe", &["upgrade", "--include-unknown", "--accept-source-agreements", "--disable-interactivity"]);
        match out {
            Ok(o) => Ok(parse_winget(&o)),
            Err(e) if e.contains("No installed package") || e.contains("Nenhum") => Ok(parse_winget(&e)),
            Err(e) => {
                let parsed = parse_winget(&e);
                if !parsed.is_empty() {
                    Ok(parsed)
                } else if e.is_empty() || e.contains("não é reconhecido") || e.contains("not recognized") || e.contains("cannot find") {
                    Err("winget não encontrado. Instale o \"Instalador de Aplicativo\" pela Microsoft Store.".into())
                } else {
                    Ok(vec![])
                }
            }
        }
    }));
}

pub fn update(app: &mut App, ctx: &egui::Context, ids: Vec<String>) {
    app.upd.upd_job = Some(Job::spawn(ctx, move || {
        let mut lines = vec![];
        let mut ok = 0;
        for id in &ids {
            match win::cmd(
                "winget.exe",
                &["upgrade", "--id", id, "--exact", "--silent", "--accept-package-agreements", "--accept-source-agreements", "--disable-interactivity"],
            ) {
                Ok(_) => ok += 1,
                Err(e) => lines.push(format!("{id}: {}", e.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("falhou").trim())),
            }
        }
        lines.insert(0, format!("{ok} de {} programa(s) atualizado(s).", ids.len()));
        if ok < ids.len() {
            lines.push(format!("Tente rodar você mesmo: winget upgrade --id {}", ids.first().cloned().unwrap_or_default()));
        }
        lines
    }));
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let subs = [
        "Driver da placa de vídeo, direto do fabricante.",
        "Programas com versão nova disponível, atualizados pelo winget.",
        "Drivers com atualização disponível no Windows Update.",
    ];
    ui::page_header(ui, &p, "Atualizações", subs[app.upd.tab.min(2)]);
    ui::segmented(ui, &p, &mut app.upd.tab, &["GPU", "Programas", "Drivers"]);
    ui.add_space(12.0);
    match app.upd.tab {
        0 => gpu(app, ui),
        1 => software(app, ui),
        _ => drivers::updates_card(app, ui),
    }
}

fn gpu(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let g = app.info.gpu.clone();
    let lower = g.to_lowercase();
    let (vendor, url) = if lower.contains("nvidia") {
        ("NVIDIA", "https://www.nvidia.com/pt-br/drivers/")
    } else if lower.contains("amd") || lower.contains("radeon") {
        ("AMD", "https://www.amd.com/pt/support/download/drivers.html")
    } else if lower.contains("intel") {
        ("Intel", "https://www.intel.com.br/content/www/br/pt/support/detect.html")
    } else {
        ("", "")
    };
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::icon_tile(ui, "🖥", p.primary_ink, p.primary_subtle, 46.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(if g.is_empty() { "Lendo a placa de vídeo…" } else { &g }).size(18.0).family(bold()));
                ui::faint(ui, &p, &format!("Driver instalado: {}", if app.info.gpu_driver.is_empty() { "—" } else { &app.info.gpu_driver }));
                if app.info.vram > 0 {
                    ui::faint(ui, &p, &format!("VRAM informada: {}", ui::fmt_bytes(app.info.vram)));
                }
            });
        });
        ui.add_space(8.0);
        if vendor.is_empty() {
            ui::muted(ui, &p, "Não identificamos uma placa NVIDIA, AMD ou Intel.");
        } else {
            ui::muted(ui, &p, &format!("Baixe o driver mais novo da {vendor} direto do site oficial. O instalador do fabricante confere a assinatura antes de instalar."));
            if ui::primary_btn(ui, &p, &format!("Abrir a página de drivers da {vendor}"), true).clicked() {
                win::open_url(url);
            }
        }
        ui.add_space(6.0);
        ui::faint(ui, &p, "Dica: depois de trocar o driver, limpe o cache de shaders na Limpeza (Revise antes de limpar).");
    });
}

fn software(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    if !app.upd.checked && app.upd.job.is_none() {
        check(app, &ctx);
    }
    let visible: Vec<Upgrade> = app.upd.list.iter().filter(|u| !app.settings.ignored_software.contains(&u.id)).cloned().collect();
    let (ma, mi, pa) = (
        visible.iter().filter(|u| u.severity() == 0).count(),
        visible.iter().filter(|u| u.severity() == 1).count(),
        visible.iter().filter(|u| u.severity() == 2).count(),
    );
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::stat_tile(ui, &p, "Desatualizados", &visible.len().to_string(), p.text);
            ui::stat_tile(ui, &p, "Atualizações maiores", &ma.to_string(), p.danger_ink);
            ui::stat_tile(ui, &p, "Atualizações médias", &mi.to_string(), p.warning_ink);
            ui::stat_tile(ui, &p, "Correções", &pa.to_string(), p.success_ink);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let busy = app.upd.upd_job.is_some();
                let sel: Vec<String> = app.upd.sel.iter().cloned().collect();
                if ui::primary_btn(ui, &p, if busy { "Atualizando…" } else { "Atualizar marcados" }, !busy && !sel.is_empty()).clicked() {
                    app.modal = Some(Modal::Confirm {
                        title: format!("Atualizar {} programa(s)?", sel.len()),
                        body: "O winget baixa e instala as versões novas em silêncio. Feche os programas antes.".into(),
                        action: "Atualizar".into(),
                        kind: ConfirmKind::UpdateSoftware(sel),
                    });
                }
                let running = app.upd.job.is_some();
                if ui::ghost_btn(ui, &p, if running { "Verificando…" } else { "Verificar de novo" }, !running).clicked() {
                    check(app, &ctx);
                }
                if running || busy {
                    ui.spinner();
                }
            });
        });
    });
    ui.add_space(10.0);
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::title(ui, &p, "Programas instalados");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui::search_box(ui, &p, &mut app.upd.search, "Buscar programa…", 180.0);
                ui::chips(ui, &p, &mut app.upd.filter, &["Todas", "Maiores", "Médias", "Pequenas"]);
            });
        });
        if let Some(e) = &app.upd.error {
            ui::muted(ui, &p, e);
        }
        if app.upd.checked && visible.is_empty() && app.upd.error.is_none() {
            ui::muted(ui, &p, "O winget não encontrou atualizações. Isso não significa que todo programa esteja atualizado: o winget só enxerga os que conhece.");
        }
        let q = app.upd.search.to_lowercase();
        let mut ignore = None;
        for u in app.upd.list.clone() {
            if !q.is_empty() && !u.name.to_lowercase().contains(&q) && !u.id.to_lowercase().contains(&q) {
                continue;
            }
            if app.upd.filter > 0 && u.severity() != app.upd.filter - 1 {
                continue;
            }
            let ignored = app.settings.ignored_software.contains(&u.id);
            ui.separator();
            ui.horizontal(|ui| {
                let mut s = app.upd.sel.contains(&u.id);
                if ui.add_enabled(!ignored, egui::Checkbox::new(&mut s, "")).changed() {
                    if s {
                        app.upd.sel.insert(u.id.clone());
                    } else {
                        app.upd.sel.remove(&u.id);
                    }
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new(&u.name).family(bold()).color(if ignored { p.text3 } else { p.text }));
                    ui::faint(ui, &p, &format!("{} · {}", u.id, u.source));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(if ignored { "Restaurar" } else { "Ignorar" }).clicked() {
                        ignore = Some((u.id.clone(), !ignored));
                    }
                    let (l, fg, bg) = match u.severity() {
                        0 => ("Maior", p.danger_ink, p.danger_subtle),
                        1 => ("Média", p.warning_ink, p.warning_subtle),
                        _ => ("Pequena", p.success_ink, p.success_subtle),
                    };
                    ui::pill(ui, l, fg, bg);
                    ui.label(RichText::new(format!("{}  →  {}", u.version, u.available)).family(bold()));
                });
            });
        }
        if let Some((id, ig)) = ignore {
            if ig {
                app.settings.ignored_software.push(id.clone());
                app.upd.sel.remove(&id);
            } else {
                app.settings.ignored_software.retain(|x| x != &id);
            }
            app.settings.save();
        }
    });
}
