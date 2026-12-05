//! Game Boost: finds installed games (Steam, Epic, your own) and applies per-game settings:
//! high-performance GPU, high CPU priority and no fullscreen optimizations. Plus the game
//! saturation presets.

use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};

use crate::app::{bold, take, App, Job};
use crate::catalog::Hive;
use crate::engine::{self, Backup, HiveS, History};
use crate::pages::tweaks;
use crate::ui;
use crate::win::{self, RegData};

#[derive(Clone)]
pub struct Game {
    pub name: String,
    pub exe: String,
    pub source: &'static str,
}

#[derive(Default)]
pub struct State {
    pub tab: usize,
    pub games: Vec<Game>,
    pub job: Option<Job<Vec<Game>>>,
    pub loaded: bool,
    pub new_path: String,
}

const GPU_PREF: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";
const LAYERS: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
fn ifeo(exe: &str) -> String {
    let file = Path::new(exe).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    format!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\{file}\PerfOptions")
}

fn biggest_exe(dir: &Path) -> Option<PathBuf> {
    let mut best: Option<(u64, PathBuf)> = None;
    let mut stack = vec![(dir.to_path_buf(), 0)];
    let bad = ["unins", "crash", "setup", "redist", "vc_redist", "dxsetup", "launcher_helper", "uploader", "report", "easyanticheat", "be_service", "updater"];
    while let Some((d, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let path = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() && depth < 3 {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if !n.contains("redist") && !n.contains("_commonredist") && !n.contains("support") {
                    stack.push((path, depth + 1));
                }
            } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")) {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if bad.iter().any(|b| n.contains(b)) {
                    continue;
                }
                let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                if best.as_ref().is_none_or(|(l, _)| len > *l) {
                    best = Some((len, path));
                }
            }
        }
    }
    best.map(|b| b.1)
}

fn vdf_values<'a>(text: &'a str, key: &str) -> Vec<&'a str> {
    let needle = format!("\"{key}\"");
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            if l.starts_with(&needle) {
                let rest = l[needle.len()..].trim();
                rest.strip_prefix('"').and_then(|r| r.strip_suffix('"'))
            } else {
                None
            }
        })
        .collect()
}

pub fn detect(custom: Vec<String>) -> Vec<Game> {
    let mut out = vec![];
    // Steam
    let steam = win::reg_string(Hive::Hkcu, r"Software\Valve\Steam", "SteamPath").unwrap_or_default().replace('/', "\\");
    if !steam.is_empty() {
        let mut libs = vec![steam.clone()];
        if let Ok(t) = std::fs::read_to_string(format!(r"{steam}\steamapps\libraryfolders.vdf")) {
            for p in vdf_values(&t, "path") {
                libs.push(p.replace("\\\\", "\\"));
            }
        }
        libs.dedup();
        for lib in libs {
            let apps = format!(r"{lib}\steamapps");
            let Ok(rd) = std::fs::read_dir(&apps) else { continue };
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if !n.starts_with("appmanifest_") {
                    continue;
                }
                let Ok(t) = std::fs::read_to_string(e.path()) else { continue };
                let name = vdf_values(&t, "name").first().map(|s| s.to_string()).unwrap_or_default();
                let dir = vdf_values(&t, "installdir").first().map(|s| s.to_string()).unwrap_or_default();
                if name.is_empty() || name.contains("Steamworks") || name.contains("Redistributable") || name.contains("Proton") {
                    continue;
                }
                if let Some(exe) = biggest_exe(Path::new(&format!(r"{apps}\common\{dir}"))) {
                    out.push(Game { name, exe: exe.display().to_string(), source: "Steam" });
                }
            }
        }
    }
    // Epic
    let pd = std::env::var("ProgramData").unwrap_or_default();
    if let Ok(rd) = std::fs::read_dir(format!(r"{pd}\Epic\EpicGamesLauncher\Data\Manifests")) {
        for e in rd.flatten() {
            if !e.path().extension().is_some_and(|x| x == "item") {
                continue;
            }
            let Ok(t) = std::fs::read_to_string(e.path()) else { continue };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) else { continue };
            let name = v["DisplayName"].as_str().unwrap_or("").to_string();
            let loc = v["InstallLocation"].as_str().unwrap_or("");
            let exe = v["LaunchExecutable"].as_str().unwrap_or("");
            if name.is_empty() || exe.is_empty() {
                continue;
            }
            out.push(Game { name, exe: format!(r"{loc}\{exe}").replace('/', "\\"), source: "Epic" });
        }
    }
    for c in custom {
        let name = Path::new(&c).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or(c.clone());
        out.push(Game { name, exe: c, source: "Adicionado por você" });
    }
    out.sort_by_key(|g| g.name.to_lowercase());
    out.dedup_by(|a, b| a.exe.eq_ignore_ascii_case(&b.exe));
    out
}

