//! The window: sidebar, pages, background jobs, toasts and the screenshot mode.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, RichText, Sense, Stroke, Vec2};
use serde::{Deserialize, Serialize};
use sysinfo::{Disks, ProcessesToUpdate, System};

use crate::catalog::{self, Risk, Tweak};
use crate::engine::{self, History, Report, TState};
use crate::pages;
use crate::ui::{self, Pal};
use crate::win;

// ---------------------------------------------------------------- jobs

pub struct Job<T> {
    rx: Receiver<T>,
}

impl<T: Send + 'static> Job<T> {
    pub fn spawn(ctx: &egui::Context, f: impl FnOnce() -> T + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f());
            c.request_repaint();
        });
        Job { rx }
    }
    pub fn poll(&mut self) -> Option<T> {
        self.rx.try_recv().ok()
    }
}

/// Poll an optional job; returns the value once and clears the slot.
pub fn take<T: Send + 'static>(slot: &mut Option<Job<T>>) -> Option<T> {
    let v = slot.as_mut().and_then(|j| j.poll());
    if v.is_some() {
        *slot = None;
    }
    v
}

// ---------------------------------------------------------------- pages

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Dashboard,
    Tweaks,
    InputLag,
    Apps,
    Games,
    Memory,
    Processes,
    Cleanup,
    Drivers,
    Hardware,
    Debloat,
    Updates,
    Network,
    Personalize,
    Settings,
}

const NAV_OPT: &[(Page, &str, &str)] = &[
    (Page::Tweaks, "🚀", "FPS Boost"),
    (Page::InputLag, "🖱", "Input Lag"),
    (Page::Games, "🎮", "Game Boost"),
    (Page::Apps, "▦", "Apps"),
    (Page::Memory, "▤", "Memória"),
    (Page::Network, "🌐", "Rede"),
    (Page::Hardware, "🖥", "BIOS"),
];
const NAV_SYS: &[(Page, &str, &str)] = &[
    (Page::Cleanup, "🗑", "Limpeza"),
    (Page::Debloat, "✂", "Debloat"),
    (Page::Updates, "⟳", "Atualizações"),
    (Page::Processes, "⚙", "Processos"),
    (Page::Personalize, "🎨", "Personalização"),
];

// ---------------------------------------------------------------- settings

#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    /// 0 sistema, 1 claro, 2 escuro
    pub theme: usize,
    pub restore_point: bool,
    pub flush_dns_after: bool,
    pub renew_ip_after: bool,
    pub ignored_software: Vec<String>,
    pub ignored_drivers: Vec<String>,
    pub vibrance_level: u32,
    pub vibrance_on: bool,
    pub custom_games: Vec<String>,
    #[serde(default = "default_lang")]
    pub language: String,
    /// Start with Windows. None until the first run, which turns it on.
    #[serde(default)]
    pub autostart: Option<bool>,
    /// The .exe the boot entry points to (it is updated when the app moves).
    #[serde(default)]
    pub autostart_path: String,
    /// Where the speed test runs (an id from netmon::SERVERS; empty = automatic).
    #[serde(default)]
    pub speed_server: String,
    /// Download each new build by itself and install it when the app opens.
    #[serde(default = "yes")]
    pub auto_update: bool,
}

fn yes() -> bool {
    true
}

fn default_lang() -> String {
    "pt-BR".into()
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: 2,
            restore_point: true,
            flush_dns_after: true,
            renew_ip_after: false,
            ignored_software: vec![],
            ignored_drivers: vec![],
            vibrance_level: 1,
            vibrance_on: false,
            custom_games: vec![],
            language: default_lang(),
            autostart: None,
            autostart_path: String::new(),
            speed_server: String::new(),
            auto_update: true,
        }
    }
}

impl Settings {
    fn path() -> std::path::PathBuf {
        engine::data_dir().join("settings.json")
    }
    pub fn load() -> Self {
        std::fs::read_to_string(Self::path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(Self::path(), s);
        }
    }
}

// ---------------------------------------------------------------- live system data

pub struct Live {
    pub sys: System,
    pub disks: Disks,
    pub cpu: VecDeque<f32>,
    pub mem: VecDeque<f32>,
    pub ping: VecDeque<f32>,
    pub ping_rx: Receiver<Option<f32>>,
    last: f64,
    last_procs: f64,
    pub freed_session: u64,
    /// The process list is read on a thread of its own (it takes tens of milliseconds, which
    /// would make the window stutter): two System values take turns, one shown while the other
    /// is being refreshed.
    spare: Option<System>,
    proc_tx: std::sync::mpsc::Sender<System>,
    proc_rx: Receiver<System>,
    force_procs: bool,
}

impl Live {
    fn new(ctx: &egui::Context) -> Self {
        // No CPU refresh here: sysinfo's CPU counters take over a second to set up on Windows, and
        // the CPU chart reads its own (win::cpu_percent).
        let mut sys = System::new().expect("sysinfo");
        sys.refresh_memory();
        let (tx, rx) = channel();
        let c = ctx.clone();
        std::thread::spawn(move || loop {
            let v = ping_once("1.1.1.1");
            if tx.send(v).is_err() {
                break;
            }
            c.request_repaint();
            std::thread::sleep(std::time::Duration::from_secs(4));
        });
        let (proc_tx, work_rx) = channel::<System>();
        let (done_tx, proc_rx) = channel::<System>();
        let c = ctx.clone();
        std::thread::Builder::new()
            .name("processes".into())
            .spawn(move || {
                for mut s in work_rx {
                    s.refresh_processes(ProcessesToUpdate::All, true);
                    s.refresh_memory();
                    if done_tx.send(s).is_err() {
                        break;
                    }
                    c.request_repaint();
                }
            })
            .expect("thread");
        Live {
            spare: System::new().ok(),
            proc_tx,
            proc_rx,
            force_procs: true,
            sys,
            disks: Disks::new_with_refreshed_list().expect("sysinfo"),
            cpu: VecDeque::new(),
            mem: VecDeque::new(),
            ping: VecDeque::new(),
            ping_rx: rx,
            last: -10.0,
            last_procs: -10.0,
            freed_session: 0,
        }
    }

