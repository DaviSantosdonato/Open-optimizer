//! Memória: real RAM use, live chart, "Liberar Memória" with before/after, and the biggest
//! consumers grouped by program.

use eframe::egui::{self, RichText};

use crate::app::{bold, take, App, ConfirmKind, Job, Modal};
use crate::ui;
use crate::win;

#[derive(Default)]
pub struct State {
    pub job: Option<Job<FreeResult>>,
    pub last: Option<FreeResult>,
}

pub struct FreeResult {
    pub before: u64,
    pub after: u64,
    pub trimmed: usize,
    pub purge: Result<(), String>,
}

pub const PROTECTED: &[&str] = &[
    "system", "registry", "smss.exe", "csrss.exe", "wininit.exe", "services.exe", "lsass.exe", "winlogon.exe", "svchost.exe", "dwm.exe",
    "fontdrvhost.exe", "memory compression", "secure system", "msmpeng.exe", "lsaiso.exe", "audiodg.exe", "sihost.exe", "ctfmon.exe",
    "explorer.exe", "taskhostw.exe", "runtimebroker.exe", "searchhost.exe", "startmenuexperiencehost.exe", "shellexperiencehost.exe",
    "system idle process", "spoolsv.exe", "wudfhost.exe", "conhost.exe", "open_optimizer.exe", "nissrv.exe", "securityhealthservice.exe",
];

pub fn is_protected(name: &str) -> bool {
    PROTECTED.contains(&name.to_lowercase().as_str())
}

pub fn poll(app: &mut App, ctx: &egui::Context) {
    if let Some(r) = take(&mut app.mem.job) {
        let freed = r.after.saturating_sub(r.before);
        app.live.freed_session += freed;
        app.toast(ctx, if freed > 0 { format!("{} liberados.", ui::fmt_bytes(freed)) } else { "Nenhuma memória adicional foi liberada.".into() }, true);
        app.mem.last = Some(r);
    }
}

pub fn free(app: &mut App, ctx: &egui::Context) {
    if app.mem.job.is_some() {
        return;
    }
    app.live.sys.refresh_memory();
    let before = app.live.sys.available_memory();
    let pids: Vec<u32> = app.live.sys.processes().keys().map(|p| p.as_u32()).collect();
    let admin = app.admin;
    app.mem.job = Some(Job::spawn(ctx, move || {
        let trimmed = win::empty_working_sets(&pids);
        let purge = if admin { win::purge_standby_list() } else { Err("precisa de administrador".into()) };
        std::thread::sleep(std::time::Duration::from_millis(600));
        let mut s = sysinfo::System::new().expect("sysinfo");
        s.refresh_memory();
        FreeResult { before, after: s.available_memory(), trimmed, purge }
    }));
}

