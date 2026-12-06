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
    /// Turning "start with Windows" on or off: (wanted, first run, result).
    pub autostart_job: Option<Job<(bool, bool, Result<String, String>)>>,
    /// Licenses tab: the search over the libraries, and which of the app's own license texts
    /// is unfolded (0 none, 1 MIT, 2 Apache).
    pub lic_search: String,
    pub lic_text: u8,
}

/// At launch: the first run turns "start with Windows" on; later runs keep the boot entry
/// pointing to this .exe if it was moved, and swap the Run key for the scheduled task once the
/// app has administrator rights (no UAC prompt at boot). Runs in the background.
pub fn check_autostart(app: &mut App, ctx: &egui::Context) {
    // a test copy beside the one in use (OO_SECOND_INSTANCE) leaves the boot entry alone
    if std::env::var_os("OO_SECOND_INSTANCE").is_some() {
        return;
    }
    let here = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    match app.settings.autostart {
        None => set_autostart(app, ctx, true, true),
        Some(true) if app.admin && (app.settings.autostart_path != here || crate::autostart::uses_run_key()) => set_autostart(app, ctx, true, false),
        _ => {}
    }
}

fn set_autostart(app: &mut App, ctx: &egui::Context, on: bool, first: bool) {
    app.set.autostart_job = Some(Job::spawn(ctx, move || {
        let r = if on { crate::autostart::enable() } else { crate::autostart::disable().map(|()| String::new()) };
        (on, first, r)
    }));
}

pub fn poll(app: &mut App, ctx: &egui::Context) {
    if let Some((on, first, r)) = take(&mut app.set.autostart_job) {
        match r {
            Ok(_) => {
                app.settings.autostart = Some(on);
                app.settings.autostart_path = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
                app.settings.save();
                if first {
                    app.toast(ctx, "O Open Optimizer vai iniciar junto com o Windows. Dá para desligar em Configurações › Geral.", true);
                } else if on {
                    app.toast(ctx, "Vai iniciar junto com o Windows, minimizado.", true);
                } else {
                    app.toast(ctx, "Não vai mais iniciar junto com o Windows.", true);
                }
            }
            Err(e) => {
                if first {
                    // try again on the next launch
                    app.settings.autostart = None;
                }
                app.toast(ctx, format!("Não foi possível mudar a inicialização com o Windows: {e}"), false);
            }
        }
    }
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
    ui::page_header(ui, &p, "Configurações", "Aparência, conta, segurança e informações do sistema.");
    let full_w = ui.available_width();
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(180.0);
            for (i, (glyph, label)) in SECTIONS.iter().enumerate() {
                if side_item(ui, &p, glyph, label, app.set.tab == i) {
                    app.set.tab = i;
                }
            }
        });
        ui.add_space(24.0);
        ui.vertical(|ui| {
            ui.set_width((full_w - 204.0).clamp(400.0, 760.0));
            let (title, hint) = SECTION_HINTS[app.set.tab.min(SECTION_HINTS.len() - 1)];
            ui::section_label(ui, &p, title);
            ui.label(RichText::new(hint).size(13.0).color(p.text2));
            ui.add_space(12.0);
            body(app, ui, &ctx);
        });
    });
}

const SECTIONS: &[(&str, &str)] = &[("🎨", "Geral"), ("👤", "Conta"), ("🖥", "Sistema"), ("🛡", "Segurança"), ("©", "Licenças"), ("ℹ", "Sobre")];
const SECTION_HINTS: &[(&str, &str)] = &[
    ("Geral", "Como o Open Optimizer aparece na sua tela: o tema das cores e o idioma da interface."),
    ("Conta e plano", "Sem conta e sem plano pago: tudo o que o app faz está liberado neste computador."),
    ("Informações do sistema", "Tudo que o Open Optimizer detectou neste computador, do processador ao plano de energia."),
    ("Segurança e histórico", "Sua rede de proteção: o ponto de restauração do Windows e cada ajuste que dá para desfazer."),
    ("Licenças de código aberto", "O Open Optimizer é código aberto, e é feito sobre bibliotecas abertas de outros autores. Aqui está cada uma, com a sua licença."),
    ("Sobre o Open Optimizer", "Qual versão está instalada e onde ficam os dados do app."),
];