    fn tick(&mut self, now: f64, want_procs: bool) {
        while let Ok(v) = self.ping_rx.try_recv() {
            if let Some(ms) = v {
                push(&mut self.ping, ms, 40);
            }
        }
        if now - self.last >= 1.0 {
            self.last = now;
            self.sys.refresh_memory();
            push(&mut self.cpu, win::cpu_percent(), 60);
            let pct = self.mem_pct();
            push(&mut self.mem, pct, 60);
        }
        while let Ok(s) = self.proc_rx.try_recv() {
            self.spare = Some(std::mem::replace(&mut self.sys, s));
        }
        if (self.force_procs || (want_procs && now - self.last_procs >= 2.5))
            && let Some(s) = self.spare.take()
        {
            self.last_procs = now;
            self.force_procs = false;
            let _ = self.proc_tx.send(s);
        }
    }

    pub fn mem_pct(&self) -> f32 {
        let t = self.sys.total_memory().max(1);
        (self.sys.used_memory() as f64 / t as f64 * 100.0) as f32
    }

    /// Read the process list again as soon as possible (it arrives a moment later).
    pub fn refresh_procs_now(&mut self) {
        self.force_procs = true;
    }

    pub fn system_disk(&self) -> Option<(u64, u64)> {
        let sysdrive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        self.disks
            .iter()
            .find(|d| d.mount_point().to_string_lossy().to_uppercase().starts_with(&sysdrive.to_uppercase()))
            .or_else(|| self.disks.first())
            .map(|d| (d.total_space(), d.available_space()))
    }
}

fn push(q: &mut VecDeque<f32>, v: f32, cap: usize) {
    q.push_back(v);
    while q.len() > cap {
        q.pop_front();
    }
}

