//! Updates on every commit. Each push to main is built by GitHub Actions
//! (.github/workflows/release.yml), which replaces the release's OpenOptimizer.exe and publishes
//! build.json next to it: which commit it is, its title and its SHA-256.
//!
//! The app reads build.json when it opens and every few hours. When it names another commit, the
//! new .exe is downloaded in the background into the data folder and checked against its SHA-256.
//! Then the app offers to restart into it; with "Instalar sozinho" on, it is also installed by
//! itself the next time the app opens. Installing renames the running .exe aside (Windows lets a
//! running .exe be renamed), copies the new one into its place and starts it: same path, so the
//! shortcut and the start-with-Windows task keep working, and nothing has to be uninstalled.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use serde::{Deserialize, Serialize};

/// The commit this .exe was built from (build.rs), "dev" when it was built outside git.
pub const COMMIT: &str = env!("OO_COMMIT");
/// When that commit was made (ISO 8601), empty when unknown.
pub const COMMIT_DATE: &str = env!("OO_COMMIT_DATE");
/// This app's version number (Cargo.toml).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Where every build is published. The tag stays "v1.0.0" on purpose: the copies already
/// installed look for updates at this address. The version number lives in build.json (and in
/// the release's title).
const BASE: &str = "https://github.com/DaviSantosdonato/Open-optimizer/releases/download/v1.0.0/";
/// Passed to the new .exe with the old one's process id: it waits for that one to close first
/// (otherwise it would find it still open and just bring its window up).
pub const AFTER_ARG: &str = "--after-update";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const EVERY: Duration = Duration::from_secs(3 * 60 * 60);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Build {
    pub commit: String,
    /// "3.5.8" (Cargo.toml of that commit); empty in builds published before it was there
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub title: String,
    pub sha256: String,
    #[serde(default)]
    pub size: u64,
}