/// Left settings menu item: icon + label, selected = surface fill with a primary bar on the left.
fn side_item(ui: &mut egui::Ui, p: &ui::Pal, glyph: &str, label: &str, sel: bool) -> bool {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(egui::vec2(w, 36.0), egui::Sense::click());
    let hov = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() && !sel, 0.15);
    if sel {
        ui.painter().rect_filled(r, egui::CornerRadius::same(8), p.surface_active);
        ui.painter().rect_filled(egui::Rect::from_min_size(r.left_top() + egui::vec2(0.0, 8.0), egui::vec2(3.0, 20.0)), egui::CornerRadius::same(2), p.primary);
    } else if hov > 0.0 {
        ui.painter().rect_filled(r, egui::CornerRadius::same(8), p.surface_hover.gamma_multiply(hov));
    }
    let fg = if sel { p.text } else { ui::lerp_color(p.text2, p.text, hov) };
    ui.painter().text(r.left_center() + egui::vec2(20.0, 0.0), egui::Align2::CENTER_CENTER, glyph, egui::FontId::proportional(14.0), if sel { p.primary } else { fg });
    ui.painter().text(r.left_center() + egui::vec2(38.0, 0.0), egui::Align2::LEFT_CENTER, label, egui::FontId::new(13.5, bold()), fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn body(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    let p = app.pal;
    let ctx = ctx.clone();
    match app.set.tab {
        0 => {
            appearance(app, ui, &ctx);
            ui.add_space(10.0);
            startup(app, ui, &ctx);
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
        4 => licenses(app, ui),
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
            ui.add_space(10.0);
            updates_card(app, ui, &ctx);
        }
    }
}

const LICENSE_MIT: &str = include_str!("../../LICENSE-MIT");
const LICENSE_APACHE: &str = include_str!("../../LICENSE-APACHE");
const THIRD_PARTY: &str = include_str!("../../THIRD_PARTY_LICENSES.md");
/// name, version, license, repository (made by tools/third_party_licenses.py)
const THIRD_PARTY_LIST: &str = include_str!("../../assets/third_party.tsv");
const REPO: &str = "https://github.com/DaviSantosdonato/Open-optimizer";

/// Short, friendly name of a license expression, for the pills.
fn short_license(l: &str) -> &'static str {
    let has = |k: &str| l.contains(k);
    if has("MIT") && has("Apache") {
        "MIT / Apache 2.0"
    } else if has("MIT") {
        "MIT"
    } else if has("Apache") {
        "Apache 2.0"
    } else if has("Unicode") {
        "Unicode"
    } else if has("Zlib") {
        "Zlib"
    } else if has("BSD") {
        "BSD"
    } else if has("ISC") {
        "ISC"
    } else {
        "Outra"
    }
}