pub fn ping_once(host: &str) -> Option<f32> {
    let out = win::cmd("ping.exe", &["-n", "1", "-w", "1500", host]).ok()?;
    for line in out.lines() {
        if line.contains("TTL") || line.contains("ttl") {
            // "tempo=12ms", "time=12ms", "tempo<1ms"
            for key in ["=", "<"] {
                for part in line.split_whitespace() {
                    if let Some(i) = part.find(key) {
                        let rest = &part[i + 1..];
                        if let Some(ms) = rest.strip_suffix("ms") {
                            if let Ok(v) = ms.trim().parse::<f32>() {
                                return Some(if key == "<" { 0.5 } else { v });
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------- static system info

#[derive(Clone, Default)]
pub struct SysInfo {
    pub os: String,
    pub build: String,
    pub cpu: String,
    pub cores: usize,
    pub threads: usize,
    pub ram: u64,
    pub gpu: String,
    pub gpu_driver: String,
    pub vram: u64,
    pub host: String,
}

fn read_sysinfo(sys: &System) -> SysInfo {
    use crate::catalog::Hive;
    let nt = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let mut os = win::reg_string(Hive::Hklm, nt, "ProductName").unwrap_or_else(|| "Windows".into());
    let build: u32 = win::reg_string(Hive::Hklm, nt, "CurrentBuild").and_then(|b| b.parse().ok()).unwrap_or(0);
    if build >= 22000 {
        os = os.replace("Windows 10", "Windows 11");
    }
    let disp = win::reg_string(Hive::Hklm, nt, "DisplayVersion").unwrap_or_default();
    // CPU name and threads without sysinfo's CPU list (slow to read, see Live::new)
    let cpu = win::reg_string(Hive::Hklm, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").unwrap_or_default();
    SysInfo {
        os,
        build: format!("{disp} (build {build})"),
        cpu: cpu.trim().to_string(),
        cores: System::physical_core_count().ok().unwrap_or(0),
        threads: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
        ram: sys.total_memory(),
        host: System::host_name().unwrap_or_default(),
        ..Default::default()
    }
}

// ---------------------------------------------------------------- tweak jobs

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TweakAction {
    Apply,
    Revert,
}

pub struct TweakDone {
    pub action: TweakAction,
    pub report: Report,
    pub history: History,
    pub statuses: HashMap<String, TState>,
}

pub struct Toast {
    pub text: String,
    pub ok: bool,
    pub until: f64,
}

pub enum Modal {
    /// Confirm applying several tweaks at once.
    ConfirmApplyAll { ids: Vec<String>, skipped: usize, title: String },
    /// Result of a batch apply/revert.
    Result { title: String, lines: Vec<String> },
    Confirm { title: String, body: String, action: String, kind: ConfirmKind },
}

#[derive(Clone)]
pub enum ConfirmKind {
    RevertEverything,
    KillProcess(Vec<u32>, String),
    RemoveBloat(Vec<String>),
    Clean(Vec<String>),
    ComponentCleanup,
    RemoveGhosts(Vec<String>),
    DriverChanges,
    UpdateSoftware(Vec<String>),
    RemoveEmptyFolders,
}

// ---------------------------------------------------------------- app

pub struct App {
    pub pal: Pal,
    pub settings: Settings,
    pub page: Page,
    pub tweaks: Vec<Tweak>,
    pub statuses: HashMap<String, TState>,
    pub history: History,
    pub tweak_job: Option<Job<TweakDone>>,
    pub busy: HashSet<String>,
    pub toast: Option<Toast>,
    pub modal: Option<Modal>,
    pub admin: bool,
    pub live: Live,
    pub info: SysInfo,
    gpu_job: Option<Job<(String, String, u64)>>,
    pub dash: pages::dashboard::State,
    pub tw: pages::tweaks::State,
    pub mem: pages::memory::State,
    pub procs: pages::processes::State,
    pub clean: pages::cleanup::State,
    pub net: pages::network::State,
    pub updater: crate::update::Updater,
    pub apps: pages::apps::State,
    pub games: pages::games::State,
    pub drivers: pages::drivers::State,
    pub hw: pages::hardware::State,
    pub debloat: pages::debloat::State,
    pub upd: pages::updates::State,
    pub pers: pages::personalize::State,
    pub set: pages::settings::State,
    screenshot: Option<String>,
    shot: Arc<Mutex<Option<Arc<egui::ColorImage>>>>,
    shot_requested: bool,
    frames: u64,
    theme_applied: Option<bool>,
    nav_active_rect: Option<egui::Rect>,
    nav_hover_active: f32,
    nav_h: f32,
    sidebar_hover: bool,
    /// 0 = collapsed rail, 1 = fully open.
    sb_t: f32,
    pub page_changed_at: f64,
    last_page: Page,
    /// When each optimization was last applied (for the green pulse).
    pub just_applied: HashMap<String, f64>,
    /// Applied this session and waiting for a restart / new login.
    pub restart_pending: HashSet<String>,
    /// The opening animation (its own window) and when the app started to fade in.
    splash: Option<crate::splash::Splash>,
    shown_at: Option<f64>,
    /// Started with Windows: minimize on the first frame.
    boot: bool,
    /// Started with Windows: hide the window to the tray once eframe has shown it.
    boot_hide: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, screenshot: Option<String>, splash: Option<crate::splash::Splash>, boot: bool) -> Self {
        if screenshot.is_some() {
            // the check mode starts from a clean layout (no remembered scroll positions)
            cc.egui_ctx.memory_mut(|m| m.data = Default::default());
        }
        install_fonts(&cc.egui_ctx);
        let settings = Settings::load();
        let updater = crate::update::Updater::start(&cc.egui_ctx, settings.auto_update && screenshot.is_none());
        let tweaks = catalog::all();
        let history = History::load();
        let statuses = engine::statuses(&tweaks, &history);
        let mut live = Live::new(&cc.egui_ctx);
        let info = read_sysinfo(&live.sys);
        let gpu_job = Some(Job::spawn(&cc.egui_ctx, || {
            let out = win::ps("Get-CimInstance Win32_VideoController | Where-Object { $_.PNPDeviceID -like 'PCI*' } | Sort-Object AdapterRAM -Descending | Select-Object -First 1 | ForEach-Object { \"$($_.Name)|$($_.DriverVersion)|$($_.AdapterRAM)\" }").unwrap_or_default();
            let mut it = out.trim().split('|');
            (
                it.next().unwrap_or("").to_string(),
                it.next().unwrap_or("").to_string(),
                it.next().and_then(|v| v.trim().parse().ok()).unwrap_or(0),
            )
        }));
        let dark = settings.theme != 1;
        let mut app = App {
            pal: Pal::new(dark),
            settings,
            page: Page::Dashboard,
            tweaks,
            statuses,
            history,
            tweak_job: None,
            busy: HashSet::new(),
            toast: None,
            modal: None,
            admin: win::is_admin(),
            live,
            info,
            gpu_job,
            dash: Default::default(),
            tw: Default::default(),
            mem: Default::default(),
            procs: Default::default(),
            clean: Default::default(),
            net: Default::default(),
            apps: Default::default(),
            games: Default::default(),
            drivers: Default::default(),
            hw: Default::default(),
            debloat: Default::default(),
            upd: Default::default(),
            pers: Default::default(),
            set: Default::default(),
            screenshot,
            shot: Arc::new(Mutex::new(None)),
            shot_requested: false,
            frames: 0,
            theme_applied: None,
            nav_active_rect: None,
            nav_hover_active: 0.0,
            nav_h: 40.0,
            sidebar_hover: false,
            sb_t: 0.0,
            page_changed_at: 0.0,
            last_page: Page::Dashboard,
            just_applied: HashMap::new(),
            restart_pending: HashSet::new(),
            // no animation in the check mode, nor with OO_NO_INTRO set
            splash,
            shown_at: None,
            updater,
            boot,
            boot_hide: false,
        };
        app.apply_theme(&cc.egui_ctx);
        if app.screenshot.is_none() {
            crate::pages::settings::check_autostart(&mut app, &cc.egui_ctx);
            // the icon next to the clock; started with Windows, the window waits there unseen
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = cc.window_handle()
                && let RawWindowHandle::Win32(w) = h.as_raw()
            {
                crate::tray::start(cc.egui_ctx.clone(), w.hwnd.get());
                if boot {
                    crate::tray::cloak_main(true);
                    app.boot_hide = true;
                }
            }
        }
        // the window shows after the first frame: hold it until the logo has been drawn
        if let Some(s) = &app.splash {
            s.wait_until_drawn();
        }
        // Developer aid: OO_PAGE=tweaks opens a given page (used for checking screenshots).
        if let Ok(pg) = std::env::var("OO_PAGE") {
            app.page = match pg.as_str() {
                "tweaks" => Page::Tweaks,
                "inputlag" => Page::InputLag,
                "debloat" => Page::Debloat,
                "personalize" => Page::Personalize,
                "cleanup" => Page::Cleanup,
                "network" => Page::Network,
                "settings" => Page::Settings,
                "processes" => Page::Processes,
                "memory" => Page::Memory,
                _ => Page::Dashboard,
            };
            if let Ok(open) = std::env::var("OO_OPEN") {
                app.tw.open = Some(open);
            }
            // OO_TAB=4 opens a given tab of Configurações
            if let Some(t) = std::env::var("OO_TAB").ok().and_then(|t| t.parse().ok()) {
                app.set.tab = t;
            }
        }
        app
    }

    pub fn apply_theme(&mut self, ctx: &egui::Context) {
        let dark = match self.settings.theme {
            1 => false,
            2 => true,
            _ => !matches!(ctx.system_theme(), Some(egui::Theme::Light)),
        };
        if self.theme_applied != Some(dark) {
            self.pal = Pal::new(dark);
            self.pal.apply(ctx);
            self.theme_applied = Some(dark);
        }
    }

    pub fn now(ctx: &egui::Context) -> f64 {
        ctx.input(|i| i.time)
    }

    pub fn toast(&mut self, ctx: &egui::Context, text: impl Into<String>, ok: bool) {
        self.toast = Some(Toast { text: text.into(), ok, until: Self::now(ctx) + 4.5 });
    }

    pub fn tweak(&self, id: &str) -> Option<&Tweak> {
        self.tweaks.iter().find(|t| t.id == id)
    }

    pub fn is_applied(&self, id: &str) -> bool {
        matches!(self.statuses.get(id), Some(TState::Applied))
    }

    pub fn is_supported(&self, id: &str) -> bool {
        !matches!(self.statuses.get(id), Some(TState::Unsupported(_)))
    }

    pub fn tweak_busy(&self) -> bool {
        self.tweak_job.is_some()
    }

    pub fn start_tweaks(&mut self, ctx: &egui::Context, ids: Vec<String>, action: TweakAction) {
        if self.tweak_job.is_some() || ids.is_empty() {
            return;
        }
        self.busy = ids.iter().cloned().collect();
        let tweaks = self.tweaks.clone();
        let rp = self.settings.restore_point;
        self.tweak_job = Some(Job::spawn(ctx, move || {
            let mut hist = History::load();
            let report = match action {
                TweakAction::Apply => engine::apply(&tweaks, &ids, &mut hist, rp),
                TweakAction::Revert => engine::revert(&tweaks, &ids, &mut hist),
            };
            let statuses = engine::statuses(&tweaks, &hist);
            TweakDone { action, report, history: hist, statuses }
        }));
    }

    pub fn refresh_statuses(&mut self) {
        self.history = History::load();
        self.statuses = engine::statuses(&self.tweaks, &self.history);
    }

    fn finish_tweaks(&mut self, ctx: &egui::Context, d: TweakDone) {
        let n_batch = self.busy.len();
        self.busy.clear();
        self.history = d.history;
        self.statuses = d.statuses;
        let r = d.report;
        let now = Self::now(ctx);
        for id in &r.applied {
            let restart = self.tweak(id).map(|t| t.restart != crate::catalog::Restart::None).unwrap_or(false);
            if d.action == TweakAction::Apply {
                self.just_applied.insert(id.clone(), now);
                if restart {
                    self.restart_pending.insert(id.clone());
                }
            } else {
                self.restart_pending.remove(id);
            }
        }
        let verb = if d.action == TweakAction::Apply { "aplicado(s)" } else { "revertido(s)" };
        let mut lines = vec![];
        if !r.applied.is_empty() {
            lines.push(format!("{} ajuste(s) {verb} e confirmado(s). Reversível pelo Histórico.", r.applied.len()));
        }
        if !r.already.is_empty() {
            lines.push(format!("{} já estava(m) otimizado(s).", r.already.len()));
        }
        if r.reboot > 0 {
            lines.push(format!("{} só vale(m) depois de reiniciar o Windows.", r.reboot));
        }
        if r.logon > 0 {
            lines.push(format!("{} só vale(m) depois de sair da conta e entrar de novo.", r.logon));
        }
        if let Some(Err(e)) = &r.restore_point {
            lines.push(format!("Ponto de restauração não criado: {e}"));
        }
        for (id, e) in &r.failed {
            let name = self.tweak(id).map(|t| t.title).unwrap_or(id);
            lines.push(format!("✖ {name}: {e}"));
        }
        if n_batch > 1 {
            let title = if d.action == TweakAction::Apply { "Pronto" } else { "Revertido" };
            self.modal = Some(Modal::Result { title: title.into(), lines });
        } else if let Some((id, e)) = r.failed.first() {
            let name = self.tweak(id).map(|t| t.title).unwrap_or(id).to_string();
            self.toast(ctx, format!("{name}: {e}"), false);
        } else if r.applied.is_empty() && d.action == TweakAction::Apply && !r.already.is_empty() {
            // never a silent click: the PC was already this way
            let name = r.already.first().and_then(|id| self.tweak(id)).map(|t| t.title).unwrap_or("Este ajuste");
            self.toast(ctx, format!("{name}: já estava assim neste PC. Nada precisou mudar."), true);
        } else if !r.applied.is_empty() {
            let mut msg = if d.action == TweakAction::Apply { "Ajuste aplicado.".to_string() } else { "Ajuste revertido.".to_string() };
            if r.reboot > 0 {
                msg.push_str(" Requer reinicialização.");
            } else if r.logon > 0 {
                msg.push_str(" Requer novo login.");
            }
            self.toast(ctx, msg, true);
        }
    }

    /// Ids of tweaks in these categories that are supported and not applied yet.
    pub fn pending_in(&self, cats: &[&str], low_risk_only: bool) -> Vec<String> {
        self.tweaks
            .iter()
            .filter(|t| cats.contains(&t.cat))
            .filter(|t| !low_risk_only || t.risk == Risk::Low)
            .filter(|t| matches!(self.statuses.get(t.id), Some(TState::NotApplied)))
            .map(|t| t.id.to_string())
            .collect()
    }

    pub fn count_in(&self, cats: &[&str]) -> (usize, usize) {
        let ts: Vec<&Tweak> = self.tweaks.iter().filter(|t| cats.contains(&t.cat) && self.is_supported(t.id)).collect();
        let applied = ts.iter().filter(|t| self.is_applied(t.id)).count();
        (applied, ts.len())
    }

    // ------------------------------------------------------------ chrome

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        // the original's sidebar is a floating rounded panel
        egui::Frame::new()
            .fill(p.sidebar)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(20))
            .inner_margin(Margin { left: 8, right: 8, top: 6, bottom: 8 })
            .shadow(ui::card_shadow(&p))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_height(ui.available_height());
                ui.set_clip_rect(ui.max_rect().expand(8.0));
                let t = self.sb_t;
                let pill_slot = ui.painter().add(egui::Shape::Noop);
                self.nav_active_rect = None;
                ui.horizontal(|ui| {
                    ui.set_height(64.0);
                    ui.add_space(7.0);
                    ui::logo(ui, &p, 38.0);
                    ui.add_space(4.0);
                    // painted (not laid out) so the collapsed rail keeps its width
                    let o = ui.cursor().min;
                    ui.painter().text(o + Vec2::new(-6.0 * (1.0 - t), 22.0), egui::Align2::LEFT_CENTER, "Open Optimizer", FontId::new(17.0, bold()), p.text.gamma_multiply(t));
                    ui.painter().text(o + Vec2::new(-6.0 * (1.0 - t), 42.0), egui::Align2::LEFT_CENTER, "TODAS AS OPÇÕES LIVRES", FontId::new(10.5, bold()), p.text2.gamma_multiply(t));
                });
                ui.spacing_mut().item_spacing.y = 4.0;
                // Configurações and the status line get their own reserved strip at the bottom,
                // so the list above can never run into them.
                egui::Panel::bottom("nav-bottom")
                    .frame(egui::Frame::NONE)
                    .resizable(false)
                    .show_separator_line(false)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        let w = ui.available_width();
                        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 9.0), Sense::hover());
                        ui.painter().rect_filled(egui::Rect::from_min_size(r.left_center() + Vec2::new(8.0, 0.0), Vec2::new(w - 16.0, 1.0)), 0, p.border_strong);
                        let h = self.nav_h;
                        self.nav_item_h(ui, Page::Settings, "⚙", "Configurações", h);
                        ui.horizontal(|ui| {
                            ui.add_space(19.0);
                            let (txt, c) = if self.admin { ("Administrador", p.success_ink) } else { ("Modo limitado", p.warning_ink) };
                            let r = ui.label(RichText::new("●").size(11.5).color(c)).rect;
                            ui.painter().text(r.right_center() + Vec2::new(6.0, 0.0), egui::Align2::LEFT_CENTER, txt, FontId::new(11.5, bold()), c.gamma_multiply(t));
                        });
                    });
                // Item height follows the space left, like the original (clamp(28px, 4.7vh, 42px)).
                let avail = ui.available_height();
                let labels = 2.0 * (8.0 + 20.0 + 4.0);
                let n_items = (1 + NAV_OPT.len() + NAV_SYS.len()) as f32;
                self.nav_h = ((avail - labels - 6.0) / n_items - 4.0).clamp(26.0, 42.0);
                egui::ScrollArea::vertical()
                    .id_salt("nav-scroll")
                    .max_height(avail)
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        self.nav_item(ui, Page::Dashboard, "⌂", "Dashboard");
                        for (gi, (label, items)) in [("Otimização", NAV_OPT), ("Sistema", NAV_SYS)].into_iter().enumerate() {
                            ui.add_space(8.0);
                            let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 16.0), Sense::hover());
                            ui.painter().text(r.left_center() + Vec2::new(15.0, 0.0), egui::Align2::LEFT_CENTER, label.to_uppercase(), FontId::new(11.0, bold()), p.text3.gamma_multiply(t));
                            if gi > 0 && t < 1.0 {
                                // collapsed: a short divider instead of the group title
                                let c = egui::pos2(r.left() + 29.0, r.center().y);
                                ui.painter().rect_filled(egui::Rect::from_center_size(c, Vec2::new(24.0, 1.0)), 0, p.border_strong.gamma_multiply(1.0 - t));
                            }
                            for (pg, ic, l) in items {
                                self.nav_item(ui, *pg, ic, l);
                            }
                        }
                    });
                // active pill: gradient-primary with glow, sliding on a spring (stiffness 400, damping 34)
                if let Some(target) = self.nav_active_rect {
                    let ctx = ui.ctx().clone();
                    let y = ui::spring(&ctx, egui::Id::new("nav-pill-y"), target.top(), 400.0, 34.0);
                    let r = egui::Rect::from_min_size(egui::pos2(target.left(), y), target.size());
                    let hov = self.nav_hover_active;
                    let glow = egui::epaint::Shadow { offset: [0, 6], blur: 16, spread: 0, color: p.primary.gamma_multiply(0.38 + 0.2 * hov) };
                    let fill = ui::lerp_color(ui::action_primary(), Color32::WHITE, 0.10 * hov);
                    let glow = egui::epaint::Shadow { color: glow.color.gamma_multiply(t), ..glow };
                    let rail = egui::Rect::from_min_size(egui::pos2(r.left() - 6.0, r.center().y - 10.0), Vec2::new(3.0, 20.0));
                    let rail_glow = egui::epaint::Shadow { offset: [0, 0], blur: 6, spread: 0, color: p.primary.gamma_multiply(0.7 * (1.0 - t)) };
                    ui.painter().set(
                        pill_slot,
                        egui::Shape::Vec(vec![
                            egui::Shape::from(glow.as_shape(r.shrink(3.0), CornerRadius::same(12))),
                            egui::Shape::rect_filled(r, CornerRadius::same(12), fill.gamma_multiply(t)),
                            egui::Shape::from(rail_glow.as_shape(rail, CornerRadius::same(2))),
                            egui::Shape::rect_filled(rail, CornerRadius::same(2), ui::action_primary().gamma_multiply(1.0 - t)),
                        ]),
                    );
                }
            });
    }

    /// Slim banner above every page when we can't change system-wide settings.
    /// A new build: downloading, ready to install, or (with "Instalar sozinho" off) available.
    fn update_banner(&mut self, ui: &mut egui::Ui) {
        use crate::update::State;
        let st = self.updater.state();
        let (build, ready, frac) = match &st {
            State::Ready(b) => (b.clone(), true, 1.0),
            State::Available(b) => (b.clone(), false, -1.0),
            State::Downloading { build, frac } => (build.clone(), false, *frac),
            _ => return,
        };
        if self.updater.dismissed.as_deref() == Some(build.commit.as_str()) {
            return;
        }
        let p = self.pal;
        let ctx = ui.ctx().clone();
        let mut install = false;
        let mut get = false;
        let mut later = false;
        egui::Frame::new()
            .fill(p.primary_subtle)
            .stroke(Stroke::new(1.0, p.primary.gamma_multiply(0.35)))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    // a round badge with an arrow, on the logo's gradient
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                    let (a, b) = ui::gauge_colors(&p, p.primary);
                    let painter = ui.painter();
                    painter.add(egui::epaint::Shadow { offset: [0, 3], blur: 10, spread: 0, color: b.gamma_multiply(0.45) }.as_shape(r.shrink(3.0), CornerRadius::same(255)));
                    painter.circle_filled(r.center(), 17.0, ui::lerp_color(a, b, 0.5));
                    painter.circle_filled(r.center() - Vec2::new(3.0, 3.0), 11.0, a.gamma_multiply(0.35));
                    let c = r.center();
                    let st = Stroke::new(2.2, Color32::WHITE);
                    painter.line_segment([c + Vec2::new(0.0, 7.0), c + Vec2::new(0.0, -6.0)], st);
                    painter.add(egui::Shape::line(vec![c + Vec2::new(-5.5, -0.5), c + Vec2::new(0.0, -6.5), c + Vec2::new(5.5, -0.5)], st));
                    for q in [c + Vec2::new(0.0, 7.0), c + Vec2::new(-5.5, -0.5), c + Vec2::new(5.5, -0.5)] {
                        painter.circle_filled(q, 1.1, Color32::WHITE);
                    }
                    ui.add_space(6.0);
                    let head = if ready { format!("{} pronta para instalar", build.label()) } else if frac >= 0.0 { format!("Baixando a {}…", build.label().to_lowercase()) } else { format!("{} disponível", build.label()) };
                    let room = (ui.available_width() - 330.0).max(160.0);
                    ui.vertical(|ui| {
                        ui.set_max_width(room);
                        ui.label(RichText::new(head).family(bold()).color(p.primary_ink));
                        let what = if build.title.is_empty() { format!("Você está na {}.", crate::update::VERSION) } else { format!("Novidade: {}", build.title) };
                        ui.label(RichText::new(what).size(12.5).color(p.text2));
                        if !ready && frac >= 0.0 {
                            ui.add_space(4.0);
                            ui::progress(ui, &p, frac, p.primary, 5.0);
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ready {
                            install = ui::primary_btn(ui, &p, "Reiniciar e atualizar", true).clicked();
                        } else if frac < 0.0 {
                            get = ui::primary_btn(ui, &p, "Baixar e instalar", true).clicked();
                        }
                        later = ui::ghost_btn(ui, &p, "Depois", true).clicked();
                    });
                });
            });
        ui.add_space(10.0);
        if later {
            self.updater.dismissed = Some(build.commit.clone());
        }
        if get {
            self.updater.check_now(true);
        }
        if install {
            self.install_update(&ctx);
        }
    }

    /// Swap in the downloaded build and restart into it.
    pub fn install_update(&mut self, ctx: &egui::Context) {
        match crate::update::install() {
            Ok(()) => {
                self.settings.save();
                crate::tray::remove();
                std::process::exit(0);
            }
            Err(e) => self.toast(ctx, format!("Não foi possível atualizar: {e}"), false),
        }
    }

    fn admin_banner(&mut self, ui: &mut egui::Ui) {
        if self.admin {
            return;
        }
        let p = self.pal;
        egui::Frame::new()
            .fill(p.warning_subtle)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let open_admin = |ui: &mut egui::Ui| {
                    if ui::ghost_btn(ui, &p, "Abrir como administrador", true).clicked() {
                        win::relaunch_as_admin();
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                };
                let msg = "Ajustes do sistema (HKLM, serviços, drivers) precisam de administrador.";
                if ui.available_width() > 900.0 {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Modo limitado").family(bold()).color(p.warning_ink));
                        ui.label(RichText::new(msg).size(13.0).color(p.text2));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), open_admin);
                    });
                } else {
                    // narrow window: the message wraps and the button goes below it
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Modo limitado").family(bold()).color(p.warning_ink));
                        ui.label(RichText::new(msg).size(13.0).color(p.text2));
                    });
                    ui.add_space(4.0);
                    open_admin(ui);
                }
            });
        ui.add_space(10.0);
    }

    fn nav_item(&mut self, ui: &mut egui::Ui, page: Page, icon: &str, label: &str) {
        let h = self.nav_h;
        self.nav_item_h(ui, page, icon, label, h);
    }

    fn nav_item_h(&mut self, ui: &mut egui::Ui, page: Page, icon: &str, label: &str, item_h: f32) {
        let p = self.pal;
        let sel = self.page == page;
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, item_h), Sense::click());
        let ctx = ui.ctx().clone();
        let hov = ctx.animate_bool_with_time(resp.id, resp.hovered() && !sel, 0.15);
        if sel {
            self.nav_active_rect = Some(rect);
            self.nav_hover_active = ctx.animate_bool_with_time(resp.id.with("a"), resp.hovered(), 0.2);
        } else if hov > 0.0 {
            ui.painter().rect_filled(rect, CornerRadius::same(12), p.primary.gamma_multiply(0.10 * hov));
        }
        let t = self.sb_t;
        let fg = if sel { ui::lerp_color(p.primary_ink, Color32::WHITE, t) } else { ui::lerp_color(p.text2, p.primary_ink, hov) };
        ui.painter().text(rect.left_center() + Vec2::new(25.0, 0.0), egui::Align2::CENTER_CENTER, icon, FontId::proportional(17.0), fg);
        if t > 0.01 {
            ui.painter().text(rect.left_center() + Vec2::new(45.0 - 6.0 * (1.0 - t), 0.0), egui::Align2::LEFT_CENTER, label, FontId::new(14.0, bold()), fg.gamma_multiply(t));
        }
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !sel {
            self.page = page;
            self.page_changed_at = ctx.input(|i| i.time);
        }
    }

    fn draw_toast(&mut self, ctx: &egui::Context) {
        let now = Self::now(ctx);
        let Some(t) = &self.toast else { return };
        if now > t.until {
            self.toast = None;
            return;
        }
        let p = self.pal;
        let (text, ok) = (t.text.clone(), t.ok);
        egui::Area::new(egui::Id::unique("toast"))
            .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(110.0, -24.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(p.hero)
                    .stroke(Stroke::new(1.0, if ok { p.success } else { p.danger }))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.set_max_width(520.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(if ok { "✔" } else { "⚠" }).color(if ok { p.success } else { p.danger }));
                            ui.label(RichText::new(text).color(p.text));
                        });
                    });
            });
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }

    fn draw_modal(&mut self, ctx: &egui::Context) {
        let Some(m) = self.modal.take() else { return };
        let p = self.pal;
        let mut keep = true;
        let mut confirmed: Option<Modal> = None;
        let resp = egui::Modal::new(egui::Id::unique("modal")).show(ctx, |ui| {
            ui.set_width(460.0);
            match &m {
                Modal::ConfirmApplyAll { ids, skipped, title } => {
                    ui.label(RichText::new(title).size(19.0).family(bold()));
                    ui.add_space(6.0);
                    ui::muted(ui, &p, &format!("Vamos aplicar {} ajuste(s) classificados como sem risco.", ids.len()));
                    if *skipped > 0 {
                        ui::faint(ui, &p, &format!("{skipped} ajuste(s) ficam de fora por terem um trade-off (risco médio ou alto). Aplique esses um a um na lista, lendo o aviso de cada um."));
                    }
                    ui::faint(ui, &p, "Cada valor é salvo antes de ser trocado, então dá para reverter tudo pelo Histórico.");
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui::primary_btn(ui, &p, &format!("Aplicar os {}", ids.len()), true).clicked() {
                            confirmed = Some(Modal::ConfirmApplyAll { ids: ids.clone(), skipped: *skipped, title: title.clone() });
                            keep = false;
                        }
                        if ui::ghost_btn(ui, &p, "Cancelar", true).clicked() {
                            keep = false;
                        }
                    });
                }
                Modal::Result { title, lines } => {
                    ui.label(RichText::new(title).size(19.0).family(bold()));
                    ui.add_space(6.0);
                    for l in lines {
                        ui::muted(ui, &p, l);
                    }
                    if lines.is_empty() {
                        ui::muted(ui, &p, "Nada a fazer: tudo já estava aplicado.");
                    }
                    ui.add_space(10.0);
                    if ui::primary_btn(ui, &p, "Fechar", true).clicked() {
                        keep = false;
                    }
                }
                Modal::Confirm { title, body, action, kind } => {
                    ui.label(RichText::new(title).size(19.0).family(bold()));
                    ui.add_space(6.0);
                    ui::muted(ui, &p, body);
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui::danger_btn(ui, &p, action, true).clicked() {
                            confirmed = Some(Modal::Confirm { title: title.clone(), body: body.clone(), action: action.clone(), kind: kind.clone() });
                            keep = false;
                        }
                        if ui::ghost_btn(ui, &p, "Cancelar", true).clicked() {
                            keep = false;
                        }
                    });
                }
            }
        });
        if resp.should_close() && !matches!(m, Modal::Result { .. }) {
            keep = false;
        }
        if keep {
            self.modal = Some(m);
        }
        match confirmed {
            Some(Modal::ConfirmApplyAll { ids, .. }) => self.start_tweaks(ctx, ids, TweakAction::Apply),
            Some(Modal::Confirm { kind, .. }) => self.run_confirmed(ctx, kind),
            _ => {}
        }
    }

    fn run_confirmed(&mut self, ctx: &egui::Context, kind: ConfirmKind) {
        match kind {
            ConfirmKind::RevertEverything => pages::settings::revert_everything(self, ctx),
            ConfirmKind::KillProcess(pids, name) => pages::processes::kill(self, ctx, &pids, &name),
            ConfirmKind::RemoveBloat(pkgs) => pages::debloat::remove(self, ctx, pkgs),
            ConfirmKind::Clean(ids) => pages::cleanup::clean(self, ctx, ids),
            ConfirmKind::ComponentCleanup => pages::cleanup::components(self, ctx),
            ConfirmKind::RemoveGhosts(ids) => pages::cleanup::remove_ghosts(self, ctx, ids),
            ConfirmKind::DriverChanges => pages::drivers::apply(self, ctx),
            ConfirmKind::UpdateSoftware(ids) => pages::updates::update(self, ctx, ids),
            ConfirmKind::RemoveEmptyFolders => pages::cleanup::remove_empty(self, ctx),
        }
    }

    fn screenshot_logic(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else { return };
        ctx.request_repaint();
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        self.frames += 1;
        // OO_WIDTH / OO_HEIGHT: check a given window size (eframe would restore the saved one)
        if self.frames == 2
            && let Some(w) = std::env::var("OO_WIDTH").ok().and_then(|w| w.parse::<f32>().ok())
        {
            let h = std::env::var("OO_HEIGHT").ok().and_then(|h| h.parse::<f32>().ok()).unwrap_or(860.0);
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
        }
        if std::env::var_os("OO_DEBUG").is_some() && self.frames % 30 == 0 {
            eprintln!("frame {} at {:.1}s", self.frames, ctx.input(|i| i.time));
        }
        // ~120 frames, or a few seconds when the window is covered and frames come slowly.
        let t = ctx.input(|i| i.time);
        // OO_SHOT_SECS: wait longer, for pages that measure something first (Rede)
        let wait = std::env::var("OO_SHOT_SECS").ok().and_then(|s| s.parse::<f64>().ok());
        let ready = match wait {
            Some(w) => t >= w,
            None => self.frames >= 120 || t >= 6.0,
        };
        if ready && !self.shot_requested {
            self.shot_requested = true;
            let slot = self.shot.clone();
            let c = ctx.clone();
            ctx.request_screenshot(move |img| {
                *slot.lock().unwrap() = Some(img);
                c.request_repaint();
            });
        }
        let img = self.shot.lock().unwrap().take();
        if let Some(img) = img {
            let [w, h] = img.resolution();
            let mut buf = Vec::with_capacity(w * h * 4);
            for px in img.pixels() {
                buf.extend_from_slice(&px.to_srgba_unmultiplied());
            }
            if let Some(parent) = std::path::Path::new(&path).parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(e) = save_png(&path, w as u32, h as u32, &buf) {
                eprintln!("screenshot: {e}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if (wait.is_none() && self.frames > 2000) || t > 90.0 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // the page background, so the content fades in over the right color
        self.pal.bg.to_normalized_gamma_f32()
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Runs even while the window is covered, so the screenshot mode keeps going there.
        self.screenshot_logic(ctx);
        if crate::tray::active() || self.boot_hide {
            // the close button sends the window to the tray; "Sair" in the tray menu really closes
            if ctx.input(|i| i.viewport().close_requested()) && !crate::tray::quitting() && crate::tray::active() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                crate::tray::hide_main();
            }
            // started with Windows: eframe shows the window after its first frame (it is cloaked,
            // so nothing is seen); hide it to the tray right after
            if self.boot_hide && self.shown_at.is_some() {
                self.boot_hide = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                crate::tray::cloak_main(false);
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        crate::tray::remove();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.apply_theme(&ctx);
        if self.page != self.last_page {
            self.last_page = self.page;
            self.page_changed_at = Self::now(&ctx);
        }
        let now = Self::now(&ctx);
        let want_procs = matches!(self.page, Page::Processes | Page::Memory);
        self.live.tick(now, want_procs);
        ctx.request_repaint_after(std::time::Duration::from_millis(1000));

        if let Some(d) = take(&mut self.tweak_job) {
            self.finish_tweaks(&ctx, d);
        }
        if let Some((g, d, v)) = take(&mut self.gpu_job) {
            self.info.gpu = g;
            self.info.gpu_driver = d;
            self.info.vram = v;
        }
        pages::poll_all(self, &ctx);

        let p = self.pal;
        // The app's window has just shown: the opening logo fades out over it while the content
        // fades in and the page plays its entrance.
        let now = Self::now(&ctx);
        if self.shown_at.is_none() {
            self.shown_at = Some(now);
            self.page_changed_at = now;
            if let Some(s) = &self.splash {
                s.app_shown();
            }
        }
        let shown = if self.splash.is_some() {
            let t = ((now - self.shown_at.unwrap_or(now)) / 0.6) as f32;
            if t < 1.0 {
                ctx.request_repaint();
            }
            crate::splash::ease_in_out(t)
        } else {
            1.0
        };
        ui.multiply_opacity(shown);
        // Collapsible sidebar like the original: a slim icon rail that widens over the page when
        // the mouse is on it (labels slide and fade in), and shrinks back when the mouse leaves.
        const RAIL: f32 = 74.0;
        const FULL: f32 = 252.0;
        egui::Panel::left("sidebar")
            .exact_size(RAIL + 12.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(p.bg))
            .show(ui, |_ui| {});
        let target = if self.sidebar_hover || std::env::var_os("OO_SIDEBAR_OPEN").is_some() { 1.0 } else { 0.0 };
        let t = ui::spring(&ctx, egui::Id::new("sidebar-open"), target, 260.0, 30.0).clamp(0.0, 1.0);
        self.sb_t = t;
        let screen = ctx.content_rect();
        let w = egui::lerp(RAIL..=FULL, t);
        let rect = egui::Rect::from_min_size(screen.min + Vec2::new(10.0, 10.0), Vec2::new(w, screen.height() - 20.0));
        egui::Area::new(egui::Id::new("sidebar-area"))
            .order(egui::Order::Middle)
            .fixed_pos(rect.min)
            .show(&ctx, |ui| {
                ui.set_min_size(rect.size());
                ui.set_max_size(rect.size());
                ui.multiply_opacity(shown);
                self.sidebar(ui);
            });
        let pointer = ctx.pointer_hover_pos();
        // a little hysteresis so it doesn't flicker at the edge
        self.sidebar_hover = pointer.is_some_and(|pp| rect.expand(if self.sidebar_hover { 6.0 } else { 0.0 }).contains(pp));

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg).inner_margin(Margin { left: 30, right: 30, top: 20, bottom: 10 }))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(format!("{:?}", self.page))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // keep clear of the scroll bar on the right
                        let w = (ui.available_width() - 16.0).min(1180.0);
                        ui.set_max_width(w);
                        // page entrance like the original's "page-stage-rise": fade in and rise 20px over 0.7s
                        let t = ((Self::now(&ctx) - self.page_changed_at) / 0.7).clamp(0.0, 1.0) as f32;
                        let e = ui::ease_out_expo(t);
                        if t < 1.0 {
                            ctx.request_repaint();
                        }
                        ui.multiply_opacity(e.max(0.02));
                        ui.add_space(20.0 * (1.0 - e));
                        self.admin_banner(ui);
                        self.update_banner(ui);
                        match self.page {
                            Page::Dashboard => pages::dashboard::show(self, ui),
                            Page::Tweaks => pages::tweaks::show(self, ui),
                            Page::InputLag => pages::inputlag::show(self, ui),
                            Page::Apps => pages::apps::show(self, ui),
                            Page::Games => pages::games::show(self, ui),
                            Page::Memory => pages::memory::show(self, ui),
                            Page::Processes => pages::processes::show(self, ui),
                            Page::Cleanup => pages::cleanup::show(self, ui),
                            Page::Drivers => pages::drivers::show(self, ui),
                            Page::Hardware => pages::hardware::show(self, ui),
                            Page::Debloat => pages::debloat::show(self, ui),
                            Page::Updates => pages::updates::show(self, ui),
                            Page::Network => pages::network::show(self, ui),
                            Page::Personalize => pages::personalize::show(self, ui),
                            Page::Settings => pages::settings::show(self, ui),
                        }
                        ui.add_space(30.0);
                    });
            });

        self.draw_modal(&ctx);
        self.draw_toast(&ctx);
    }
}

