//! Controladores: driver updates offered by Windows Update, and old Driver Store packages that a
//! newer version already replaced.

use std::collections::{HashMap, HashSet};

use eframe::egui::{self, RichText};

use crate::app::{bold, take, App, ConfirmKind, Job, Modal};
use crate::pages::cleanup;
use crate::ui;
use crate::win;

#[derive(Clone)]
pub struct DriverUpdate {
    pub id: String,
    pub title: String,
    pub device: String,
    pub class: String,
    pub provider: String,
    pub current: String,
    pub date: String,
    pub size: String,
}

#[derive(Clone)]
pub struct StalePkg {
    pub inf: String,
    pub original: String,
    pub provider: String,
    pub class: String,
    pub version: String,
    pub size: u64,
}

#[derive(Default)]
pub struct State {
    pub updates: Vec<DriverUpdate>,
    pub wu_disabled: bool,
    pub stale: Vec<StalePkg>,
    pub sel_updates: HashSet<String>,
    pub sel_stale: HashSet<String>,
    pub scan_job: Option<Job<Result<(bool, Vec<DriverUpdate>), String>>>,
    pub stale_job: Option<Job<Result<Vec<StalePkg>, String>>>,
    pub apply_job: Option<Job<Vec<String>>>,
    pub scanned: bool,
    pub stale_scanned: bool,
    pub error: Option<String>,
}