fn licenses(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let rows: Vec<Vec<&str>> = THIRD_PARTY_LIST.lines().filter(|l| !l.is_empty()).map(|l| l.split('\t').collect()).collect();

    // the app's own license
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::logo(ui, &p, 44.0);
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.label(RichText::new("Open Optimizer é código aberto").size(16.0).family(bold()));
                ui.horizontal(|ui| {
                    ui::pill(ui, "MIT", p.success_ink, p.success_subtle);
                    ui::pill(ui, "Apache 2.0", p.success_ink, p.success_subtle);
                });
            });
        });
        ui.add_space(6.0);
        ui::muted(ui, &p, "Você pode usar, estudar, modificar e distribuir o Open Optimizer, inclusive em projetos comerciais, sob a licença MIT ou a Apache 2.0, como preferir. O código inteiro está no GitHub, para qualquer pessoa conferir o que o app faz.");
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if ui::pill_btn(ui, &p, "Ver o código no GitHub", true).clicked() {
                win::open_url(REPO);
            }
            let mit = if app.set.lic_text == 1 { "Ocultar texto MIT" } else { "Ler licença MIT" };
            if ui::ghost_btn(ui, &p, mit, true).clicked() {
                app.set.lic_text = if app.set.lic_text == 1 { 0 } else { 1 };
            }
            let apache = if app.set.lic_text == 2 { "Ocultar texto Apache" } else { "Ler licença Apache 2.0" };
            if ui::ghost_btn(ui, &p, apache, true).clicked() {
                app.set.lic_text = if app.set.lic_text == 2 { 0 } else { 2 };
            }
        });
        if app.set.lic_text != 0 {
            ui.add_space(8.0);
            let text = if app.set.lic_text == 1 { LICENSE_MIT } else { LICENSE_APACHE };
            egui::Frame::new()
                .fill(p.input)
                .stroke(egui::Stroke::new(1.0, p.border))
                .corner_radius(egui::CornerRadius::same(10))
                .inner_margin(egui::Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical().id_salt(("lic-text", app.set.lic_text)).max_height(260.0).show(ui, |ui| {
                        ui.label(RichText::new(text).monospace().size(11.5).color(p.text2));
                    });
                });
        }
    });
    ui.add_space(10.0);

    // the libraries it is built on
    ui::card(ui, &p, |ui| {
        ui::title(ui, &p, "Bibliotecas de código aberto");
        ui::muted(ui, &p, &format!("O app inclui {} bibliotecas de outros autores. Cada uma continua sob a licença de quem a criou; todas permitem o uso livre, desde que os créditos acompanhem o programa, como aqui.", rows.len()));
        ui.add_space(8.0);
        // how many under each license
        let mut counts: Vec<(&str, usize)> = Vec::new();
        for r in &rows {
            let k = short_license(r.get(2).copied().unwrap_or(""));
            match counts.iter_mut().find(|(n, _)| *n == k) {
                Some(c) => c.1 += 1,
                None => counts.push((k, 1)),
            }
        }
        counts.sort_by(|a, b| b.1.cmp(&a.1));
        ui.horizontal_wrapped(|ui| {
            for (k, n) in &counts {
                ui::pill(ui, &format!("{k} · {n}"), p.text2, p.surface_hover);
            }
        });
        ui.add_space(10.0);
        ui::search_box(ui, &p, &mut app.set.lic_search, "Buscar biblioteca ou licença", 260.0);
        ui.add_space(6.0);
        let q = app.set.lic_search.trim().to_lowercase();
        let mut shown = 0;
        for (i, r) in rows.iter().enumerate() {
            let (name, ver, lic, repo) = (r[0], r.get(1).copied().unwrap_or(""), r.get(2).copied().unwrap_or(""), r.get(3).copied().unwrap_or(""));
            if !q.is_empty() && !name.to_lowercase().contains(&q) && !lic.to_lowercase().contains(&q) {
                continue;
            }
            shown += 1;
            let w = ui.available_width();
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 34.0), egui::Sense::click());
            let hov = ui.ctx().animate_bool_with_time(ui.id().with(("lib", i)), resp.hovered(), 0.15);
            if hov > 0.0 {
                ui.painter().rect_filled(rect, egui::CornerRadius::same(8), p.surface_hover.gamma_multiply(hov));
            }
            let painter = ui.painter();
            let name_g = painter.layout_no_wrap(name.to_string(), egui::FontId::new(13.5, bold()), ui::lerp_color(p.text, p.primary, hov));
            let name_w = name_g.size().x;
            painter.galley(rect.left_center() + egui::vec2(10.0, -name_g.size().y / 2.0), name_g, p.text);
            painter.text(rect.left_center() + egui::vec2(18.0 + name_w, 0.0), egui::Align2::LEFT_CENTER, ver, egui::FontId::proportional(12.0), p.text3);
            // license pill on the right
            let pill = painter.layout_no_wrap(short_license(lic).to_string(), egui::FontId::new(11.5, bold()), p.text2);
            let pr = egui::Rect::from_center_size(rect.right_center() - egui::vec2(10.0 + pill.size().x / 2.0 + 10.0, 0.0), pill.size() + egui::vec2(20.0, 8.0));
            painter.rect_filled(pr, egui::CornerRadius::same(255), p.surface_hover);
            painter.galley(pr.center() - pill.size() / 2.0, pill, p.text2);
            if i + 1 < rows.len() {
                painter.hline(rect.x_range().shrink(10.0), rect.bottom(), egui::Stroke::new(1.0, p.border.gamma_multiply(0.5)));
            }
            let resp = resp.on_hover_text(if repo.is_empty() { lic.to_string() } else { format!("{lic}\n{repo}") });
            if !repo.is_empty() {
                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.clicked() {
                    win::open_url(repo);
                }
            }
        }
        if shown == 0 {
            ui.add_space(6.0);
            ui::faint(ui, &p, "Nenhuma biblioteca com esse nome.");
        }
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if ui::ghost_btn(ui, &p, "Abrir os textos completos das licenças", true).clicked() {
                let path = engine::data_dir().join("THIRD_PARTY_LICENSES.txt");
                let _ = std::fs::create_dir_all(engine::data_dir());
                if std::fs::write(&path, THIRD_PARTY).is_ok() {
                    let _ = std::process::Command::new("notepad.exe").arg(&path).spawn();
                }
            }
        });
        ui::faint(ui, &p, "As fontes Segoe UI da interface são do próprio Windows e não vêm com o programa.");
    });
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
            // a "was already this way" that was taken off the list: nothing to show
            if e.kind == "already" && !e.active {
                continue;
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(&e.title).family(bold()).color(if e.active { p.text } else { p.text3 }));
                    if e.kind == "already" {
                        ui::faint(ui, &p, &format!("{} · já estava assim neste PC, nada foi mudado", engine::fmt_time(e.at)));
                    } else {
                        ui::faint(ui, &p, &format!("{} · {} alteração(ões)", engine::fmt_time(e.at), e.backups.len()));
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if e.active && e.kind == "already" {
                        // nothing of ours to undo: only take it off the list
                        if ui.small_button("Esquecer").on_hover_text("Tira da lista. O Windows continua como estava.").clicked() {
                            undo = Some(i);
                        }
                        ui::pill(ui, "Já estava assim", p.success_ink, p.success_subtle);
                    } else if e.active {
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
            let forget = hist.entries.get(i).is_some_and(|e| e.kind == "already");
            match engine::revert_entry(i, &mut hist) {
                Ok(()) => app.toast(&ctx, if forget { "Tirado da lista. O Windows continua como estava." } else { "Alteração desfeita." }, true),
                Err(e) => app.toast(&ctx, e, false),
            }
            app.refresh_statuses();
        }
    });
}

