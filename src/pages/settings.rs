//! Configurações: appearance, the (free) plan, system information with power plans, safety
//! (restore point and the full history with undo) and about.

use eframe::egui::{self, RichText};

use crate::app::{bold, take, App, ConfirmKind, Job, Modal};
use crate::engine::{self, Backup, History};
use crate::pages::dashboard::kv;
use crate::ui;
use crate::win;

#[derive(Clone)]
pub struct PowerPlan {
    pub id: String,
    pub name: String,
    pub active: bool,
}

#[derive(Default)]
pub struct State {
    pub tab: usize,
    pub plans: Vec<PowerPlan>,
    pub plans_job: Option<Job<Vec<PowerPlan>>>,
    pub plan_set_job: Option<Job<Result<String, String>>>,
    pub rp_job: Option<Job<Result<(), String>>>,
    pub revert_job: Option<Job<(usize, Vec<String>, History)>>,
    pub loaded: bool,
}

pub fn poll(app: &mut App, ctx: &egui::Context) {
    if let Some(v) = take(&mut app.set.plans_job) {
        app.set.plans = v;
    }
    if let Some(r) = take(&mut app.set.plan_set_job) {
        match r {
            Ok(m) => app.toast(ctx, m, true),
            Err(e) => app.toast(ctx, e, false),
        }
        app.history = History::load();
        load_plans(app, ctx);
    }
    if let Some(r) = take(&mut app.set.rp_job) {
        match r {
            Ok(()) => app.toast(ctx, "Ponto de restauração criado.", true),
            Err(e) => app.toast(ctx, format!("Não foi possível criar o ponto de restauração: {e}"), false),
        }
    }
    if let Some((ok, errs, hist)) = take(&mut app.set.revert_job) {
        app.history = hist;
        app.refresh_statuses();
        let mut lines = vec![format!("{ok} alteração(ões) desfeita(s).")];
        lines.extend(errs);
        app.modal = Some(Modal::Result { title: "Histórico".into(), lines });
    }
}

fn load_plans(app: &mut App, ctx: &egui::Context) {
    app.set.plans_job = Some(Job::spawn(ctx, || {
        let out = win::cmd("powercfg.exe", &["/list"]).unwrap_or_default();
        out.lines()
            .filter_map(|l| {
                let i = l.find(": ")?;
                let rest = &l[i + 2..];
                let id: String = rest.chars().take(36).collect();
                if id.len() != 36 || id.matches('-').count() != 4 {
                    return None;
                }
                let name = rest.find('(').and_then(|a| rest.rfind(')').map(|b| rest[a + 1..b].to_string())).unwrap_or_default();
                Some(PowerPlan { id, name, active: rest.trim_end().ends_with('*') })
            })
            .collect()
    }));
}

fn set_plan(app: &mut App, ctx: &egui::Context, plan: PowerPlan) {
    let prev = app.set.plans.iter().find(|p| p.active).map(|p| p.id.clone());
    app.set.plan_set_job = Some(Job::spawn(ctx, move || {
        win::cmd("powercfg.exe", &["/setactive", &plan.id]).map_err(|e| format!("Este plano não está disponível: {}", e.trim()))?;
        if let Some(prev) = prev {
            let mut hist = History::load();
            engine::record(&mut hist, "power-plan", &format!("Plano de energia: {}", plan.name), "power", vec![Backup::Ps { revert: format!("powercfg /setactive {prev}") }]);
        }
        Ok("Plano de energia alterado.".to_string())
    }));
}

