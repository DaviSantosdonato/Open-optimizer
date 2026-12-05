//! Apps: installed programs grouped by kind, their caches, uninstall, and what starts with
//! Windows (toggled through Windows' own StartupApproved list, reversible in the history).

use std::collections::HashMap;

use eframe::egui::{self, RichText};

use crate::app::{bold, take, App, Job};
use crate::catalog::Hive;
use crate::engine::{self, Backup, HiveS, History};
use crate::pages::cleanup;
use crate::ui;
use crate::win::{self, RegData};

#[derive(Clone)]
pub struct InstalledApp {
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub location: String,
    pub uninstall: String,
    pub size: u64,
    pub section: &'static str,
    pub cache: Vec<String>,
}

#[derive(Clone)]
pub struct StartupItem {
    pub name: String,
    pub command: String,
    pub hive: Hive,
    pub approved_path: String,
    pub enabled: bool,
    pub source: &'static str,
}

#[derive(Default)]
pub struct State {
    pub apps: Vec<InstalledApp>,
    pub startup: Vec<StartupItem>,
    pub job: Option<Job<(Vec<InstalledApp>, Vec<StartupItem>)>>,
    pub cache_sizes: HashMap<String, u64>,
    pub cache_job: Option<Job<HashMap<String, u64>>>,
    pub clean_job: Option<Job<u64>>,
    pub search: String,
    pub section: usize,
    pub loaded: bool,
}

impl State {
    pub fn startup_count(&self) -> usize {
        self.startup.iter().filter(|s| s.enabled).count()
    }
}

const SECTIONS: &[(&str, &str)] = &[
    ("browsers", "Navegadores"),
    ("communication", "Comunicação"),
    ("cloud-sync", "Sincronização na nuvem"),
    ("game-launchers", "Lançadores de jogos"),
    ("gpu-hardware", "Placa de vídeo e hardware"),
    ("media-tools", "Mídia e ferramentas"),
    ("other", "Outros"),
];

fn classify(name: &str) -> (&'static str, Vec<String>) {
    let n = name.to_lowercase();
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let roaming = std::env::var("APPDATA").unwrap_or_default();
    let c = |v: &[&str]| v.iter().map(|s| s.replace("{L}", &local).replace("{R}", &roaming)).collect::<Vec<_>>();
    let table: &[(&str, &str, &[&str])] = &[
        ("google chrome", "browsers", &[r"{L}\Google\Chrome\User Data\Default\Cache", r"{L}\Google\Chrome\User Data\Default\Code Cache"]),
        ("microsoft edge", "browsers", &[r"{L}\Microsoft\Edge\User Data\Default\Cache", r"{L}\Microsoft\Edge\User Data\Default\Code Cache"]),
        ("brave", "browsers", &[r"{L}\BraveSoftware\Brave-Browser\User Data\Default\Cache"]),
        ("firefox", "browsers", &[]),
        ("opera", "browsers", &[r"{L}\Opera Software\Opera Stable\Cache"]),
        ("vivaldi", "browsers", &[r"{L}\Vivaldi\User Data\Default\Cache"]),
        ("discord", "communication", &[r"{R}\discord\Cache", r"{R}\discord\Code Cache"]),
        ("teams", "communication", &[]),
        ("slack", "communication", &[r"{R}\Slack\Cache"]),
        ("whatsapp", "communication", &[]),
        ("telegram", "communication", &[]),
        ("zoom", "communication", &[]),
        ("skype", "communication", &[]),
        ("onedrive", "cloud-sync", &[]),
        ("dropbox", "cloud-sync", &[]),
        ("google drive", "cloud-sync", &[]),
        ("icloud", "cloud-sync", &[]),
        ("steam", "game-launchers", &[r"{L}\Steam\htmlcache"]),
        ("epic games", "game-launchers", &[r"{L}\EpicGamesLauncher\Saved\webcache"]),
        ("battle.net", "game-launchers", &[]),
        ("ubisoft", "game-launchers", &[]),
        ("ea app", "game-launchers", &[]),
        ("gog galaxy", "game-launchers", &[r"{L}\GOG.com\Galaxy\webcache"]),
        ("riot", "game-launchers", &[]),
        ("nvidia", "gpu-hardware", &[r"{L}\NVIDIA\DXCache", r"{L}\NVIDIA\GLCache"]),
        ("amd", "gpu-hardware", &[r"{L}\AMD\DxCache"]),
        ("radeon", "gpu-hardware", &[]),
        ("intel", "gpu-hardware", &[]),
        ("msi afterburner", "gpu-hardware", &[]),
        ("logitech", "gpu-hardware", &[]),
        ("razer", "gpu-hardware", &[]),
        ("corsair", "gpu-hardware", &[]),
        ("spotify", "media-tools", &[r"{L}\Spotify\Data"]),
        ("vlc", "media-tools", &[]),
        ("obs studio", "media-tools", &[]),
        ("adobe", "media-tools", &[]),
        ("visual studio code", "media-tools", &[r"{R}\Code\Cache", r"{R}\Code\CachedData"]),
        ("7-zip", "media-tools", &[]),
        ("winrar", "media-tools", &[]),
    ];
    for (k, s, caches) in table {
        if n.contains(k) {
            return (s, c(caches));
        }
    }
    ("other", vec![])
}