// ---------------------------------------------------------------- Geral: Inicialização

/// Which build this is, whether a newer one exists, and the "Instalar sozinho" switch.
fn updates_card(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    use crate::update::{self, State};
    let p = app.pal;
    let st = app.updater.state();
    let on = app.settings.auto_update;
    let can = update::enabled();
    let (mut toggle, mut check, mut get, mut install) = (false, false, false, false);
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::title(ui, &p, "Atualizações");
            match &st {
                State::Current(_) => ui::pill(ui, "● Em dia", p.success_ink, p.success_subtle),
                State::Ready(_) => ui::pill(ui, "Pronta para instalar", p.primary_ink, p.primary_subtle),
                State::Available(_) => ui::pill(ui, "Versão nova", p.primary_ink, p.primary_subtle),
                State::Downloading { frac, .. } => ui::pill(ui, &format!("Baixando {:.0}%", frac.max(0.0) * 100.0), p.primary_ink, p.primary_subtle),
                State::Checking => ui::pill(ui, "Procurando…", p.text2, p.bg2),
                State::Failed(_) => ui::pill(ui, "Sem resposta", p.warning_ink, p.warning_subtle),
                State::Idle => ui::pill(ui, if can { "Aguardando" } else { "Desligadas nesta cópia" }, p.text2, p.bg2),
            };
        });
        ui::faint(ui, &p, "Cada mudança publicada no GitHub vira uma versão nova do app. Ele procura quando abre e a cada 3 horas, e troca só o arquivo do programa, no mesmo lugar: nada de desinstalar, e o início com o Windows continua funcionando.");
        ui.add_space(4.0);
        let short = &update::COMMIT[..update::COMMIT.len().min(7)];
        let date = update::nice_date(update::COMMIT_DATE);
        kv(ui, &p, "Esta versão", &if date.is_empty() { format!("{} · {short}", update::VERSION) } else { format!("{} · {short} · {date}", update::VERSION) });
        match &st {
            State::Current(t) => kv(ui, &p, "Última procura", &format!("às {t}: esta é a mais nova")),
            State::Ready(b) | State::Available(b) | State::Downloading { build: b, .. } => {
                let what = if b.title.is_empty() { b.label() } else { format!("{}: {}", b.label(), b.title) };
                kv(ui, &p, "Versão nova", &what);
            }
            State::Failed(e) => {
                ui.label(RichText::new(format!("Não deu para procurar agora: {e}.")).size(12.5).color(p.warning_ink));
            }
            _ => {}
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Instalar sozinho").family(bold()));
                ui::faint(ui, &p, "Baixa cada versão nova em segundo plano e instala quando o app abre. Desligado, ele só avisa.");
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                toggle = ui::switch(ui, &p, on, true).clicked();
            });
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let busy = matches!(st, State::Checking | State::Downloading { .. });
            match &st {
                State::Ready(_) => install = ui::primary_btn(ui, &p, "Reiniciar e atualizar", true).clicked(),
                State::Available(_) => get = ui::primary_btn(ui, &p, "Baixar e instalar", !busy).clicked(),
                _ => {}
            }
            check = ui::ghost_btn(ui, &p, "Procurar agora", can && !busy).clicked();
            if busy {
                ui.spinner();
            }
        });
        if !can {
            ui.add_space(4.0);
            ui::faint(ui, &p, "Esta cópia foi compilada aqui (pasta target) e não se atualiza sozinha. A versão baixada do GitHub se atualiza.");
        }
    });
    if toggle {
        app.settings.auto_update = !on;
        app.updater.auto.store(!on, std::sync::atomic::Ordering::Relaxed);
        app.settings.save();
    }
    if check || get {
        app.updater.check_now(app.settings.auto_update || get);
    }
    if install {
        app.install_update(ctx);
    }
}