pub fn revert_everything(app: &mut App, ctx: &egui::Context) {
    app.set.revert_job = Some(Job::spawn(ctx, || {
        let mut hist = History::load();
        let (ok, errs) = engine::revert_everything(&mut hist);
        (ok, errs, hist)
    }));
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    ui::page_header(ui, &p, "Configurações", "Aparência, plano, segurança e informações do sistema.");
    ui::segmented(ui, &p, &mut app.set.tab, &["Geral", "Conta", "Sistema", "Segurança", "Sobre"]);
    ui.add_space(12.0);
    match app.set.tab {
        0 => {
            ui::card(ui, &p, |ui| {
                ui::title(ui, &p, "Aparência");
                ui::faint(ui, &p, "Escolha o tema de cores da interface.");
                let mut t = match app.settings.theme {
                    0 => 2,
                    1 => 0,
                    _ => 1,
                };
                if ui::chips(ui, &p, &mut t, &["Claro", "Escuro", "Sistema"]) {
                    app.settings.theme = match t {
                        0 => 1,
                        1 => 2,
                        _ => 0,
                    };
                    app.settings.save();
                    app.apply_theme(&ctx);
                }
                ui.add_space(10.0);
                ui::title(ui, &p, "Idioma");
                ui::faint(ui, &p, "Português (Brasil)");
            });
        }
        1 => {
            ui::card(ui, &p, |ui| {
                ui::title(ui, &p, "Conta e plano");
                ui.horizontal(|ui| {
                    ui::pill(ui, "Open Optimizer · Tudo liberado", p.success_ink, p.success_subtle);
                });
                ui::muted(ui, &p, "Sem conta, sem login e sem licença: todas as páginas e todos os ajustes estão disponíveis neste PC.");
                kv(ui, &p, "Tipo de licença", "Livre");
                kv(ui, &p, "Recursos", "FPS Boost, Input Lag, Visual, Preferências, Debloat, Limpeza completa e Otimização Rápida");
            });
        }
        2 => {
            if !app.set.loaded {
                app.set.loaded = true;
                load_plans(app, &ctx);
            }
            ui::card(ui, &p, |ui| {
                ui::title(ui, &p, "Informações do sistema");
                let i = app.info.clone();
                kv(ui, &p, "Sistema", &i.os);
                kv(ui, &p, "Versão", &i.build);
                kv(ui, &p, "Computador", &i.host);
                kv(ui, &p, "Processador", &i.cpu);
                kv(ui, &p, "Núcleos", &format!("{} núcleos / {} threads", i.cores, i.threads));
                kv(ui, &p, "Uso agora", &format!("{:.0}%", app.live.cpu.back().copied().unwrap_or(0.0)));
                kv(ui, &p, "RAM", &ui::fmt_bytes(i.ram));
                kv(ui, &p, "RAM disponível", &ui::fmt_bytes(app.live.sys.available_memory()));
                kv(ui, &p, "Vídeo", &i.gpu);
                if i.vram > 0 {
                    kv(ui, &p, "VRAM dedicada", &ui::fmt_bytes(i.vram));
                }
                for d in app.live.disks.iter() {
                    kv(ui, &p, &format!("Disco {}", d.mount_point().display()), &format!("{} livres de {}", ui::fmt_bytes(d.available_space()), ui::fmt_bytes(d.total_space())));
                }
                kv(ui, &p, "Inicialização", &format!("{} programas", app.apps.startup_count()));
            });
            ui.add_space(10.0);
            ui::card(ui, &p, |ui| {
                ui::title(ui, &p, "Plano de energia");
                ui::faint(ui, &p, "Só listamos os planos realmente instalados neste PC. A troca fica registrada no Histórico e pode ser desfeita.");
                let mut chosen = None;
                for pl in &app.set.plans {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&pl.name).family(bold()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if pl.active {
                                ui::pill(ui, "Em uso", p.success_ink, p.success_subtle);
                            } else if ui.small_button("Usar").clicked() {
                                chosen = Some(pl.clone());
                            }
                        });
                    });
                }
                if app.set.plans.is_empty() {
                    ui.spinner();
                }
                ui.horizontal(|ui| {
                    if ui.small_button("Adicionar o plano Desempenho Máximo").on_hover_text("powercfg -duplicatescheme e9a42b02-d5df-448d-aa00-03f14749eb61").clicked() {
                        let _ = win::cmd("powercfg.exe", &["-duplicatescheme", "e9a42b02-d5df-448d-aa00-03f14749eb61"]);
                        load_plans(app, &ctx);
                    }
                });
                if let Some(c) = chosen {
                    set_plan(app, &ctx, c);
                }
            });
        }
        3 => safety(app, ui),
        _ => {
            ui::card(ui, &p, |ui| {
                ui.horizontal(|ui| {
                    ui::logo(ui, &p, 48.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Open Optimizer").size(20.0).family(bold()));
                        ui::faint(ui, &p, &format!("Versão {}", env!("CARGO_PKG_VERSION")));
                    });
                });
                ui.add_space(6.0);
                ui::muted(ui, &p, "Otimizador de Windows com todas as opções liberadas. Cada ajuste guarda o valor anterior e pode ser desfeito pelo Histórico.");
                ui::faint(ui, &p, &format!("Dados e histórico em: {}", engine::data_dir().display()));
                if ui.small_button("Abrir a pasta de dados").clicked() {
                    win::open_path(&engine::data_dir().display().to_string());
                }
            });
        }
    }
}

