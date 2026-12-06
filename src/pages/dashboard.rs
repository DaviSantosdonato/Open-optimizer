//! Dashboard: the performance score, live usage, the score profile, how to reach 100 and the
//! one-click Quick Optimization.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use eframe::egui::{self, RichText};

use crate::app::{bold, take, App, Job, Page};
use crate::catalog::{Risk, DEBLOAT_CATEGORIES, FPS_CATEGORIES};
use crate::engine::{self, History, TState};
use crate::pages::cleanup;
use crate::ui;

const STAGES: &[&str] = &[
    "Analisando sistema",
    "Verificando configurações",
    "Identificando melhorias",
    "Preparando alterações",
    "Aplicando otimizações",
    "Limpando arquivos temporários",
    "Liberando memória",
    "Validando resultado",
];

pub struct QuickResult {
    pub applied: usize,
    pub already: usize,
    pub failed: usize,
    pub reboot: usize,
    pub logon: usize,
    pub cleaned: u64,
    pub trimmed: usize,
    pub history: History,
    pub statuses: std::collections::HashMap<String, TState>,
}

#[derive(Default)]
pub struct State {
    pub quick: Option<Job<QuickResult>>,
    pub stage: Arc<AtomicUsize>,
    pub result: Option<QuickResult>,
    pub score_before: Option<u32>,
    pub show_quick: bool,
}

pub struct ScoreCat {
    pub label: &'static str,
    pub value: f32,
    pub page: Page,
    pub pending: usize,
}

/// Performance score (0-100) and its profile. Our own formula: each axis is the share of the
/// relevant optimizations in effect, plus live readings for memory, storage and startup.
pub fn score(app: &App) -> (u32, Vec<ScoreCat>) {
    let axis = |cats: &[&str]| -> (f32, usize) {
        let (a, n) = app.count_in(cats);
        let pending = app.pending_in(cats, false).len();
        (if n == 0 { 100.0 } else { 40.0 + 60.0 * a as f32 / n as f32 }, pending)
    };
    let (gaming, gp) = axis(&["gaming", "gpu", "input"]);
    let (system, sp) = axis(&["cpu", "performance", "power", "services", "explorer"]);
    let (privacy, pp) = axis(&["privacy", "debloat-privacy"]);
    let (network, np) = axis(&["network"]);
    let (bloat, bp) = axis(&["debloat-ads", "debloat-apps", "debloat-services", "debloat-update", "debloat-touch", "debloat"]);
    let (storage_t, stp) = axis(&["storage", "debloat-storage"]);
    let disk_pen = app
        .live
        .system_disk()
        .map(|(t, f)| if t > 0 && (f as f64 / t as f64) < 0.10 { 20.0 } else { 0.0 })
        .unwrap_or(0.0);
    let mem = (100.0 - (app.live.mem_pct() - 55.0).max(0.0) * 1.6).clamp(30.0, 100.0);
    let hardware = app.hw.score().unwrap_or(85.0);
    let security = app.hw.security_score().unwrap_or(90.0);
    let startup = (100.0 - (app.apps.startup_count().saturating_sub(6) as f32) * 6.0).clamp(40.0, 100.0);
    let cats = vec![
        ScoreCat { label: "Jogos", value: gaming, page: Page::Tweaks, pending: gp },
        ScoreCat { label: "Sistema", value: system, page: Page::Tweaks, pending: sp },
        ScoreCat { label: "Privacidade", value: privacy, page: Page::Debloat, pending: pp },
        ScoreCat { label: "Rede", value: network, page: Page::Network, pending: np },
        ScoreCat { label: "Bloatware", value: bloat, page: Page::Debloat, pending: bp },
        ScoreCat { label: "Hardware", value: hardware, page: Page::Hardware, pending: 0 },
        ScoreCat { label: "Inicialização", value: startup, page: Page::Apps, pending: 0 },
        ScoreCat { label: "Armazenamento", value: (storage_t - disk_pen).max(0.0), page: Page::Cleanup, pending: stp },
        ScoreCat { label: "Memória", value: mem, page: Page::Memory, pending: 0 },
        ScoreCat { label: "Segurança", value: security, page: Page::Hardware, pending: 0 },
    ];
    let weights = [1.6, 1.4, 0.8, 0.9, 0.9, 1.0, 0.7, 0.8, 0.9, 0.6];
    let (mut s, mut w) = (0.0, 0.0);
    for (c, k) in cats.iter().zip(weights) {
        s += c.value * k;
        w += k;
    }
    ((s / w).round() as u32, cats)
}