fn startup(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    let p = app.pal;
    let busy = app.set.autostart_job.is_some();
    let on = app.settings.autostart.unwrap_or(false);
    let mut toggle = false;
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Iniciar com o Windows").family(bold()));
                ui::faint(ui, &p, "Abre minimizado na barra de tarefas quando você entra no Windows, sem a animação de abertura.");
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui::switch(ui, &p, on, !busy).clicked() {
                    toggle = true;
                }
                if busy {
                    ui.spinner();
                }
            });
        });
        if !app.admin {
            ui::faint(ui, &p, "Sem o modo administrador ele abre em modo limitado ao ligar o PC.");
        }
    });
    if toggle {
        set_autostart(app, ctx, !on, false);
    }
}

// ---------------------------------------------------------------- Geral: Aparência

const LANGS: &[(&str, &str, &str)] = &[
    ("system", "System", "Windows language"),
    ("pt-BR", "Português", "Brasil"),
    ("en", "English", "United States"),
    ("es", "Español", "España"),
    ("de", "Deutsch", "Deutschland"),
    ("fr", "Français", "France"),
    ("ru", "Русский", "Россия"),
    ("ja", "日本語", "日本"),
    ("ko", "한국어", "대한민국"),
];

fn appearance(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    let p = app.pal;
    egui::Frame::new()
        .fill(p.surface)
        .stroke(egui::Stroke::new(1.0, p.border))
        .corner_radius(egui::CornerRadius::same(16))
        .inner_margin(egui::Margin::same(18))
        .shadow(ui::card_shadow(&p))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("🎨").size(14.0).color(p.text2));
                ui.label(RichText::new("Aparência").size(14.5).family(bold()));
            });
            ui.add_space(14.0);
            // ---- Tema
            sub_header(ui, &p, "☀", "Tema", "Escolha o tema de cores da interface.");
            ui.add_space(8.0);
            let current = match app.settings.theme {
                1 => 0,
                2 => 1,
                _ => 2,
            };
            let mut chosen = None;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for (i, (glyph, name)) in [("☀", "Claro"), ("☾", "Escuro"), ("🖵", "Sistema")].iter().enumerate() {
                    if theme_card(ui, &p, i, glyph, name, current == i) {
                        chosen = Some(i);
                    }
                }
            });
            if let Some(i) = chosen {
                app.settings.theme = [1, 2, 0][i];
                app.settings.save();
                app.apply_theme(ctx);
            }
            ui.add_space(18.0);
            // ---- Idioma
            sub_header(ui, &p, "文A", "Idioma", "Vale para todos os textos do app, e muda na hora.");
            ui.add_space(8.0);
            let cw = ((ui.available_width() - 20.0) / 3.0).min(220.0);
            let mut pick = None;
            for row in LANGS.chunks(3) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    for (code, name, region) in row {
                        if lang_card(ui, &p, cw, code, name, region, app.settings.language == *code) {
                            pick = Some(code.to_string());
                        }
                    }
                });
                ui.add_space(4.0);
            }
            if let Some(code) = pick {
                app.settings.language = code.clone();
                app.settings.save();
                if code != "pt-BR" && code != "system" {
                    app.toast(ctx, "Idioma salvo. Por enquanto os textos do Open Optimizer existem só em português.", true);
                }
            }
        });
}