fn save_png(path: &str, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let enc = PngEncoder::new_with_quality(std::io::BufWriter::new(f), CompressionType::Fast, FilterType::Sub);
    enc.write_image(rgba, w, h, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())
}

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let regular = std::fs::read(format!(r"{windir}\Fonts\segoeui.ttf")).ok();
    let semibold = std::fs::read(format!(r"{windir}\Fonts\seguisb.ttf"))
        .or_else(|_| std::fs::read(format!(r"{windir}\Fonts\segoeuib.ttf")))
        .ok();
    let symbols = std::fs::read(format!(r"{windir}\Fonts\seguisym.ttf")).ok();
    if let Some(r) = regular {
        fonts.font_data.insert("segoe".into(), Arc::new(egui::FontData::from_owned(r)));
        fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "segoe".into());
    }
    if let Some(s) = symbols {
        fonts.font_data.insert("segoe-sym".into(), Arc::new(egui::FontData::from_owned(s)));
        fonts.families.get_mut(&FontFamily::Proportional).unwrap().push("segoe-sym".into());
    }
    // Japanese / Korean / CJK fallbacks (language names in Settings)
    for (name, file) in [("malgun", "malgun.ttf"), ("yugoth", "YuGothM.ttc"), ("msgothic", "msgothic.ttc")] {
        if let Ok(b) = std::fs::read(format!(r"{windir}\Fonts\{file}")) {
            fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_owned(b)));
            fonts.families.get_mut(&FontFamily::Proportional).unwrap().push(name.into());
        }
    }
    let mut bold_family: Vec<String> = vec![];
    if let Some(b) = semibold {
        fonts.font_data.insert("segoe-bold".into(), Arc::new(egui::FontData::from_owned(b)));
        bold_family.push("segoe-bold".into());
    }
    bold_family.extend(fonts.families[&FontFamily::Proportional].iter().cloned());
    fonts.families.insert(bold(), bold_family);
    ctx.set_fonts(fonts);
}

pub fn risk_label(r: Risk) -> &'static str {
    match r {
        Risk::Low => "Risco baixo",
        Risk::Medium => "Risco médio",
        Risk::High => "Risco alto",
    }
}

pub fn risk_colors(p: &Pal, r: Risk) -> (Color32, Color32) {
    match r {
        Risk::Low => (p.success_ink, p.success_subtle),
        Risk::Medium => (p.warning_ink, p.warning_subtle),
        Risk::High => (p.danger_ink, p.danger_subtle),
    }
}