pub fn poll(app: &mut App, ctx: &egui::Context) {
    if app.page == crate::app::Page::Games && !app.games.loaded && app.games.job.is_none() {
        let custom = app.settings.custom_games.clone();
        app.games.job = Some(Job::spawn(ctx, move || detect(custom)));
    }
    if let Some(g) = take(&mut app.games.job) {
        app.games.games = g;
        app.games.loaded = true;
    }
}

fn opt_state(exe: &str) -> (bool, bool, bool) {
    let gpu = matches!(win::reg_read(Hive::Hkcu, GPU_PREF, exe), Some(RegData::Sz(s)) if s.contains("GpuPreference=2"));
    let prio = matches!(win::reg_read(Hive::Hklm, &ifeo(exe), "CpuPriorityClass"), Some(RegData::Dw(3)));
    let fso = matches!(win::reg_read(Hive::Hkcu, LAYERS, exe), Some(RegData::Sz(s)) if s.contains("DISABLEDXMAXIMIZEDWINDOWEDMODE"));
    (gpu, prio, fso)
}

/// Turn one per-game setting on or off, recording the previous value.
fn set_opt(app: &mut App, ctx: &egui::Context, g: &Game, which: usize, on: bool) {
    let (hive, path, name, val): (Hive, String, String, RegData) = match which {
        0 => (Hive::Hkcu, GPU_PREF.into(), g.exe.clone(), RegData::Sz("GpuPreference=2;".into())),
        1 => (Hive::Hklm, ifeo(&g.exe), "CpuPriorityClass".into(), RegData::Dw(3)),
        _ => (Hive::Hkcu, LAYERS.into(), g.exe.clone(), RegData::Sz("~ DISABLEDXMAXIMIZEDWINDOWEDMODE".into())),
    };
    let label = ["GPU de alto desempenho", "Prioridade alta", "Sem otimizações de tela cheia"][which];
    let id = format!("game:{which}:{}", g.exe);
    let mut hist = History::load();
    let r = if on {
        let prev = win::reg_read(hive, &path, &name);
        let r = win::reg_write(hive, &path, &name, &val);
        if r.is_ok() {
            engine::record(&mut hist, &id, &format!("{}: {label}", g.name), "game", vec![Backup::Reg { hive: HiveS::from(hive), path: path.clone(), name: name.clone(), prev }]);
        }
        r
    } else if let Some(i) = hist.active_for(&id) {
        engine::revert_entry(i, &mut hist)
    } else {
        win::reg_delete(hive, &path, &name)
    };
    app.history = hist;
    match r {
        Ok(()) => app.toast(ctx, format!("{}: {label} {}.", g.name, if on { "ativado" } else { "desativado" }), true),
        Err(e) => app.toast(ctx, e, false),
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    ui::page_header(ui, &p, "Game Boost", "Ajustes por jogo e um modo de jogo que deixa o Windows trabalhar para ele.");
    ui::segmented(ui, &p, &mut app.games.tab, &["Game Mode", "Saturação"]);
    ui.add_space(12.0);
    if app.games.tab == 1 {
        vibrance(app, ui);
        return;
    }
    let ids: Vec<&str> = app.tweaks.iter().filter(|t| t.cat == "gaming").map(|t| t.id).collect();
    tweaks::group_card(app, ui, "Game Mode do Windows", "Game Bar, Modo Jogo, prioridade e serviços do Xbox.", &ids);
    ui.add_space(12.0);
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::title(ui, &p, "Jogos");
            ui::pill(ui, &format!("{} encontrados", app.games.games.len()), p.text2, p.bg2);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui::ghost_btn(ui, &p, "Procurar de novo", app.games.job.is_none()).clicked() {
                    app.games.loaded = false;
                }
                if app.games.job.is_some() {
                    ui.spinner();
                }
            });
        });
        ui::faint(ui, &p, "Steam e Epic são detectados sozinhos. Cada ajuste guarda o valor anterior no Histórico.");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut app.games.new_path).hint_text(r"Caminho do .exe de um jogo, ex.: C:\Jogos\Jogo\jogo.exe").desired_width(420.0));
            let valid = app.games.new_path.to_lowercase().ends_with(".exe") && Path::new(app.games.new_path.trim()).exists();
            if ui.add_enabled(valid, egui::Button::new("Adicionar jogo")).clicked() {
                app.settings.custom_games.push(app.games.new_path.trim().to_string());
                app.settings.save();
                app.games.new_path.clear();
                app.games.loaded = false;
            }
        });
        if app.games.loaded && app.games.games.is_empty() {
            ui::muted(ui, &p, "Nenhum jogo encontrado. Adicione o executável do seu jogo acima.");
        }
        let mut action = None;
        let mut remove = None;
        for g in &app.games.games {
            ui.separator();
            let (gpu, prio, fso) = opt_state(&g.exe);
            ui.horizontal(|ui| {
                ui::icon_tile(ui, "🎮", p.booster, p.primary_subtle, 34.0);
                ui.vertical(|ui| {
                    ui.set_width(300.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&g.name).family(bold()));
                        ui::pill(ui, g.source, p.text3, p.bg2);
                    });
                    ui.add(egui::Label::new(RichText::new(&g.exe).size(11.5).color(p.text3)).truncate());
                });
                for (i, (label, on)) in [("GPU dedicada", gpu), ("Prioridade alta", prio), ("Sem otim. tela cheia", fso)].iter().enumerate() {
                    ui.vertical(|ui| {
                        ui::faint(ui, &p, label);
                        let enabled = i != 1 || app.admin;
                        if ui::switch(ui, &p, *on, enabled).on_hover_text(if enabled { "" } else { "Precisa de administrador" }).clicked() {
                            action = Some((g.clone(), i, !on));
                        }
                    });
                    ui.add_space(10.0);
                }
                if g.source == "Adicionado por você" && ui.small_button("Remover").clicked() {
                    remove = Some(g.exe.clone());
                }
            });
        }
        if let Some((g, i, on)) = action {
            set_opt(app, &ctx, &g, i, on);
        }
        if let Some(r) = remove {
            app.settings.custom_games.retain(|c| c != &r);
            app.settings.save();
            app.games.loaded = false;
        }
    });
}