fn sub_header(ui: &mut egui::Ui, p: &ui::Pal, glyph: &str, title: &str, hint: &str) {
    ui.horizontal(|ui| {
        ui::icon_tile(ui, glyph, p.text2, p.surface_hover, 30.0);
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.label(RichText::new(title).size(13.5).family(bold()));
            ui.label(RichText::new(hint).size(12.0).color(p.text3));
        });
    });
}

/// Radio mark used by the theme and language cards (filled primary check when selected).
fn radio(ui: &egui::Ui, p: &ui::Pal, c: egui::Pos2, on: f32) {
    let painter = ui.painter();
    if on > 0.0 {
        painter.circle_filled(c, 8.0, ui::lerp_color(p.surface, p.primary, on));
        painter.text(c, egui::Align2::CENTER_CENTER, "✔", egui::FontId::proportional(10.0), egui::Color32::WHITE.gamma_multiply(on));
    }
    if on < 1.0 {
        painter.circle_stroke(c, 7.5, egui::Stroke::new(1.2, p.border_strong.gamma_multiply(1.0 - on)));
    }
}

/// Theme card: a small drawn preview of the app (light, dark, or split for System) and a footer.
fn theme_card(ui: &mut egui::Ui, p: &ui::Pal, kind: usize, glyph: &str, name: &str, sel: bool) -> bool {
    let size = egui::vec2(132.0, 110.0);
    let (r, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let ctx = ui.ctx().clone();
    let hov = ctx.animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let on = ctx.animate_bool_with_time(resp.id.with("on"), sel, 0.18);
    let painter = ui.painter();
    let rad = egui::CornerRadius::same(8);
    painter.rect_filled(r, rad, p.surface_hover);
    let prev = egui::Rect::from_min_max(r.min, egui::pos2(r.right(), r.top() + 80.0));
    let light = |pp: &egui::Painter, area: egui::Rect| draw_mini(pp, area, egui::Color32::from_rgb(244, 246, 250), egui::Color32::WHITE, egui::Color32::from_rgb(210, 214, 222));
    let dark = |pp: &egui::Painter, area: egui::Rect| draw_mini(pp, area, egui::Color32::from_rgb(22, 24, 28), egui::Color32::from_rgb(40, 43, 50), egui::Color32::from_rgb(70, 75, 85));
    let top = egui::CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 };
    match kind {
        0 => light(painter, prev),
        1 => dark(painter, prev),
        _ => {
            light(painter, prev);
            // dark triangle over the lower-right half, like the original's "Sistema" card
            let tri = vec![prev.right_top(), prev.right_bottom(), prev.left_bottom()];
            painter.add(egui::Shape::convex_polygon(tri, egui::Color32::from_rgb(22, 24, 28), egui::Stroke::NONE));
            let inner = egui::Rect::from_min_max(prev.min + egui::vec2(48.0, 26.0), prev.max - egui::vec2(8.0, 8.0));
            painter.rect_filled(inner, egui::CornerRadius::same(5), egui::Color32::from_rgb(40, 43, 50));
        }
    }
    let _ = top;
    let fy = prev.bottom() + 15.0;
    painter.text(egui::pos2(r.left() + 14.0, fy), egui::Align2::CENTER_CENTER, glyph, egui::FontId::proportional(11.0), p.text2);
    painter.text(egui::pos2(r.left() + 26.0, fy), egui::Align2::LEFT_CENTER, name, egui::FontId::new(12.5, bold()), p.text);
    radio(ui, p, egui::pos2(r.right() - 16.0, fy), on);
    let stroke = if sel { egui::Stroke::new(1.5, p.primary) } else { egui::Stroke::new(1.0, ui::lerp_color(p.border, p.border_strong, hov)) };
    ui.painter().rect_stroke(r, rad, stroke, egui::StrokeKind::Inside);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn draw_mini(painter: &egui::Painter, area: egui::Rect, side: egui::Color32, main: egui::Color32, line: egui::Color32) {
    let top = egui::CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 };
    painter.rect_filled(area, top, side);
    let sidebar = egui::Rect::from_min_size(area.min, egui::vec2(36.0, area.height()));
    painter.circle_filled(sidebar.min + egui::vec2(10.0, 10.0), 2.5, line);
    for k in 0..4 {
        painter.rect_filled(egui::Rect::from_min_size(sidebar.min + egui::vec2(7.0, 20.0 + k as f32 * 9.0), egui::vec2(20.0, 3.0)), 1, line);
    }
    painter.rect_filled(egui::Rect::from_min_size(area.min + egui::vec2(48.0, 9.0), egui::vec2(30.0, 3.0)), 1, line);
    painter.rect_filled(egui::Rect::from_min_size(area.min + egui::vec2(48.0, 16.0), egui::vec2(20.0, 3.0)), 1, line);
    let inner = egui::Rect::from_min_max(area.min + egui::vec2(48.0, 26.0), area.max - egui::vec2(8.0, 8.0));
    painter.rect_filled(inner, egui::CornerRadius::same(5), main);
}