pub const WU_SCRIPT: &str = r#"
$disabled = $false
try { if ((Get-ItemProperty 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate' -Name ExcludeWUDriversInQualityUpdate -ErrorAction Stop).ExcludeWUDriversInQualityUpdate -eq 1) { $disabled = $true } } catch {}
$s = New-Object -ComObject Microsoft.Update.Session
$r = $s.CreateUpdateSearcher().Search("IsInstalled=0 AND Type='Driver' AND IsHidden=0")
$inst = @{}
try { foreach ($d in (Get-CimInstance Win32_PnPSignedDriver)) { if ($d.HardWareID -and -not $inst.ContainsKey($d.HardWareID)) { $inst[$d.HardWareID] = $d.DriverVersion } } } catch {}
"DISABLED`t$disabled"
foreach ($u in $r.Updates) {
  $hw = [string]$u.DriverHardwareID; $cur = ''; if ($hw -and $inst.ContainsKey($hw)) { $cur = $inst[$hw] }
  $mb = [math]::Round($u.MaxDownloadSize / 1MB, 1)
  $date = ''; if ($u.DriverVerDate) { $date = $u.DriverVerDate.ToString('yyyy-MM-dd') }
  "$($u.Identity.UpdateID)`t$($u.Title)`t$($u.DriverModel)`t$($u.DriverClass)`t$($u.DriverProvider)`t$cur`t$date`t$mb MB"
}
"#;

pub const STALE_SCRIPT: &str = r#"
$inuse = @{}
foreach ($d in (Get-CimInstance Win32_PnPSignedDriver)) { if ($d.InfName) { $inuse[$d.InfName.ToLower()] = $true } }
foreach ($d in (Get-WindowsDriver -Online)) {
  $used = $inuse.ContainsKey(([string]$d.Driver).ToLower())
  "$($d.Driver)`t$($d.OriginalFileName)`t$($d.ProviderName)`t$($d.ClassName)`t$($d.Version)`t$used"
}
"#;

fn ver_key(v: &str) -> Vec<u64> {
    v.split('.').map(|x| x.trim().parse().unwrap_or(0)).collect()
}

pub fn poll(app: &mut App, ctx: &egui::Context) {
    let s = &mut app.drivers;
    if let Some(r) = take(&mut s.scan_job) {
        s.scanned = true;
        match r {
            Ok((dis, v)) => {
                s.wu_disabled = dis;
                s.sel_updates = v.iter().filter(|u| !app.settings.ignored_drivers.contains(&u.id)).map(|u| u.id.clone()).collect();
                s.updates = v;
                s.error = None;
            }
            Err(e) => s.error = Some(e),
        }
    }
    if let Some(r) = take(&mut s.stale_job) {
        s.stale_scanned = true;
        match r {
            Ok(v) => {
                s.sel_stale = v.iter().map(|x| x.inf.clone()).collect();
                s.stale = v;
            }
            Err(e) => s.error = Some(e),
        }
    }
    if let Some(lines) = take(&mut app.drivers.apply_job) {
        app.modal = Some(Modal::Result { title: "Controladores".into(), lines });
        let c = ctx.clone();
        start_scan(app, &c);
        start_stale(app, &c);
    }
}

pub fn start_scan(app: &mut App, ctx: &egui::Context) {
    app.drivers.scan_job = Some(Job::spawn(ctx, || {
        let out = win::ps(WU_SCRIPT)?;
        let mut dis = false;
        let mut v = vec![];
        for l in out.lines() {
            let f: Vec<&str> = l.split('\t').collect();
            if f.first() == Some(&"DISABLED") {
                dis = f.get(1).is_some_and(|x| x.trim() == "True");
                continue;
            }
            if f.len() >= 8 {
                v.push(DriverUpdate {
                    id: f[0].into(),
                    title: f[1].into(),
                    device: f[2].into(),
                    class: f[3].into(),
                    provider: f[4].into(),
                    current: f[5].into(),
                    date: f[6].into(),
                    size: f[7].trim().into(),
                });
            }
        }
        Ok((dis, v))
    }));
}

pub fn start_stale(app: &mut App, ctx: &egui::Context) {
    app.drivers.stale_job = Some(Job::spawn(ctx, || {
        let out = win::ps(STALE_SCRIPT)?;
        let mut all: Vec<(String, String, String, String, String, bool)> = vec![];
        for l in out.lines() {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() >= 6 {
                all.push((f[0].into(), f[1].into(), f[2].into(), f[3].into(), f[4].into(), f[5].trim() == "True"));
            }
        }
        let mut by: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, d) in all.iter().enumerate() {
            let base = std::path::Path::new(&d.1).file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
            by.entry(base).or_default().push(i);
        }
        let mut stale = vec![];
        for idxs in by.values() {
            if idxs.len() < 2 {
                continue;
            }
            let newest = idxs.iter().max_by(|a, b| ver_key(&all[**a].4).cmp(&ver_key(&all[**b].4))).copied().unwrap();
            for &i in idxs {
                let d = &all[i];
                if i == newest || d.5 {
                    continue;
                }
                let folder = std::path::Path::new(&d.1).parent().map(|p| p.to_path_buf()).unwrap_or_default();
                stale.push(StalePkg {
                    inf: d.0.clone(),
                    original: std::path::Path::new(&d.1).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default(),
                    provider: d.2.clone(),
                    class: d.3.clone(),
                    version: d.4.clone(),
                    size: cleanup::dir_size(&folder, None).0,
                });
            }
        }
        stale.sort_by(|a, b| b.size.cmp(&a.size));
        Ok(stale)
    }));
}

pub fn apply(app: &mut App, ctx: &egui::Context) {
    let ups: Vec<String> = app.drivers.sel_updates.iter().cloned().collect();
    let pkgs: Vec<String> = app.drivers.sel_stale.iter().cloned().collect();
    let rp = app.settings.restore_point;
    app.drivers.apply_job = Some(Job::spawn(ctx, move || {
        let mut lines = vec![];
        if rp && (!ups.is_empty() || !pkgs.is_empty()) {
            if let Err(e) = crate::engine::create_restore_point() {
                lines.push(format!("Ponto de restauração não criado: {e}"));
            }
        }
        if !ups.is_empty() {
            let ids = ups.iter().map(|i| format!("'{i}'")).collect::<Vec<_>>().join(",");
            let script = format!(
                "$want = @({ids}); $s = New-Object -ComObject Microsoft.Update.Session; $r = $s.CreateUpdateSearcher().Search(\"IsInstalled=0 AND Type='Driver'\"); \
                 $c = New-Object -ComObject Microsoft.Update.UpdateColl; foreach ($u in $r.Updates) {{ if ($want -contains $u.Identity.UpdateID) {{ $u.AcceptEula() | Out-Null; $c.Add($u) | Out-Null }} }}; \
                 if ($c.Count -eq 0) {{ 'NADA'; return }}; $d = $s.CreateUpdateDownloader(); $d.Updates = $c; $d.Download() | Out-Null; \
                 $i = $s.CreateUpdateInstaller(); $i.Updates = $c; $res = $i.Install(); \"OK`t$($c.Count)`t$($res.ResultCode)`t$($res.RebootRequired)\""
            );
            match win::ps(&script) {
                Ok(o) => {
                    let f: Vec<&str> = o.trim().split('\t').collect();
                    if f.first() == Some(&"OK") {
                        lines.push(format!("{} atualização(ões) de driver instalada(s).", f.get(1).unwrap_or(&"0")));
                        if f.get(3).is_some_and(|x| x.trim() == "True") {
                            lines.push("Reinicie o PC para concluir a instalação.".into());
                        }
                    } else {
                        lines.push("O Windows Update não ofereceu mais essas atualizações.".into());
                    }
                }
                Err(e) => lines.push(format!("Falha ao instalar atualizações: {e}")),
            }
        }
        let mut removed = 0;
        for p in &pkgs {
            match win::cmd("pnputil.exe", &["/delete-driver", p]) {
                Ok(_) => removed += 1,
                Err(e) => lines.push(format!("{p}: {}", e.lines().last().unwrap_or("falhou"))),
            }
        }
        if !pkgs.is_empty() {
            lines.insert(0, format!("{removed} pacote(s) antigo(s) removido(s) do Driver Store."));
        }
        lines
    }));
}

pub fn updates_card(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::title(ui, &p, &format!("Atualizações disponíveis ({})", app.drivers.updates.len()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let running = app.drivers.scan_job.is_some();
                if ui::ghost_btn(ui, &p, if running { "Consultando o Windows Update…" } else if app.drivers.scanned { "Analisar de novo" } else { "Analisar controladores" }, !running).clicked() {
                    start_scan(app, &ctx);
                }
                if running {
                    ui.spinner();
                }
            });
        });
        ui::faint(ui, &p, "Drivers assinados e distribuídos pela Microsoft. Compare a versão instalada com a oferecida; nada é instalado antes de você confirmar.");
        if app.drivers.wu_disabled {
            ui::faint(ui, &p, "Aviso: as atualizações de driver do Windows Update estão desligadas por política neste PC.");
        }
        if let Some(e) = &app.drivers.error {
            ui::faint(ui, &p, &format!("Erro: {e}"));
        }
        if app.drivers.scanned && app.drivers.updates.is_empty() {
            ui::muted(ui, &p, "Nenhuma atualização de driver disponível. Seus drivers estão em dia.");
        }
        let mut ignore = None;
        for u in app.drivers.updates.clone() {
            ui.separator();
            let ignored = app.settings.ignored_drivers.contains(&u.id);
            ui.horizontal(|ui| {
                let mut s = app.drivers.sel_updates.contains(&u.id);
                if ui.add_enabled(!ignored, egui::Checkbox::new(&mut s, "")).changed() {
                    if s {
                        app.drivers.sel_updates.insert(u.id.clone());
                    } else {
                        app.drivers.sel_updates.remove(&u.id);
                    }
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new(if u.device.is_empty() { &u.title } else { &u.device }).family(bold()));
                    ui::faint(ui, &p, &format!("{} · {} · {}", u.provider, u.class, u.size));
                    ui::faint(ui, &p, &format!("Instalada: {}  →  Oferecida: {}", if u.current.is_empty() { "Desconhecida" } else { &u.current }, u.date));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(if ignored { "Restaurar" } else { "Ignorar" }).clicked() {
                        ignore = Some((u.id.clone(), !ignored));
                    }
                });
            });
        }
        if let Some((id, ig)) = ignore {
            if ig {
                app.settings.ignored_drivers.push(id.clone());
                app.drivers.sel_updates.remove(&id);
            } else {
                app.settings.ignored_drivers.retain(|x| x != &id);
            }
            app.settings.save();
        }
    });
}