pub fn read_installed() -> Vec<InstalledApp> {
    let mut out: Vec<InstalledApp> = vec![];
    let roots = [
        (Hive::Hklm, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
        (Hive::Hklm, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
        (Hive::Hkcu, r"Software\Microsoft\Windows\CurrentVersion\Uninstall"),
    ];
    for (h, root) in roots {
        for k in win::subkeys(h, root) {
            let p = format!(r"{root}\{k}");
            let Some(name) = win::reg_string(h, &p, "DisplayName") else { continue };
            if name.trim().is_empty() || matches!(win::reg_read(h, &p, "SystemComponent"), Some(RegData::Dw(1))) {
                continue;
            }
            if name.starts_with("KB") || name.contains("Update for") || name.contains("Redistributable") || name.contains("Runtime -") {
                continue;
            }
            if out.iter().any(|a| a.name == name) {
                continue;
            }
            let (section, cache) = classify(&name);
            out.push(InstalledApp {
                publisher: win::reg_string(h, &p, "Publisher").unwrap_or_default(),
                version: win::reg_string(h, &p, "DisplayVersion").unwrap_or_default(),
                location: win::reg_string(h, &p, "InstallLocation").unwrap_or_default(),
                uninstall: win::reg_string(h, &p, "UninstallString").unwrap_or_default(),
                size: match win::reg_read(h, &p, "EstimatedSize") {
                    Some(RegData::Dw(kb)) => kb as u64 * 1024,
                    _ => 0,
                },
                name,
                section,
                cache,
            });
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

pub fn read_startup() -> Vec<StartupItem> {
    let mut v = vec![];
    for (h, src) in [(Hive::Hkcu, "Usuário"), (Hive::Hklm, "Todos os usuários")] {
        let run = r"Software\Microsoft\Windows\CurrentVersion\Run";
        let approved = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
        for (name, cmd) in win::values(h, run) {
            if name.is_empty() {
                continue;
            }
            let enabled = match win::reg_read(h, approved, &name) {
                Some(RegData::Bin(b)) => b.first().map(|x| x % 2 == 0).unwrap_or(true),
                _ => true,
            };
            v.push(StartupItem { name, command: cmd, hive: h, approved_path: approved.into(), enabled, source: src });
        }
    }
    let folder = format!(r"{}\Microsoft\Windows\Start Menu\Programs\Startup", std::env::var("APPDATA").unwrap_or_default());
    if let Ok(rd) = std::fs::read_dir(&folder) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let approved = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder";
            let enabled = match win::reg_read(Hive::Hkcu, approved, &n) {
                Some(RegData::Bin(b)) => b.first().map(|x| x % 2 == 0).unwrap_or(true),
                _ => true,
            };
            v.push(StartupItem { name: n, command: e.path().display().to_string(), hive: Hive::Hkcu, approved_path: approved.into(), enabled, source: "Pasta Inicializar" });
        }
    }
    v
}

pub fn start_scan(app: &mut App, ctx: &egui::Context) {
    if app.apps.job.is_some() {
        return;
    }
    app.apps.job = Some(Job::spawn(ctx, || (read_installed(), read_startup())));
}

pub fn poll(app: &mut App, ctx: &egui::Context) {
    if !app.apps.loaded && app.apps.job.is_none() {
        start_scan(app, ctx);
    }
    if let Some((a, s)) = take(&mut app.apps.job) {
        app.apps.apps = a;
        app.apps.startup = s;
        app.apps.loaded = true;
        let list: Vec<(String, Vec<String>)> = app.apps.apps.iter().filter(|a| !a.cache.is_empty()).map(|a| (a.name.clone(), a.cache.clone())).collect();
        app.apps.cache_job = Some(Job::spawn(ctx, move || {
            list.into_iter()
                .map(|(n, paths)| (n, paths.iter().map(|p| cleanup::dir_size(std::path::Path::new(p), None).0).sum()))
                .collect()
        }));
    }
    if let Some(m) = take(&mut app.apps.cache_job) {
        app.apps.cache_sizes = m;
    }
    if let Some(freed) = take(&mut app.apps.clean_job) {
        app.toast(ctx, format!("{} de cache liberados.", ui::fmt_bytes(freed)), true);
        app.apps.loaded = false;
    }
}

fn clean_caches(app: &mut App, ctx: &egui::Context, paths: Vec<String>) {
    app.apps.clean_job = Some(Job::spawn(ctx, move || {
        paths.iter().map(|p| cleanup::clean_dir(std::path::Path::new(p), std::time::Duration::ZERO, None)).sum()
    }));
}

fn set_startup(app: &mut App, ctx: &egui::Context, idx: usize, enable: bool) {
    let Some(it) = app.apps.startup.get(idx).cloned() else { return };
    let prev = win::reg_read(it.hive, &it.approved_path, &it.name);
    let mut bytes = vec![0u8; 12];
    bytes[0] = if enable { 2 } else { 3 };
    match win::reg_write(it.hive, &it.approved_path, &it.name, &RegData::Bin(bytes)) {
        Ok(()) => {
            let mut hist = History::load();
            engine::record(
                &mut hist,
                &format!("startup:{}", it.name),
                &format!("Inicialização: {} {}", if enable { "ligar" } else { "desligar" }, it.name),
                "startup",
                vec![Backup::Reg { hive: HiveS::from(it.hive), path: it.approved_path.clone(), name: it.name.clone(), prev }],
            );
            app.history = hist;
            app.apps.startup[idx].enabled = enable;
            app.toast(ctx, format!("{} {} na inicialização.", it.name, if enable { "ligado" } else { "desligado" }), true);
        }
        Err(e) => app.toast(ctx, e, false),
    }
}

pub fn startup_card(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::title(ui, &p, "Inicialização");
            ui::pill(ui, &format!("{} ativos", app.apps.startup_count()), p.text2, p.bg2);
        });
        ui::faint(ui, &p, "Programas que abrem junto com o Windows. Desligar não desinstala nada e pode ser desfeito no Histórico.");
        if !app.apps.loaded {
            ui.spinner();
        }
        let mut toggle = None;
        for (i, s) in app.apps.startup.iter().enumerate() {
            ui.separator();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - 70.0).max(200.0));
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&s.name).family(bold()));
                        ui::pill(ui, s.source, p.text3, p.bg2);
                    });
                    ui.add(egui::Label::new(RichText::new(&s.command).size(12.0).color(p.text3)).truncate());
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let admin_needed = s.hive == Hive::Hklm && !app.admin;
                    if ui::switch(ui, &p, s.enabled, !admin_needed).on_hover_text(if admin_needed { "Precisa de administrador" } else { "" }).clicked() {
                        toggle = Some((i, !s.enabled));
                    }
                });
            });
        }
        if let Some((i, en)) = toggle {
            set_startup(app, &ctx, i, en);
        }
    });
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    ui::page_header(ui, &p, "Apps", "Seus apps, bem ajustados: inicialização, cache e desinstalação em um só lugar.");
    let total_cache: u64 = app.apps.cache_sizes.values().sum();
    let with_cache: Vec<String> = app.apps.apps.iter().filter(|a| app.apps.cache_sizes.get(&a.name).copied().unwrap_or(0) > 0).flat_map(|a| a.cache.clone()).collect();
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::stat_tile(ui, &p, "Instalados", &app.apps.apps.len().to_string(), p.text);
            ui::stat_tile(ui, &p, "Na inicialização", &app.apps.startup_count().to_string(), p.warning_ink);
            ui::stat_tile(ui, &p, "Cache dos apps", &ui::fmt_bytes(total_cache), p.primary_ink);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let running = app.apps.clean_job.is_some();
                if ui::primary_btn(ui, &p, if running { "Limpando…" } else { "Limpar cache dos apps" }, !running && !with_cache.is_empty()).clicked() {
                    clean_caches(app, &ctx, with_cache.clone());
                }
                if ui::ghost_btn(ui, &p, "Atualizar", app.apps.job.is_none()).clicked() {
                    app.apps.loaded = false;
                }
            });
        });
    });
    ui.add_space(12.0);
    startup_card(app, ui);
    ui.add_space(12.0);

    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::title(ui, &p, "Seus aplicativos");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui::search_box(ui, &p, &mut app.apps.search, "Buscar aplicativo…", 200.0);
            });
        });
        let mut labels = vec!["Todos"];
        labels.extend(SECTIONS.iter().map(|s| s.1));
        ui::chips(ui, &p, &mut app.apps.section, &labels);
        ui.add_space(4.0);
        let q = app.apps.search.to_lowercase();
        let sec = if app.apps.section == 0 { None } else { Some(SECTIONS[app.apps.section - 1].0) };
        let list: Vec<InstalledApp> = app
            .apps
            .apps
            .iter()
            .filter(|a| q.is_empty() || a.name.to_lowercase().contains(&q) || a.publisher.to_lowercase().contains(&q))
            .filter(|a| sec.is_none_or(|s| a.section == s))
            .cloned()
            .collect();
        if list.is_empty() {
            ui::muted(ui, &p, if app.apps.loaded { "Nenhum aplicativo nesta seleção." } else { "Lendo os programas instalados…" });
        }
        let mut clean = None;
        for a in list.iter().take(150) {
            ui.separator();
            ui.horizontal(|ui| {
                let letter = a.name.chars().next().unwrap_or('?').to_uppercase().to_string();
                ui::icon_tile(ui, &letter, p.primary_ink, p.primary_subtle, 32.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(&a.name).family(bold()));
                    let mut meta = vec![];
                    if !a.publisher.is_empty() {
                        meta.push(a.publisher.clone());
                    }
                    if !a.version.is_empty() {
                        meta.push(format!("v{}", a.version));
                    }
                    if a.size > 0 {
                        meta.push(ui::fmt_bytes(a.size));
                    }
                    ui::faint(ui, &p, &meta.join(" · "));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !a.uninstall.is_empty() && ui.small_button("Desinstalar").clicked() {
                        let cmd = a.uninstall.clone();
                        let _ = std::process::Command::new("cmd.exe").args(["/c", "start", "", "/b"]).arg(&cmd).spawn().or_else(|_| std::process::Command::new("cmd.exe").args(["/c", &cmd]).spawn());
                    }
                    if !a.location.is_empty() && ui.small_button("📂").on_hover_text("Abrir local").clicked() {
                        win::open_path(&a.location);
                    }
                    if let Some(sz) = app.apps.cache_sizes.get(&a.name) {
                        if *sz > 0 {
                            if ui.small_button("Limpar cache").clicked() {
                                clean = Some(a.cache.clone());
                            }
                            ui::faint(ui, &p, &format!("{} em cache", ui::fmt_bytes(*sz)));
                        } else {
                            ui::pill(ui, "Tudo limpo", p.success_ink, p.success_subtle);
                        }
                    }
                });
            });
        }
        if let Some(c) = clean {
            clean_caches(app, &ctx, c);
        }
    });
}