/// Language card: flag, name and region, radio on the right.
#[allow(clippy::too_many_arguments)]
fn lang_card(ui: &mut egui::Ui, p: &ui::Pal, w: f32, code: &str, name: &str, region: &str, sel: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(egui::vec2(w, 48.0), egui::Sense::click());
    let ctx = ui.ctx().clone();
    let hov = ctx.animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let on = ctx.animate_bool_with_time(resp.id.with("on"), sel, 0.18);
    let painter = ui.painter();
    let rad = egui::CornerRadius::same(8);
    painter.rect_filled(r, rad, if sel { p.primary_subtle.gamma_multiply(0.45) } else { p.surface_hover.gamma_multiply(0.4 + 0.6 * hov) });
    let flag = egui::Rect::from_center_size(egui::pos2(r.left() + 20.0, r.center().y), egui::vec2(18.0, 12.0));
    draw_flag(painter, flag, code, p);
    painter.text(egui::pos2(r.left() + 38.0, r.top() + 16.0), egui::Align2::LEFT_CENTER, name, egui::FontId::new(13.0, bold()), p.text);
    painter.text(egui::pos2(r.left() + 38.0, r.top() + 32.0), egui::Align2::LEFT_CENTER, region, egui::FontId::proportional(11.0), p.text3);
    radio(ui, p, egui::pos2(r.right() - 18.0, r.center().y), on);
    let stroke = if sel { egui::Stroke::new(1.5, p.primary) } else { egui::Stroke::new(1.0, ui::lerp_color(p.border, p.border_strong, hov)) };
    ui.painter().rect_stroke(r, rad, stroke, egui::StrokeKind::Inside);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Simple drawn flags (stripes and discs), no image files.
fn draw_flag(painter: &egui::Painter, f: egui::Rect, code: &str, p: &ui::Pal) {
    use egui::Color32 as C;
    let hstripes = |cols: &[C]| {
        let h = f.height() / cols.len() as f32;
        for (i, c) in cols.iter().enumerate() {
            painter.rect_filled(egui::Rect::from_min_size(f.min + egui::vec2(0.0, h * i as f32), egui::vec2(f.width(), h)), 0, *c);
        }
    };
    match code {
        "system" => {
            painter.circle_stroke(f.center(), 6.5, egui::Stroke::new(1.3, p.text2));
            painter.line_segment([f.center() - egui::vec2(6.5, 0.0), f.center() + egui::vec2(6.5, 0.0)], egui::Stroke::new(1.0, p.text2));
            painter.add(egui::Shape::ellipse_stroke(f.center(), egui::vec2(3.0, 6.5), egui::Stroke::new(1.0, p.text2)));
        }
        "pt-BR" => {
            painter.rect_filled(f, 1, C::from_rgb(0, 151, 57));
            let c = f.center();
            painter.add(egui::Shape::convex_polygon(
                vec![c + egui::vec2(0.0, -5.0), c + egui::vec2(7.5, 0.0), c + egui::vec2(0.0, 5.0), c + egui::vec2(-7.5, 0.0)],
                C::from_rgb(254, 221, 0),
                egui::Stroke::NONE,
            ));
            painter.circle_filled(c, 2.8, C::from_rgb(0, 39, 118));
        }
        "en" => {
            let n = 7;
            let h = f.height() / n as f32;
            for i in 0..n {
                let c = if i % 2 == 0 { C::from_rgb(178, 34, 52) } else { C::WHITE };
                painter.rect_filled(egui::Rect::from_min_size(f.min + egui::vec2(0.0, h * i as f32), egui::vec2(f.width(), h)), 0, c);
            }
            painter.rect_filled(egui::Rect::from_min_size(f.min, egui::vec2(8.0, h * 4.0)), 0, C::from_rgb(60, 59, 110));
        }
        "es" => {
            painter.rect_filled(f, 0, C::from_rgb(198, 11, 30));
            painter.rect_filled(egui::Rect::from_min_size(f.min + egui::vec2(0.0, 3.0), egui::vec2(f.width(), 6.0)), 0, C::from_rgb(255, 196, 0));
        }
        "de" => hstripes(&[C::from_rgb(20, 20, 20), C::from_rgb(221, 0, 0), C::from_rgb(255, 206, 0)]),
        "ru" => hstripes(&[C::WHITE, C::from_rgb(0, 57, 166), C::from_rgb(213, 43, 30)]),
        "fr" => {
            let w = f.width() / 3.0;
            for (i, c) in [C::from_rgb(0, 35, 149), C::WHITE, C::from_rgb(237, 41, 57)].iter().enumerate() {
                painter.rect_filled(egui::Rect::from_min_size(f.min + egui::vec2(w * i as f32, 0.0), egui::vec2(w, f.height())), 0, *c);
            }
        }
        "ja" => {
            painter.rect_filled(f, 0, C::WHITE);
            painter.circle_filled(f.center(), 3.6, C::from_rgb(188, 0, 45));
        }
        "ko" => {
            painter.rect_filled(f, 0, C::WHITE);
            painter.circle_filled(f.center(), 3.6, C::from_rgb(0, 71, 160));
            painter.add(egui::Shape::convex_polygon(
                (0..=12).map(|k| f.center() + egui::Vec2::angled(std::f32::consts::PI + k as f32 * std::f32::consts::PI / 12.0) * 3.6).collect(),
                C::from_rgb(205, 46, 58),
                egui::Stroke::NONE,
            ));
        }
        _ => {}
    }
}