fn safety(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    ui::card(ui, &p, |ui| {
        ui::title(ui, &p, "Ponto de restauração");
        ui::faint(ui, &p, "Sua rede de proteção: um ponto de restauração do Windows é criado uma única vez, antes da primeira otimização.");
        ui.horizontal(|ui| {
            if ui.checkbox(&mut app.settings.restore_point, "Criar ponto de restauração antes da primeira otimização").changed() {
                app.settings.save();
            }
        });
        ui.horizontal(|ui| {
            let running = app.set.rp_job.is_some();
            if ui::ghost_btn(ui, &p, if running { "Criando…" } else { "Criar ponto de restauração agora" }, !running && app.admin).clicked() {
                app.set.rp_job = Some(Job::spawn(&ctx, engine::create_restore_point));
            }
            if running {
                ui.spinner();
            }
            if app.history.restore_point_created {
                ui::pill(ui, "Já criado pelo Open Optimizer", p.success_ink, p.success_subtle);
            }
        });
        if !app.admin {
            ui::faint(ui, &p, "Precisa do modo administrador.");
        }
    });
    ui.add_space(10.0);
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::title(ui, &p, "Histórico");
            let active = app.history.entries.iter().filter(|e| e.active).count();
            ui::pill(ui, &format!("{active} ativas"), p.text2, p.bg2);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui::danger_btn(ui, &p, "Desfazer tudo", active > 0 && app.set.revert_job.is_none()).clicked() {
                    app.modal = Some(Modal::Confirm {
                        title: "Desfazer todas as alterações?".into(),
                        body: format!("Vamos restaurar o valor anterior de {active} alteração(ões) feitas pelo Open Optimizer."),
                        action: "Desfazer tudo".into(),
                        kind: ConfirmKind::RevertEverything,
                    });
                }
                if ui.small_button("Exportar backup do Histórico").clicked() {
                    let dst = std::path::PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join("Downloads").join("open-optimizer-historico.json");
                    let r = std::fs::copy(History::path(), &dst);
                    match r {
                        Ok(_) => app.toast(&ctx, format!("Arquivo salvo em {}", dst.display()), true),
                        Err(e) => app.toast(&ctx, format!("Não foi possível salvar: {e}"), false),
                    }
                }
            });
        });
        ui::faint(ui, &p, "Cada ajuste que dá para desfazer. O valor anterior foi guardado antes de cada mudança.");
        if app.history.entries.is_empty() {
            ui::muted(ui, &p, "Nenhuma alteração feita ainda.");
        }
        let mut undo = None;
        for (i, e) in app.history.entries.iter().enumerate().rev().take(200) {
            ui.separator();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(&e.title).family(bold()).color(if e.active { p.text } else { p.text3 }));
                    ui::faint(ui, &p, &format!("{} · {} alteração(ões)", engine::fmt_time(e.at), e.backups.len()));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if e.active {
                        if ui.small_button("Desfazer").clicked() {
                            undo = Some(i);
                        }
                    } else {
                        ui::pill(ui, "Desfeito", p.text3, p.bg2);
                    }
                });
            });
        }
        if let Some(i) = undo {
            let mut hist = History::load();
            match engine::revert_entry(i, &mut hist) {
                Ok(()) => app.toast(&ctx, "Alteração desfeita.", true),
                Err(e) => app.toast(&ctx, e, false),
            }
            app.refresh_statuses();
        }
    });
}