pub fn verdict(score: u32) -> (&'static str, &'static str) {
    match score {
        90.. => ("PC afiado", "Seu PC está no melhor estado que já medimos."),
        75..=89 => ("Tudo em ordem", "O desempenho está saudável. Uns poucos ajustes ainda rendem alguns pontos."),
        55..=74 => ("Dá para melhorar", "Algumas coisas estão segurando o seu PC. Veja as sugestões abaixo ou rode a Otimização Rápida."),
        _ => ("Precisa de atenção", "Vários pontos estão custando desempenho. A Otimização Rápida resolve os principais de uma vez."),
    }
}

pub fn poll(app: &mut App, _ctx: &egui::Context) {
    if let Some(r) = take(&mut app.dash.quick) {
        app.history = r.history.clone();
        app.statuses = r.statuses.clone();
        app.dash.result = Some(r);
    }
}

pub fn start_quick(app: &mut App, ctx: &egui::Context) {
    if app.dash.quick.is_some() || app.tweak_busy() {
        return;
    }
    app.dash.score_before = Some(score(app).0);
    app.dash.result = None;
    app.dash.show_quick = true;
    let stage = Arc::new(AtomicUsize::new(0));
    app.dash.stage = stage.clone();
    let mut cats: Vec<&'static str> = FPS_CATEGORIES.iter().map(|c| c.id).collect();
    cats.extend(DEBLOAT_CATEGORIES.iter().map(|c| c.id));
    let ids: Vec<String> = app
        .tweaks
        .iter()
        .filter(|t| cats.contains(&t.cat) && t.risk == Risk::Low)
        .filter(|t| matches!(app.statuses.get(t.id), Some(TState::NotApplied)))
        .map(|t| t.id.to_string())
        .collect();
    let already = app.tweaks.iter().filter(|t| cats.contains(&t.cat) && t.risk == Risk::Low && app.is_applied(t.id)).count();
    let tweaks = app.tweaks.clone();
    let rp = app.settings.restore_point;
    let pids: Vec<u32> = app.live.sys.processes().keys().map(|p| p.as_u32()).collect();
    let c = ctx.clone();
    app.dash.quick = Some(Job::spawn(ctx, move || {
        let set = |i: usize| {
            stage.store(i, Ordering::SeqCst);
            c.request_repaint();
        };
        for i in 0..4 {
            set(i);
            std::thread::sleep(std::time::Duration::from_millis(350));
        }
        set(4);
        let mut hist = History::load();
        let rep = engine::apply(&tweaks, &ids, &mut hist, rp);
        set(5);
        let cleaned = cleanup::quick_clean();
        set(6);
        let trimmed = crate::win::empty_working_sets(&pids);
        set(7);
        let statuses = engine::statuses(&tweaks, &hist);
        std::thread::sleep(std::time::Duration::from_millis(300));
        QuickResult {
            applied: rep.applied.len(),
            already: already + rep.already.len(),
            failed: rep.failed.len(),
            reboot: rep.reboot,
            logon: rep.logon,
            cleaned,
            trimmed,
            history: hist,
            statuses,
        }
    }));
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    ui::page_header(ui, &p, "Dashboard", "Tudo o que importa sobre o seu PC agora: a nota, o que está acontecendo e o que dá para melhorar.");
    let (sc, cats) = score(app);
    let (vt, vh) = verdict(sc);

    if app.dash.show_quick {
        quick_panel(app, ui);
        ui.add_space(12.0);
    }

    // hero
    egui::Frame::new()
        .fill(p.hero)
        .stroke(egui::Stroke::new(1.0, p.border))
        .corner_radius(egui::CornerRadius::same(20))
        .inner_margin(egui::Margin::same(22))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let color = match sc {
                    90.. => p.success,
                    75..=89 => p.primary,
                    55..=74 => p.warning,
                    _ => p.danger,
                };
                ui::ring(ui, &p, 150.0, sc as f32 / 100.0, color, &sc.to_string(), "de 100");
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    ui::section_label(ui, &p, "Pontuação de desempenho");
                    ui.label(RichText::new(vt).size(26.0).family(bold()));
                    ui.label(RichText::new(vh).size(14.0).color(p.text2));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let running = app.dash.quick.is_some();
                        if ui::pill_btn(ui, &p, if running { "Otimizando…" } else { "⚡ Otimizar tudo" }, !running && !app.tweak_busy()).clicked() {
                            let ctx = ui.ctx().clone();
                            start_quick(app, &ctx);
                        }
                        if ui::ghost_btn(ui, &p, "Analisar de novo", true).clicked() {
                            app.refresh_statuses();
                            let ctx = ui.ctx().clone();
                            crate::pages::hardware::start_scan(app, &ctx);
                            crate::pages::apps::start_scan(app, &ctx);
                        }
                        if ui::ghost_btn(ui, &p, "Diagnóstico do PC", true).clicked() {
                            app.page = Page::Hardware;
                        }
                    });
                });
            });
        });
    ui.add_space(14.0);

    // live
    ui::section_label(ui, &p, "Ao vivo");
    ui.add_space(4.0);
    let cpu: Vec<f32> = app.live.cpu.iter().copied().collect();
    let mem: Vec<f32> = app.live.mem.iter().copied().collect();
    let ping: Vec<f32> = app.live.ping.iter().copied().collect();
    let used = app.live.sys.used_memory();
    let total = app.live.sys.total_memory();
    let mem_pct = app.live.mem_pct();
    let (dt, df) = app.live.system_disk().unwrap_or((0, 0));
    let used_pct = if dt > 0 { (dt - df) as f32 / dt as f32 * 100.0 } else { 0.0 };
    let last = ping.last().copied();
    let maxp = ping.iter().copied().fold(50.0f32, f32::max);
    ui::responsive_columns(ui, 4, 190.0, |ui, col| match col {
        0 => live_card(ui, &p, "CPU", &format!("{:.0}%", cpu.last().copied().unwrap_or(0.0)), &cpu, 100.0, p.primary, &range(&cpu, "%")),
        1 => live_card(ui, &p, "Memória", &format!("{mem_pct:.0}%"), &mem, 100.0, p.chart5, &format!("{} de {}", ui::fmt_bytes(used), ui::fmt_bytes(total))),
        2 => {
            ui::card(ui, &p, |ui| {
                ui::faint(ui, &p, "Disco");
                ui.label(RichText::new(format!("{used_pct:.0}%")).size(24.0).family(bold()));
                ui::progress(ui, &p, used_pct / 100.0, if used_pct > 90.0 { p.danger } else { p.chart3 }, 8.0);
                ui.add_space(4.0);
                ui::faint(ui, &p, &format!("{} livres de {}", ui::fmt_bytes(df), ui::fmt_bytes(dt)));
            });
        }
        _ => live_card(
            ui,
            &p,
            "Ping",
            &last.map(|v| format!("{v:.0} ms")).unwrap_or_else(|| "—".into()),
            &ping,
            maxp,
            p.success,
            &if ping.is_empty() { "DNS não respondeu".to_string() } else { range(&ping, " ms") },
        ),
    });
    ui.add_space(14.0);

    // profile + path to 100
    ui::responsive_columns(ui, 2, 360.0, |ui, col| {
        if col == 0 {
        ui::card(ui, &p, |ui| {
            ui::title(ui, &p, "Perfil da pontuação");
            let weakest = cats.iter().min_by(|a, b| a.value.partial_cmp(&b.value).unwrap()).map(|c| c.label).unwrap_or("");
            ui::faint(ui, &p, &format!("Mais fraco: {weakest}"));
            let labels: Vec<&str> = cats.iter().map(|c| c.label).collect();
            let vals: Vec<f32> = cats.iter().map(|c| c.value).collect();
            ui.vertical_centered(|ui| ui::radar(ui, &p, 250.0, &labels, &vals));
        });
        } else {
        ui::card(ui, &p, |ui| {
            ui::title(ui, &p, "Como chegar a 100");
            let missing = 100u32.saturating_sub(sc);
            ui::faint(ui, &p, &if missing == 0 { "Nota máxima, nada a somar".to_string() } else { format!("Faltam {missing} pontos para 100") });
            ui.add_space(6.0);
            let mut sorted: Vec<&ScoreCat> = cats.iter().filter(|c| c.value < 99.5).collect();
            sorted.sort_by(|a, b| a.value.partial_cmp(&b.value).unwrap());
            if sorted.is_empty() {
                ui::muted(ui, &p, "Nada pedindo atenção.");
            }
            let mut goto = None;
            for c in sorted.iter().take(6) {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(c.label).family(bold()));
                    ui::faint(ui, &p, &format!("{:.0}/100", c.value));
                    if c.pending > 0 {
                        ui::pill(ui, &format!("{} ajuste(s) por aplicar", c.pending), p.warning_ink, p.warning_subtle);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Ir aplicar ›").clicked() {
                            goto = Some(c.page);
                        }
                    });
                });
                ui::progress(ui, &p, c.value / 100.0, if c.value >= 80.0 { p.success } else if c.value >= 60.0 { p.warning } else { p.danger }, 5.0);
                ui.add_space(4.0);
            }
            if let Some(g) = goto {
                app.page = g;
            }
        });
        }
    });
    ui.add_space(14.0);

    // quick actions + system
    ui::responsive_columns(ui, 2, 340.0, |ui, col| {
        if col == 0 {
        ui::card(ui, &p, |ui| {
            ui::title(ui, &p, "Ações rápidas");
            ui.add_space(4.0);
            let mut goto = None;
            for (glyph, name, hint, page) in [
                ("🚀", "FPS Boost", "Ajustes de CPU, GPU, rede e jogos", Page::Tweaks),
                ("▤", "Liberar memória", "Reduz a RAM em uso sem fechar nada", Page::Memory),
                ("🗑", "Limpeza", "Temporários, caches e lixeira", Page::Cleanup),
                ("✂", "Debloat", "Anúncios, telemetria e apps de fábrica", Page::Debloat),
            ] {
                let r = ui
                    .horizontal(|ui| {
                        ui::icon_tile(ui, glyph, p.primary_ink, p.primary_subtle, 34.0);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(name).family(bold()));
                            ui::faint(ui, &p, hint);
                        });
                    })
                    .response;
                if ui.interact(r.rect, ui.scope_id().with(name), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    goto = Some(page);
                }
                ui.add_space(2.0);
            }
            if let Some(g) = goto {
                app.page = g;
            }
        });
        } else {
        ui::card(ui, &p, |ui| {
            ui::title(ui, &p, "Seu PC");
            ui.add_space(4.0);
            let i = &app.info;
            kv(ui, &p, "Sistema", &format!("{} {}", i.os, i.build));
            kv(ui, &p, "Processador", &format!("{} ({} núcleos / {} threads)", i.cpu, i.cores, i.threads));
            kv(ui, &p, "Vídeo", if i.gpu.is_empty() { "Lendo…" } else { &i.gpu });
            kv(ui, &p, "Memória", &format!("{} de RAM", ui::fmt_bytes(i.ram)));
            let (a, n) = app.count_in(&FPS_CATEGORIES.iter().map(|c| c.id).collect::<Vec<_>>());
            kv(ui, &p, "FPS Boost", &format!("{a} de {n} ajustes aplicados"));
        });
        }
    });
}