fn vibrance(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let gpu = app.info.gpu.to_lowercase();
    let vendor = if gpu.contains("nvidia") { Some("NVIDIA") } else if gpu.contains("amd") || gpu.contains("radeon") { Some("AMD") } else { None };
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui::title(ui, &p, "Saturação do jogo");
                ui::faint(ui, &p, "Cores mais vivas no monitor do jogo, só enquanto você joga. Ao sair, tudo volta ao original.");
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui::switch(ui, &p, app.settings.vibrance_on, vendor.is_some()).clicked() {
                    app.settings.vibrance_on = !app.settings.vibrance_on;
                    app.settings.save();
                }
                ui::faint(ui, &p, "Saturação no Game Mode");
            });
        });
        ui.horizontal(|ui| {
            match vendor {
                Some(v) => ui::pill(ui, &format!("Driver {v}"), p.success_ink, p.success_subtle),
                None => ui::pill(ui, "Indisponível", p.text3, p.bg2),
            };
            let st = if vendor.is_none() { "Requer placa NVIDIA ou AMD com o driver do fabricante instalado." } else if app.settings.vibrance_on { "Aguardando Game Mode: abra um jogo da lista e deixe em primeiro plano." } else { "Desligada" };
            ui::faint(ui, &p, st);
        });
        ui.add_space(8.0);
        ui::section_label(ui, &p, "Intensidade");
        let presets = [("Sutil", "Realce leve", 0.15), ("Equilibrado", "Para a maioria", 0.35), ("Vivo", "Cores fortes", 0.6), ("Intenso", "Máximo do driver", 0.9)];
        ui.columns(4, |cols| {
            for (i, (n, h, _)) in presets.iter().enumerate() {
                let sel = app.settings.vibrance_level as usize == i;
                let fill = if sel { p.primary_subtle } else { p.bg2 };
                let r = egui::Frame::new()
                    .fill(fill)
                    .stroke(egui::Stroke::new(1.0, if sel { p.primary } else { p.border }))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(egui::Margin::same(10))
                    .show(&mut cols[i], |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(*n).family(bold()));
                        ui::faint(ui, &p, h);
                    })
                    .response;
                if cols[i].interact(r.rect, cols[i].scope_id().with(("vib", i)), egui::Sense::click()).clicked() {
                    app.settings.vibrance_level = i as u32;
                    app.settings.save();
                }
            }
        });
        ui.add_space(8.0);
        // before / after preview
        let level = presets[app.settings.vibrance_level.min(3) as usize].2;
        ui.columns(2, |cols| {
            for (i, (label, sat)) in [("Antes", 0.0f32), ("Depois", level)].iter().enumerate() {
                cols[i].label(RichText::new(*label).family(bold()));
                let w = cols[i].available_width();
                let (rect, _) = cols[i].allocate_exact_size(egui::vec2(w, 90.0), egui::Sense::hover());
                let base = [(200, 70, 60), (230, 170, 60), (70, 160, 90), (60, 120, 210), (150, 80, 190)];
                let bw = rect.width() / base.len() as f32;
                for (k, (r, g, b)) in base.iter().enumerate() {
                    let avg = (*r as f32 + *g as f32 + *b as f32) / 3.0;
                    let f = |c: i32| (avg + (c as f32 - avg) * (1.0 + sat)).clamp(0.0, 255.0) as u8;
                    let rr = egui::Rect::from_min_size(rect.left_top() + egui::vec2(bw * k as f32, 0.0), egui::vec2(bw, rect.height()));
                    cols[i].painter().rect_filled(rr, 0, egui::Color32::from_rgb(f(*r), f(*g), f(*b)));
                }
            }
        });
        ui::faint(ui, &p, "Prévia ilustrativa. O resultado real depende do seu monitor.");
    });
}