pub fn stale_card(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::title(ui, &p, &format!("Pacotes antigos ({})", app.drivers.stale.len()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let running = app.drivers.stale_job.is_some();
                if ui::ghost_btn(ui, &p, if running { "Lendo os pacotes do Driver Store…" } else { "Procurar drivers antigos" }, !running && app.admin).clicked() {
                    start_stale(app, &ctx);
                }
                if running {
                    ui.spinner();
                }
            });
        });
        ui::faint(ui, &p, "Pacotes do Driver Store que um dispositivo já substituiu por uma versão mais nova. O driver em uso nunca entra na lista.");
        if !app.admin {
            ui::faint(ui, &p, "Precisa do modo administrador.");
        }
        if app.drivers.stale_scanned && app.drivers.stale.is_empty() {
            ui::muted(ui, &p, "Nenhum driver antigo para remover.");
        }
        let total: u64 = app.drivers.stale.iter().filter(|s| app.drivers.sel_stale.contains(&s.inf)).map(|s| s.size).sum();
        if !app.drivers.stale.is_empty() {
            ui.horizontal(|ui| {
                ui::pill(ui, &format!("{} a recuperar", ui::fmt_bytes(total)), p.primary_ink, p.primary_subtle);
                if ui::danger_btn(ui, &p, &format!("Remover pacote antigo ({})", app.drivers.sel_stale.len()), !app.drivers.sel_stale.is_empty() && app.drivers.apply_job.is_none()).clicked() {
                    app.drivers.sel_updates.clear();
                    app.modal = Some(Modal::Confirm {
                        title: "Remover drivers antigos?".into(),
                        body: format!("Vamos remover {} pacote(s) do Driver Store. Antes, o Open Optimizer cria um ponto de restauração.", app.drivers.sel_stale.len()),
                        action: "Remover".into(),
                        kind: ConfirmKind::DriverChanges,
                    });
                }
            });
        }
        for s in app.drivers.stale.clone() {
            ui.separator();
            ui.horizontal(|ui| {
                let mut sel = app.drivers.sel_stale.contains(&s.inf);
                if ui.checkbox(&mut sel, "").changed() {
                    if sel {
                        app.drivers.sel_stale.insert(s.inf.clone());
                    } else {
                        app.drivers.sel_stale.remove(&s.inf);
                    }
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new(format!("{} ({})", s.original, s.inf)).family(bold()));
                    ui::faint(ui, &p, &format!("{} · {} · versão {}", s.provider, s.class, s.version));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(ui::fmt_bytes(s.size));
                });
            });
        }
    });
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    ui::page_header(ui, &p, "Gestor de controladores", "Atualizações de driver do Windows Update e pacotes antigos do Driver Store.");
    let ctx = ui.ctx().clone();
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Mantenha seus drivers em ordem").size(18.0).family(bold()));
                ui::faint(ui, &p, "Analise, revise a seleção e só então aplique as mudanças.");
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let n = app.drivers.sel_updates.len() + app.drivers.sel_stale.len();
                let running = app.drivers.apply_job.is_some();
                if ui::primary_btn(ui, &p, if running { "Aplicando..." } else { "Aplicar mudanças selecionadas" }, n > 0 && !running && app.admin).clicked() {
                    app.modal = Some(Modal::Confirm {
                        title: "Instalar atualizações de driver".into(),
                        body: format!(
                            "Isto vai instalar {} atualização(ões) de driver e remover {} pacote(s) antigo(s). Instalar driver pode exigir reiniciar o PC, e a tela pode piscar durante a troca. Antes de começar, o Open Optimizer cria um ponto de restauração.",
                            app.drivers.sel_updates.len(),
                            app.drivers.sel_stale.len()
                        ),
                        action: "Aplicar".into(),
                        kind: ConfirmKind::DriverChanges,
                    });
                }
                if ui::ghost_btn(ui, &p, "Analisar controladores", app.drivers.scan_job.is_none()).clicked() {
                    start_scan(app, &ctx);
                    if app.admin {
                        start_stale(app, &ctx);
                    }
                }
            });
        });
        ui.horizontal(|ui| {
            ui::stat_tile(ui, &p, "Atualizações disponíveis", &if app.drivers.scanned { app.drivers.updates.len().to_string() } else { "—".into() }, p.primary_ink);
            ui::stat_tile(ui, &p, "Pacotes antigos", &if app.drivers.stale_scanned { app.drivers.stale.len().to_string() } else { "—".into() }, p.warning_ink);
            let space: u64 = app.drivers.stale.iter().map(|s| s.size).sum();
            ui::stat_tile(ui, &p, "Espaço recuperável", &ui::fmt_bytes(space), p.success_ink);
        });
        if !app.admin {
            ui::faint(ui, &p, "Instalar e remover drivers precisa do modo administrador.");
        }
    });
    ui.add_space(12.0);
    updates_card(app, ui);
    ui.add_space(12.0);
    stale_card(app, ui);
}