impl Build {
    pub fn short(&self) -> &str {
        &self.commit[..self.commit.len().min(7)]
    }
    /// "Versão 3.5.8" (or, when the number didn't change, "3.5.7 · a1b2c3d").
    pub fn label(&self) -> String {
        match self.version.as_str() {
            "" => format!("Versão {}", self.short()),
            v if v == VERSION => format!("Versão {v} · {}", self.short()),
            v => format!("Versão {v}"),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub enum State {
    #[default]
    Idle,
    Checking,
    /// up to date, checked at that time ("14:32")
    Current(String),
    /// found, not downloaded ("Instalar sozinho" is off)
    Available(Build),
    Downloading { build: Build, frac: f32 },
    /// downloaded and verified, waiting for a restart
    Ready(Build),
    Failed(String),
}

pub struct Updater {
    pub state: Arc<Mutex<State>>,
    ctx: egui::Context,
    /// download by itself when something new appears (the "Instalar sozinho" setting)
    pub auto: Arc<std::sync::atomic::AtomicBool>,
    /// the banner was closed with "Depois" (until the next new build)
    pub dismissed: Option<String>,
}

/// This build can update itself: built from a commit, installed (not a developer build running
/// from target\, which would replace itself on every test) and not turned off for checks.
pub fn enabled() -> bool {
    if std::env::var_os("OO_UPDATE_TEST").is_some() {
        return true;
    }
    if COMMIT == "dev" || std::env::var_os("OO_NO_UPDATE").is_some() {
        return false;
    }
    let exe = std::env::current_exe().unwrap_or_default().display().to_string().to_lowercase();
    !exe.contains(r"\target\release\") && !exe.contains(r"\target\debug\")
}

fn dir() -> PathBuf {
    crate::engine::data_dir().join("update")
}

fn pending_exe() -> PathBuf {
    dir().join("OpenOptimizer.exe")
}

fn pending_info() -> PathBuf {
    dir().join("pending.json")
}

fn curl() -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    format!(r"{root}\System32\curl.exe")
}

fn fetch_build() -> Result<Build, String> {
    let out = Command::new(curl())
        .args(["-s", "-f", "-L", "--max-time", "20", "-H", "Cache-Control: no-cache", &format!("{BASE}build.json")])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|_| "o curl do Windows não foi encontrado".to_string())?;
    if !out.status.success() {
        return Err("sem resposta do GitHub (confira a internet)".into());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| "a informação da versão nova veio estranha".into())
}

/// SHA-256 of a file, in lowercase hex (Windows' own certutil).
fn sha256(path: &Path) -> Option<String> {
    let out = Command::new("certutil.exe")
        .args(["-hashfile", &path.display().to_string(), "SHA256"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .map(|l| l.replace(' ', "").to_lowercase())
        .find(|l| l.len() == 64 && l.chars().all(|c| c.is_ascii_hexdigit()))
}

/// The update already downloaded and checked, if it is still a different build from this one.
pub fn pending() -> Option<Build> {
    let b: Build = serde_json::from_str(&std::fs::read_to_string(pending_info()).ok()?).ok()?;
    if b.commit == COMMIT {
        return None;
    }
    let exe = pending_exe();
    (exe.exists() && sha256(&exe).as_deref() == Some(b.sha256.to_lowercase().as_str())).then_some(b)
}

/// Download `b` into the data folder and check it. Progress goes to `state`.
fn download(b: &Build, state: &Arc<Mutex<State>>, ctx: &egui::Context) -> Result<(), String> {
    std::fs::create_dir_all(dir()).map_err(|e| format!("não deu para criar a pasta da atualização: {e}"))?;
    let part = dir().join("OpenOptimizer.exe.part");
    let _ = std::fs::remove_file(&part);
    let mut child = Command::new(curl())
        .args(["-s", "-f", "-L", "--max-time", "600", "-o", &part.display().to_string(), &format!("{BASE}OpenOptimizer.exe")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|_| "o curl do Windows não foi encontrado".to_string())?;
    let status = loop {
        if let Ok(Some(st)) = child.try_wait() {
            break st;
        }
        if b.size > 0 {
            let got = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
            *state.lock().unwrap() = State::Downloading { build: b.clone(), frac: (got as f32 / b.size as f32).min(1.0) };
            ctx.request_repaint();
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    if !status.success() {
        let _ = std::fs::remove_file(&part);
        return Err("o download da versão nova não terminou".into());
    }
    if sha256(&part).as_deref() != Some(b.sha256.to_lowercase().as_str()) {
        // a build being published right now (the .exe and build.json are sent one after the
        // other) or a broken download: never install it, try again on the next check
        let _ = std::fs::remove_file(&part);
        return Err("o arquivo baixado não confere com a versão publicada; tento de novo mais tarde".into());
    }
    let _ = std::fs::remove_file(pending_exe());
    std::fs::rename(&part, pending_exe()).map_err(|e| format!("não deu para guardar a atualização: {e}"))?;
    std::fs::write(pending_info(), serde_json::to_string(b).unwrap_or_default()).map_err(|e| format!("não deu para guardar a atualização: {e}"))?;
    Ok(())
}

fn clock() -> String {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!("{:02}:{:02}", t.wHour, t.wMinute)
}

impl Updater {
    pub fn start(ctx: &egui::Context, auto: bool) -> Self {
        let state = Arc::new(Mutex::new(match pending() {
            Some(b) => State::Ready(b),
            None => State::Idle,
        }));
        let auto = Arc::new(std::sync::atomic::AtomicBool::new(auto));
        let u = Updater { state, ctx: ctx.clone(), auto, dismissed: None };
        if enabled() {
            let state = u.state.clone();
            let ctx = ctx.clone();
            let auto = u.auto.clone();
            std::thread::Builder::new()
                .name("updates".into())
                .spawn(move || {
                    // not while the app is still opening
                    std::thread::sleep(Duration::from_secs(8));
                    loop {
                        let t = Instant::now();
                        run_check(&state, &ctx, auto.load(std::sync::atomic::Ordering::Relaxed));
                        while t.elapsed() < EVERY {
                            std::thread::sleep(Duration::from_secs(30));
                        }
                    }
                })
                .expect("thread");
        }
        u
    }

    /// "Procurar agora" (and "Baixar e instalar": a check that downloads what it finds).
    pub fn check_now(&self, download: bool) {
        let state = self.state.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || run_check(&state, &ctx, download));
    }

    pub fn state(&self) -> State {
        self.state.lock().unwrap().clone()
    }
}

/// Is there a newer build? With `get`, download and check it too.
fn run_check(state: &Arc<Mutex<State>>, ctx: &egui::Context, get: bool) {
    {
        let mut s = state.lock().unwrap();
        if matches!(*s, State::Checking | State::Downloading { .. }) {
            return;
        }
        if !matches!(*s, State::Ready(_)) {
            *s = State::Checking;
        }
    }
    ctx.request_repaint();
    let new = match fetch_build() {
        Ok(b) => b,
        Err(e) => {
            let mut s = state.lock().unwrap();
            if !matches!(*s, State::Ready(_)) {
                *s = State::Failed(e);
            }
            ctx.request_repaint();
            return;
        }
    };
    let next = if new.commit == COMMIT {
        State::Current(clock())
    } else if let Some(p) = pending().filter(|p| *p == new) {
        State::Ready(p)
    } else if get {
        match download(&new, state, ctx) {
            Ok(()) => State::Ready(new),
            Err(e) => State::Failed(e),
        }
    } else {
        // found, waiting for "Baixar e instalar"
        State::Available(new)
    };
    *state.lock().unwrap() = next;
    ctx.request_repaint();
}

/// The .exe that is running, renamed aside: "<name>.old.exe" next to it.
fn old_path(exe: &Path) -> PathBuf {
    let stem = exe.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "OpenOptimizer".into());
    exe.with_file_name(format!("{stem}.old.exe"))
}

/// Put the downloaded build in place of this .exe and start it (it waits for this process to
/// close). The caller closes the app right after. Err leaves everything as it was.
pub fn install() -> Result<(), String> {
    let b = pending().ok_or("a atualização baixada não está mais aqui")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let old = old_path(&exe);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).map_err(|e| format!("o Windows não deixou trocar o arquivo ({e}). Feche o app e abra de novo."))?;
    if let Err(e) = std::fs::copy(pending_exe(), &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(format!("não deu para copiar a versão nova ({e})"));
    }
    // the new file is the one this download checked; a second look before starting it
    if sha256(&exe).as_deref() != Some(b.sha256.to_lowercase().as_str()) {
        let _ = std::fs::remove_file(&exe);
        let _ = std::fs::rename(&old, &exe);
        return Err("a cópia da versão nova não conferiu".into());
    }
    let mut args: Vec<String> = std::env::args().skip(1).filter(|a| a != crate::win::ELEVATED_ARG).collect();
    if let Some(i) = args.iter().position(|a| a == AFTER_ARG) {
        args.drain(i..(i + 2).min(args.len()));
    }
    args.push(AFTER_ARG.into());
    args.push(std::process::id().to_string());
    if let Err(e) = Command::new(&exe).args(&args).spawn() {
        let _ = std::fs::remove_file(&exe);
        let _ = std::fs::rename(&old, &exe);
        return Err(format!("a versão nova não abriu ({e})"));
    }
    let _ = std::fs::remove_file(pending_exe());
    let _ = std::fs::remove_file(pending_info());
    Ok(())
}

/// At startup: wait for the old copy to close (when this one was started by an update) and
/// remove it.
pub fn after_start(args: &[String]) {
    if let Some(pid) = args.iter().position(|a| a == AFTER_ARG).and_then(|i| args.get(i + 1)).and_then(|p| p.parse::<u32>().ok()) {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
        unsafe {
            let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if !h.is_null() {
                WaitForSingleObject(h, 15_000);
                CloseHandle(h);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let old = old_path(&exe);
        if old.exists() {
            std::thread::spawn(move || {
                for _ in 0..20 {
                    if std::fs::remove_file(&old).is_ok() || !old.exists() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
            });
        }
    }
}

/// "05/12/2026 23:40" from an ISO date ("2026-12-05T23:40:12-03:00").
pub fn nice_date(iso: &str) -> String {
    let (d, t) = iso.split_once('T').unwrap_or((iso, ""));
    let parts: Vec<&str> = d.split('-').collect();
    if parts.len() != 3 {
        return iso.to_string();
    }
    let hm = t.get(..5).unwrap_or("");
    format!("{}/{}/{} {hm}", parts[2], parts[1], parts[0]).trim().to_string()
}