fn range(v: &[f32], unit: &str) -> String {
    if v.is_empty() {
        return "—".into();
    }
    let mn = v.iter().copied().fold(f32::MAX, f32::min);
    let mx = v.iter().copied().fold(f32::MIN, f32::max);
    format!("{mn:.0}-{mx:.0}{unit}")
}

#[allow(clippy::too_many_arguments)]
fn live_card(ui: &mut egui::Ui, p: &ui::Pal, label: &str, value: &str, series: &[f32], max: f32, color: egui::Color32, foot: &str) {
    ui::card(ui, p, |ui| {
        ui::faint(ui, p, label);
        ui.label(RichText::new(value).size(24.0).family(bold()));
        ui::sparkline(ui, p, series, max, color, 36.0);
        ui::faint(ui, p, foot);
    });
}

pub fn kv(ui: &mut egui::Ui, p: &ui::Pal, k: &str, v: &str) {
    ui.horizontal(|ui| {
        ui.add_sized([120.0, 18.0], egui::Label::new(RichText::new(k).size(13.0).color(p.text3)));
        ui.label(RichText::new(v).size(13.0).color(p.text));
    });
}

fn quick_panel(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let running = app.dash.quick.is_some();
    let stage = app.dash.stage.load(Ordering::SeqCst);
    ui::card_tinted(ui, p.surface, p.primary, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Otimização Rápida").size(18.0).family(bold()));
            if !running && app.dash.result.is_some() {
                ui::pill(ui, "Concluído", p.success_ink, p.success_subtle);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !running && ui::ghost_btn(ui, &p, "Concluir", true).clicked() {
                    app.dash.show_quick = false;
                }
            });
        });
        ui::faint(ui, &p, "Analisamos o seu PC e aplicamos só o que é compatível e seguro nesta máquina.");
        ui.add_space(6.0);
        if running {
            for (i, s) in STAGES.iter().enumerate() {
                ui.horizontal(|ui| {
                    if i < stage {
                        ui.label(RichText::new("✔").color(p.success));
                    } else if i == stage {
                        ui.spinner();
                    } else {
                        ui.label(RichText::new("○").color(p.text3));
                    }
                    ui.label(RichText::new(*s).color(if i <= stage { p.text } else { p.text3 }));
                });
            }
            ui::progress(ui, &p, (stage as f32 + 0.5) / STAGES.len() as f32, p.primary, 6.0);
        } else if let Some(r) = &app.dash.result {
            let before = app.dash.score_before.unwrap_or(0);
            let after = score(app).0;
            ui.horizontal(|ui| {
                ui::stat_tile(ui, &p, "Antes", &before.to_string(), p.text2);
                ui::stat_tile(ui, &p, "Agora", &after.to_string(), p.success_ink);
                ui::stat_tile(ui, &p, "Otimizações aplicadas", &r.applied.to_string(), p.primary_ink);
                ui::stat_tile(ui, &p, "Espaço liberado", &ui::fmt_bytes(r.cleaned), p.text);
                ui::stat_tile(ui, &p, "Processos aliviados", &r.trimmed.to_string(), p.text);
            });
            if after > before {
                ui::muted(ui, &p, &format!("Seu PC ganhou {} pontos.", after - before));
            } else {
                ui::muted(ui, &p, &format!("Sua nota se manteve em {after}. O essencial já estava em dia."));
            }
            if r.applied == 0 && r.failed == 0 {
                ui::faint(ui, &p, "Nada a fazer: tudo que é compatível com este PC já está aplicado.");
            }
            if r.already > 0 {
                ui::faint(ui, &p, &format!("{} já estava(m) otimizada(s).", r.already));
            }
            if r.failed > 0 {
                ui::faint(ui, &p, &format!("{} não foi(ram) aplicada(s) neste PC (veja o FPS Boost).", r.failed));
            }
            if r.reboot > 0 {
                ui::faint(ui, &p, &format!("{} ajuste(s) só valem depois de reiniciar o Windows.", r.reboot));
            }
            if r.logon > 0 {
                ui::faint(ui, &p, &format!("{} ajuste(s) só valem depois de sair da conta e entrar de novo.", r.logon));
            }
        }
    });
}