/// Processes grouped by executable: (name, pids, memory bytes, cpu %).
pub fn grouped(app: &App) -> Vec<(String, Vec<u32>, u64, f32, String)> {
    use std::collections::HashMap;
    let mut m: HashMap<String, (Vec<u32>, u64, f32, String)> = HashMap::new();
    for (pid, pr) in app.live.sys.processes() {
        let name = pr.name().to_string_lossy().to_string();
        if name.is_empty() {
            continue;
        }
        let e = m.entry(name).or_insert_with(|| (vec![], 0, 0.0, String::new()));
        e.0.push(pid.as_u32());
        e.1 += pr.memory();
        e.2 += pr.cpu_usage();
        if e.3.is_empty() {
            if let Some(exe) = pr.exe() {
                e.3 = exe.display().to_string();
            }
        }
    }
    let threads = app.info.threads.max(1) as f32;
    let mut v: Vec<_> = m.into_iter().map(|(k, (p, mem, cpu, path))| (k, p, mem, cpu / threads, path)).collect();
    v.sort_by(|a, b| b.2.cmp(&a.2));
    v
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    ui::page_header(ui, &p, "Memória", "Uso real da RAM e ações para liberar memória, com o antes e o depois medidos.");
    let total = app.live.sys.total_memory();
    let used = app.live.sys.used_memory();
    let avail = app.live.sys.available_memory();
    let pct = app.live.mem_pct();
    let (pressure, color) = if pct < 60.0 { ("Tranquila", p.success) } else if pct < 80.0 { ("Moderada", p.warning) } else { ("Alta", p.danger) };
    ui::responsive_columns(ui, 2, 340.0, |ui, col| {
        if col == 0 {
        ui::card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui::ring(ui, &p, 130.0, pct / 100.0, color, &format!("{pct:.0}%"), "em uso");
                ui.vertical(|ui| {
                    ui::section_label(ui, &p, "Memória em uso");
                    ui.label(RichText::new(ui::fmt_bytes(used)).size(26.0).family(bold()));
                    ui.horizontal(|ui| {
                        ui::pill(ui, &format!("Pressão {pressure}"), color, color.gamma_multiply(0.18));
                    });
                    dash_kv(ui, &p, "Disponível", &ui::fmt_bytes(avail));
                    dash_kv(ui, &p, "Total", &ui::fmt_bytes(total));
                    dash_kv(ui, &p, "Liberados nesta sessão", &ui::fmt_bytes(app.live.freed_session));
                });
            });
            ui.add_space(6.0);
            ui::faint(ui, &p, "Últimos segundos, ao vivo");
            let mem: Vec<f32> = app.live.mem.iter().copied().collect();
            ui::sparkline(ui, &p, &mem, 100.0, p.chart5, 60.0);
        });
        } else {
        ui::card(ui, &p, |ui| {
            ui::title(ui, &p, "Liberar Memória");
            ui::muted(ui, &p, "Reduz a memória usada pelos programas abertos e libera o cache do sistema. Não fecha nada e não altera configurações.");
            ui.add_space(8.0);
            let running = app.mem.job.is_some();
            ui.horizontal(|ui| {
                if ui::primary_btn(ui, &p, if running { "Liberando memória…" } else { "Liberar Memória" }, !running).clicked() {
                    let ctx = ui.ctx().clone();
                    free(app, &ctx);
                }
                if running {
                    ui.spinner();
                }
            });
            ui.add_space(8.0);
            step(ui, &p, "Reduzir memória em uso", "Libera memória sem fechar nada");
            step(ui, &p, "Liberar cache do sistema", if app.admin { "Esvazia a lista de espera (standby)" } else { "Precisa do modo administrador" });
            if let Some(r) = &app.mem.last {
                ui.add_space(6.0);
                ui.separator();
                let freed = r.after.saturating_sub(r.before);
                ui.label(RichText::new(if freed > 0 { format!("{} liberados", ui::fmt_bytes(freed)) } else { "Nenhuma memória adicional foi liberada.".into() }).size(16.0).family(bold()).color(p.success_ink));
                ui::faint(ui, &p, &format!("Disponível: {} → {} · {} programas aliviados", ui::fmt_bytes(r.before), ui::fmt_bytes(r.after), r.trimmed));
                if let Err(e) = &r.purge {
                    ui::faint(ui, &p, &format!("Cache do sistema não liberado ({e}). A memória em uso ainda foi reduzida."));
                }
            }
        });
        }
    });
    ui.add_space(12.0);
    let groups = grouped(app);
    let total_mem: u64 = groups.iter().map(|g| g.2).sum();
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::title(ui, &p, "Consumidores de memória");
            ui::pill(ui, "● Ao vivo", p.success_ink, p.success_subtle);
        });
        ui::faint(ui, &p, &format!("{} programas, {} no total. Processos agrupados por executável, ordenados pelo maior uso.", groups.len(), ui::fmt_bytes(total_mem)));
        ui.add_space(6.0);
        let mut kill: Option<(Vec<u32>, String)> = None;
        for (name, pids, mem, _cpu, _path) in groups.iter().take(14) {
            ui.horizontal(|ui| {
                ui.add_sized([230.0, 20.0], egui::Label::new(RichText::new(name).family(bold())).truncate());
                ui::faint(ui, &p, &format!("{} processo(s)", pids.len()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if is_protected(name) {
                        ui::pill(ui, "Sistema", p.text3, p.bg2);
                    } else if ui.small_button("Encerrar").clicked() {
                        kill = Some((pids.clone(), name.clone()));
                    }
                    ui.label(RichText::new(ui::fmt_bytes(*mem)).family(bold()));
                    let share = if total > 0 { *mem as f32 / total as f32 } else { 0.0 };
                    ui::faint(ui, &p, &format!("{:.1}% da RAM", share * 100.0));
                });
            });
            let share = if total > 0 { *mem as f32 / total as f32 } else { 0.0 };
            ui::progress(ui, &p, (share * 4.0).min(1.0), p.chart5, 4.0);
        }
        if let Some((pids, name)) = kill {
            app.modal = Some(Modal::Confirm {
                title: format!("Encerrar {name}?"),
                body: format!("Isso fecha imediatamente todos os processos de {name}. Qualquer trabalho não salvo nesse aplicativo será perdido."),
                action: "Encerrar processo".into(),
                kind: ConfirmKind::KillProcess(pids, name),
            });
        }
    });
}

fn dash_kv(ui: &mut egui::Ui, p: &ui::Pal, k: &str, v: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(k).size(13.0).color(p.text3));
        ui.label(RichText::new(v).size(13.0).family(bold()));
    });
}

fn step(ui: &mut egui::Ui, p: &ui::Pal, t: &str, h: &str) {
    ui.horizontal(|ui| {
        ui::icon_tile(ui, "✔", p.success_ink, p.success_subtle, 26.0);
        ui.vertical(|ui| {
            ui.label(RichText::new(t).family(bold()));
            ui::faint(ui, p, h);
        });
    });
}
