//! Applying, checking and reverting optimizations, with a history kept on disk so every change
//! can be undone (the original keeps the same kind of "Histórico").

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::catalog::{Hive, Op, Restart, Tweak};
use crate::win::{self, RegData};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HiveS {
    Hkcu,
    Hklm,
}

impl From<Hive> for HiveS {
    fn from(h: Hive) -> Self {
        match h {
            Hive::Hkcu => HiveS::Hkcu,
            Hive::Hklm => HiveS::Hklm,
        }
    }
}

impl From<HiveS> for Hive {
    fn from(h: HiveS) -> Self {
        match h {
            HiveS::Hkcu => Hive::Hkcu,
            HiveS::Hklm => Hive::Hklm,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Backup {
    Reg { hive: HiveS, path: String, name: String, prev: Option<RegData> },
    Key { hive: HiveS, path: String, existed: bool },
    Task { path: String },
    Ps { revert: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub at: u64,
    pub active: bool,
    pub backups: Vec<Backup>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct History {
    pub entries: Vec<Entry>,
    #[serde(default)]
    pub restore_point_created: bool,
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let d = base.join("OpenOptimizer");
    let _ = std::fs::create_dir_all(&d);
    d
}

impl History {
    pub fn path() -> PathBuf {
        data_dir().join("history.json")
    }
    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(Self::path(), s);
        }
    }
    pub fn active_for(&self, id: &str) -> Option<usize> {
        self.entries.iter().rposition(|e| e.active && e.id == id)
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[derive(Clone, Debug, PartialEq)]
pub enum TState {
    Applied,
    NotApplied,
    Unsupported(String),
}

fn svc_path(name: &str) -> String {
    format!(r"SYSTEM\CurrentControlSet\Services\{name}")
}

/// Is this tweak in effect right now? Registry, service and key steps are read live;
/// steps that can only run (PowerShell, scheduled tasks) are known from the history.
pub fn status(t: &Tweak, hist: &History) -> TState {
    let mut checked = 0;
    let mut matched = 0;
    let mut svc_total = 0;
    let mut svc_missing = 0;
    for op in &t.ops {
        match op {
            Op::Reg(h, p, n, v) => {
                checked += 1;
                if win::reg_read(*h, p, n).as_ref() == Some(&RegData::from_val(v)) {
                    matched += 1;
                }
            }
            Op::Svc(name, start) => {
                svc_total += 1;
                let p = svc_path(name);
                if !win::key_exists(Hive::Hklm, &p) {
                    svc_missing += 1;
                    continue;
                }
                checked += 1;
                if win::reg_read(Hive::Hklm, &p, "Start") == Some(RegData::Dw(*start)) {
                    matched += 1;
                }
            }
            Op::Key(h, p) => {
                checked += 1;
                if win::reg_read(*h, p, "") == Some(RegData::Sz(String::new())) {
                    matched += 1;
                }
            }
            _ => {}
        }
    }
    if svc_total > 0 && svc_total == svc_missing && checked == 0 {
        return TState::Unsupported("Este serviço não existe neste Windows.".into());
    }
    if checked > 0 {
        if matched == checked { TState::Applied } else { TState::NotApplied }
    } else if hist.active_for(t.id).is_some() {
        TState::Applied
    } else {
        TState::NotApplied
    }
}

pub fn statuses(tweaks: &[Tweak], hist: &History) -> HashMap<String, TState> {
    tweaks.iter().map(|t| (t.id.to_string(), status(t, hist))).collect()
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub applied: Vec<String>,
    pub already: Vec<String>,
    pub failed: Vec<(String, String)>,
    pub reboot: usize,
    pub logon: usize,
    pub restore_point: Option<Result<(), String>>,
}

pub fn create_restore_point() -> Result<(), String> {
    win::ps(
        "Enable-ComputerRestore -Drive $env:SystemDrive -ErrorAction SilentlyContinue\n\
         $k='HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\SystemRestore'\n\
         New-ItemProperty -Path $k -Name SystemRestorePointCreationFrequency -Value 0 -PropertyType DWord -Force | Out-Null\n\
         Checkpoint-Computer -Description 'Open Optimizer' -RestorePointType MODIFY_SETTINGS",
    )
    .map(|_| ())
}

/// Does this optimization change system-wide settings (needs administrator)?
pub fn needs_admin(t: &Tweak) -> bool {
    t.ops.iter().any(|op| matches!(op, Op::Ps(..) | Op::Svc(..) | Op::Task(..) | Op::Reg(Hive::Hklm, ..) | Op::Key(Hive::Hklm, ..)))
}

fn apply_one(t: &Tweak) -> Result<Vec<Backup>, String> {
    if needs_admin(t) && !win::is_admin() {
        return Err("Precisa de administrador: abra o Open Optimizer como administrador.".into());
    }
    let mut backups = Vec::new();
    for op in &t.ops {
        match op {
            Op::Reg(h, p, n, v) => {
                let prev = win::reg_read(*h, p, n);
                backups.push(Backup::Reg { hive: (*h).into(), path: p.to_string(), name: n.to_string(), prev });
                win::reg_write(*h, p, n, &RegData::from_val(v))?;
            }
            Op::Svc(name, start) => {
                let p = svc_path(name);
                if !win::key_exists(Hive::Hklm, &p) {
                    continue;
                }
                let prev = win::reg_read(Hive::Hklm, &p, "Start");
                backups.push(Backup::Reg { hive: HiveS::Hklm, path: p.clone(), name: "Start".into(), prev });
                win::reg_write(Hive::Hklm, &p, "Start", &RegData::Dw(*start))?;
            }
            Op::Key(h, p) => {
                let existed = win::key_exists(*h, p);
                backups.push(Backup::Key { hive: (*h).into(), path: p.to_string(), existed });
                win::key_create_default(*h, p)?;
            }
            Op::Task(path) => {
                if win::cmd("schtasks.exe", &["/Change", "/TN", path, "/Disable"]).is_ok() {
                    backups.push(Backup::Task { path: path.to_string() });
                }
            }
            Op::Ps(apply, revert) => {
                win::ps(apply)?;
                backups.push(Backup::Ps { revert: revert.to_string() });
            }
        }
    }
    Ok(backups)
}

pub fn restore_backups(backups: &[Backup]) -> Result<(), String> {
    let mut err = None;
    for b in backups.iter().rev() {
        let r = match b {
            Backup::Reg { hive, path, name, prev } => match prev {
                Some(d) => win::reg_write((*hive).into(), path, name, d),
                None => win::reg_delete((*hive).into(), path, name),
            },
            Backup::Key { hive, path, existed } => {
                if *existed { Ok(()) } else { win::key_delete((*hive).into(), path) }
            }
            Backup::Task { path } => win::cmd("schtasks.exe", &["/Change", "/TN", path, "/Enable"]).map(|_| ()),
            Backup::Ps { revert } => win::ps(revert).map(|_| ()),
        };
        if let Err(e) = r {
            err.get_or_insert(e);
        }
    }
    match err {
        None => Ok(()),
        Some(e) => Err(e),
    }
}

/// Apply the given tweaks. Values are saved before being changed. A restore point is made once,
/// before the first optimization, when we're administrator.
pub fn apply(tweaks: &[Tweak], ids: &[String], hist: &mut History, make_restore_point: bool) -> Report {
    let mut rep = Report::default();
    if make_restore_point && !hist.restore_point_created && win::is_admin() {
        let r = create_restore_point();
        if r.is_ok() {
            hist.restore_point_created = true;
        }
        rep.restore_point = Some(r);
    }
    for id in ids {
        let Some(t) = tweaks.iter().find(|t| t.id == id) else { continue };
        match status(t, hist) {
            TState::Applied => {
                rep.already.push(id.clone());
                continue;
            }
            TState::Unsupported(r) => {
                rep.failed.push((id.clone(), r));
                continue;
            }
            TState::NotApplied => {}
        }
        match apply_one(t) {
            Ok(backups) => {
                hist.entries.push(Entry {
                    id: t.id.into(),
                    title: t.title.into(),
                    kind: "tweak".into(),
                    at: now(),
                    active: true,
                    backups,
                });
                rep.applied.push(id.clone());
                match t.restart {
                    Restart::Reboot => rep.reboot += 1,
                    Restart::Logon => rep.logon += 1,
                    Restart::None => {}
                }
            }
            Err(e) => rep.failed.push((id.clone(), e)),
        }
    }
    hist.save();
    rep
}

pub fn revert(tweaks: &[Tweak], ids: &[String], hist: &mut History) -> Report {
    let mut rep = Report::default();
    for id in ids {
        match hist.active_for(id) {
            Some(i) => {
                let backups = hist.entries[i].backups.clone();
                match restore_backups(&backups) {
                    Ok(()) => {
                        hist.entries[i].active = false;
                        rep.applied.push(id.clone());
                        if let Some(t) = tweaks.iter().find(|t| t.id == id) {
                            match t.restart {
                                Restart::Reboot => rep.reboot += 1,
                                Restart::Logon => rep.logon += 1,
                                Restart::None => {}
                            }
                        }
                    }
                    Err(e) => rep.failed.push((id.clone(), e)),
                }
            }
            None => rep.failed.push((
                id.clone(),
                "Sem backup: este ajuste já estava assim antes do Open Optimizer.".into(),
            )),
        }
    }
    hist.save();
    rep
}

/// Undo one history entry by its index.
pub fn revert_entry(idx: usize, hist: &mut History) -> Result<(), String> {
    let Some(e) = hist.entries.get(idx) else { return Err("Item não encontrado.".into()) };
    if !e.active {
        return Ok(());
    }
    let backups = e.backups.clone();
    restore_backups(&backups)?;
    hist.entries[idx].active = false;
    hist.save();
    Ok(())
}

pub fn revert_everything(hist: &mut History) -> (usize, Vec<String>) {
    let mut ok = 0;
    let mut errs = Vec::new();
    for i in (0..hist.entries.len()).rev() {
        if !hist.entries[i].active {
            continue;
        }
        let backups = hist.entries[i].backups.clone();
        match restore_backups(&backups) {
            Ok(()) => {
                hist.entries[i].active = false;
                ok += 1;
            }
            Err(e) => errs.push(format!("{}: {e}", hist.entries[i].title)),
        }
    }
    hist.save();
    (ok, errs)
}

/// Record a change made outside the catalog (DNS, power plan, game settings) so it can be undone.
pub fn record(hist: &mut History, id: &str, title: &str, kind: &str, backups: Vec<Backup>) {
    hist.entries.push(Entry { id: id.into(), title: title.into(), kind: kind.into(), at: now(), active: true, backups });
    hist.save();
}

pub fn fmt_time(secs: u64) -> String {
    // Local time via the offset Windows reports; good enough for a history list.
    let offset = local_offset_secs();
    let t = secs as i64 + offset;
    let days = t.div_euclid(86_400);
    let rem = t.rem_euclid(86_400);
    let (h, m) = (rem / 3600, (rem % 3600) / 60);
    // civil from days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{d:02}/{mo:02}/{y} {h:02}:{m:02}")
}

fn local_offset_secs() -> i64 {
    use std::sync::OnceLock;
    static OFF: OnceLock<i64> = OnceLock::new();
    *OFF.get_or_init(|| {
        // Bias is in minutes, UTC = local + bias.
        match win::reg_read(Hive::Hklm, r"SYSTEM\CurrentControlSet\Control\TimeZoneInformation", "ActiveTimeBias") {
            Some(RegData::Dw(b)) => -(b as i32 as i64) * 60,
            _ => 0,
        }
    })
}
