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
        let mut h: History = std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if h.fix_old_reverts() {
            h.save();
        }
        h
    }
    /// Older versions undid some changes with a fixed command that could leave the PC worse than
    /// before (forcing the HPET on, switching RSS / LSO / RSC off even where they were on from
    /// the factory). The state before those changes was not recorded, so their undo now leaves
    /// things as they are instead of guessing.
    fn fix_old_reverts(&mut self) -> bool {
        const OLD: &[(&str, &str)] = &[
            ("remove-forced-hpet", "bcdedit /set useplatformclock true"),
            ("enable-nic-rss", "Set-NetAdapterRss -Name $_.Name -Enabled $false"),
            ("enable-nic-offloads", "Set-NetAdapterLso -Name $_.Name -IPv4Enabled $false"),
            ("enable-nic-rsc", "Set-NetAdapterRsc -Name $_.Name -IPv4Enabled $false"),
            ("disable-nic-eee", "'*EEE' -RegistryValue 1"),
            ("reduce-nic-interrupt-moderation", "'*InterruptModeration' -RegistryValue 1"),
        ];
        let mut changed = false;
        for e in self.entries.iter_mut().filter(|e| e.active) {
            for b in e.backups.iter_mut() {
                if let Backup::Ps { revert } = b
                    && OLD.iter().any(|(id, old)| e.id == *id && revert.contains(old))
                {
                    *revert = "$null # o estado anterior não foi registrado por esta versão antiga; nada a desfazer".into();
                    changed = true;
                }
            }
        }
        changed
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
    if let Some(why) = not_for_this_pc(t) {
        return TState::Unsupported(why);
    }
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

/// Options that Windows itself ignores on this PC's edition.
fn not_for_this_pc(t: &Tweak) -> Option<String> {
    use std::sync::OnceLock;
    static EDITION: OnceLock<String> = OnceLock::new();
    let ed = EDITION.get_or_init(|| match win::reg_read(Hive::Hklm, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "EditionID") {
        Some(RegData::Sz(s)) => s,
        _ => String::new(),
    });
    let business = ["Enterprise", "Education", "Server", "IoT"].iter().any(|k| ed.contains(k));
    match t.id {
        "skip-lock-screen" if !ed.is_empty() && !business => {
            Some("O Windows só respeita essa opção nas edições Enterprise e Education. No Home e no Pro ela não tem efeito.".into())
        }
        _ => None,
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

/// What applying one optimization did.
enum Outcome {
    /// Changed: these backups undo it.
    Applied(Vec<Backup>),
    /// The PC was already set this way; nothing changed and nothing to undo.
    Already,
}

/// Is a scheduled task enabled? None when it doesn't exist on this Windows.
fn task_enabled(path: &str) -> Option<bool> {
    let xml = win::cmd("schtasks.exe", &["/Query", "/TN", path, "/XML"]).ok()?;
    // the task's own switch is the <Enabled> inside <Settings> (triggers have their own)
    let settings = &xml[xml.find("<Settings>")?..];
    let flag = settings.find("<Enabled>").map(|i| &settings[i + 9..]);
    Some(!flag.is_some_and(|f| f.trim_start().starts_with("false")))
}

fn apply_one(t: &Tweak) -> Result<Outcome, String> {
    if needs_admin(t) && !win::is_admin() {
        return Err("Precisa de administrador: abra o Open Optimizer como administrador.".into());
    }
    let mut backups = Vec::new();
    let mut already = 0;
    let mut missing_tasks = 0;
    let mut tasks = 0;
    for op in &t.ops {
        let r: Result<(), String> = (|| {
            match op {
                Op::Reg(h, p, n, v) => {
                    let prev = win::reg_read(*h, p, n);
                    let want = RegData::from_val(v);
                    if prev.as_ref() == Some(&want) {
                        already += 1;
                        return Ok(());
                    }
                    backups.push(Backup::Reg { hive: (*h).into(), path: p.to_string(), name: n.to_string(), prev });
                    win::reg_write(*h, p, n, &want)?;
                }
                Op::Svc(name, start) => {
                    let p = svc_path(name);
                    if !win::key_exists(Hive::Hklm, &p) {
                        return Ok(());
                    }
                    let prev = win::reg_read(Hive::Hklm, &p, "Start");
                    if prev == Some(RegData::Dw(*start)) {
                        already += 1;
                        return Ok(());
                    }
                    backups.push(Backup::Reg { hive: HiveS::Hklm, path: p.clone(), name: "Start".into(), prev });
                    win::reg_write(Hive::Hklm, &p, "Start", &RegData::Dw(*start))?;
                }
                Op::Key(h, p) => {
                    let existed = win::key_exists(*h, p);
                    if existed && win::reg_read(*h, p, "") == Some(RegData::Sz(String::new())) {
                        already += 1;
                        return Ok(());
                    }
                    backups.push(Backup::Key { hive: (*h).into(), path: p.to_string(), existed });
                    win::key_create_default(*h, p)?;
                }
                Op::Task(path) => {
                    tasks += 1;
                    match task_enabled(path) {
                        None => missing_tasks += 1,
                        // already off: leave it, and don't turn it on when undoing
                        Some(false) => already += 1,
                        Some(true) => {
                            win::cmd("schtasks.exe", &["/Change", "/TN", path, "/Disable"])?;
                            backups.push(Backup::Task { path: path.to_string() });
                        }
                    }
                }
                Op::Ps(apply, revert) => {
                    let out = win::ps(apply)?;
                    let undo: Vec<&str> = out.lines().filter_map(|l| l.trim().strip_prefix("OO-REVERT:")).collect();
                    if !undo.is_empty() {
                        backups.push(Backup::Ps { revert: undo.join("\n") });
                    } else if out.lines().any(|l| l.trim() == "OO-ALREADY") {
                        already += 1;
                    } else if !revert.is_empty() {
                        backups.push(Backup::Ps { revert: revert.to_string() });
                    }
                }
            }
            Ok(())
        })();
        if let Err(e) = r {
            // leave the PC as it was: undo what this optimization already changed
            let _ = restore_backups(&backups);
            return Err(e);
        }
    }
    if backups.is_empty() {
        if tasks > 0 && missing_tasks == tasks && already == 0 {
            return Err("Estas tarefas não existem neste Windows.".into());
        }
        if already > 0 || missing_tasks > 0 {
            return Ok(Outcome::Already);
        }
    }
    Ok(Outcome::Applied(backups))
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
            Ok(Outcome::Already) => {
                // nothing changed, but remember it: options known only from the history (PowerShell,
                // scheduled tasks) would otherwise keep showing as pending, and every click would
                // seem to do nothing. No backups: there is nothing of ours to undo.
                hist.entries.push(Entry { id: t.id.into(), title: t.title.into(), kind: "already".into(), at: now(), active: true, backups: vec![] });
                rep.already.push(id.clone());
            }
            Ok(Outcome::Applied(backups)) => {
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

#[cfg(test)]
mod checks {
    /// Reads a few scheduled tasks the way apply does (needs OO_TASK_CHECK; reads only).
    #[test]
    fn task_states() {
        if std::env::var_os("OO_TASK_CHECK").is_none() {
            return;
        }
        for p in [
            r"\Microsoft\Windows\Device Information\Device",
            r"\Microsoft\Windows\Defrag\ScheduledDefrag",
            r"\Microsoft\Windows\Nao\Existe",
            r"\Microsoft\Windows\Application Experience\Microsoft Compatibility Appraiser",
        ] {
            println!("{p} => {:?}", super::task_enabled(p));
        }
    }
}

#[cfg(test)]
mod already_set {
    //! The bug where clicking an option did nothing: the PC was already set that way, the app
    //! said nothing and kept showing it as pending.
    use super::*;
    use crate::catalog::{Op, Restart, Risk, Tweak};

    #[test]
    fn already_set_option_is_remembered_and_reported() {
        // PowerShell options need administrator (the GitHub test machine is one)
        if !win::is_admin() {
            eprintln!("already_set: pulado, precisa de administrador (roda completo no GitHub)");
            return;
        }
        // a history of its own, never the real one
        let dir = std::env::temp_dir().join(format!("oo-test-already-{}", std::process::id()));
        unsafe { std::env::set_var("APPDATA", &dir) };
        let tweaks = vec![Tweak {
            id: "test-already",
            cat: "test",
            title: "Teste",
            desc: "",
            warn: None,
            risk: Risk::Low,
            restart: Restart::None,
            ops: vec![Op::Ps("Write-Output 'OO-ALREADY'", "")],
        }];
        let mut hist = History::default();
        assert_eq!(status(&tweaks[0], &hist), TState::NotApplied);
        let rep = apply(&tweaks, &["test-already".to_string()], &mut hist, false);
        assert!(rep.failed.is_empty(), "falhou: {:?}", rep.failed);
        assert!(rep.applied.is_empty());
        assert_eq!(rep.already, vec!["test-already".to_string()], "tem que avisar que já estava assim");
        assert_eq!(status(&tweaks[0], &hist), TState::Applied, "depois do clique a opção tem que aparecer como ativa");
        let e = &hist.entries[hist.active_for("test-already").expect("lembrada no histórico")];
        assert_eq!(e.kind, "already");
        assert!(e.backups.is_empty(), "nada nosso para desfazer");
        // "Esquecer" takes it off without touching anything
        let i = hist.active_for("test-already").unwrap();
        revert_entry(i, &mut hist).expect("esquecer");
        assert_eq!(status(&tweaks[0], &hist), TState::NotApplied);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
