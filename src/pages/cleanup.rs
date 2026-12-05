//! Limpeza: measure first, then remove only what is ticked. Also Windows components, empty
//! folders, disk usage and ghost devices.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use eframe::egui::{self, RichText};

use crate::app::{bold, take, App, ConfirmKind, Job, Modal};
use crate::ui;
use crate::win;

pub struct Item {
    pub id: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub review: bool,
}

pub const ITEMS: &[Item] = &[
    Item { id: "temp-user", title: "Arquivos temporários", desc: "Pasta de temporários do seu usuário.", review: false },
    Item { id: "temp-windows", title: "Temporários do Windows", desc: "Pasta de temporários do sistema.", review: false },
    Item { id: "windows-update", title: "Cache do Windows Update", desc: "Instaladores já aplicados. Baixa de novo se precisar.", review: false },
    Item { id: "delivery-optimization", title: "Otimização de Entrega", desc: "Atualizações em cache para compartilhar na rede.", review: false },
    Item { id: "internet-cache", title: "Cache da internet do Windows", desc: "Conteúdo da web guardado pelo Windows. Baixado de novo quando preciso.", review: false },
    Item { id: "service-temp", title: "Temporários dos serviços", desc: "Arquivos temporários das contas dos serviços do Windows.", review: false },
    Item { id: "system-caches", title: "Caches do sistema", desc: "WinSAT e logs de uso do .NET. Os serviços refazem sozinhos.", review: false },
    Item { id: "crash-dumps", title: "Relatórios de erro", desc: "Despejos de memória e relatórios de falhas.", review: false },
    Item { id: "thumbnail-cache", title: "Cache de miniaturas", desc: "Miniaturas do Explorador. Recriadas ao abrir as pastas.", review: false },
    Item { id: "browser-cache", title: "Cache dos navegadores", desc: "Chrome, Edge, Brave, Opera, Vivaldi e Firefox. Nunca senhas, histórico ou logins.", review: false },
    Item { id: "app-cache", title: "Cache de apps", desc: "Discord, Teams, Slack e VS Code. Só o cache, nunca conversas.", review: false },
    Item { id: "launcher-cache", title: "Cache de launchers de jogos", desc: "Cache da Steam, Epic, Battle.net e GOG.", review: false },
    Item { id: "windows-log-files", title: "Logs do Windows", desc: "Logs do sistema. Recriados quando necessário.", review: false },
    Item { id: "recent-items", title: "Itens recentes", desc: "Só o histórico de arquivos abertos, não os arquivos.", review: false },
    Item { id: "recycle-bin", title: "Lixeira", desc: "Esvazia a Lixeira do Windows.", review: false },
    Item { id: "prefetch", title: "Prefetch", desc: "Dados que aceleram a abertura dos programas. Limpar deixa a próxima abertura mais lenta.", review: true },
    Item { id: "font-cache", title: "Cache de fontes", desc: "Refeito pelo Windows, mas programas com muitas fontes abrem mais devagar na próxima vez.", review: true },
    Item { id: "directx-shader-cache", title: "Cache de shaders da GPU", desc: "Shaders já compilados. Limpar faz os jogos travarem até recompilar. Útil depois de trocar o driver.", review: true },
    Item { id: "defender-history", title: "Histórico de análises do Defender", desc: "O registro do que o antivírus já analisou.", review: true },
    Item { id: "dev-cache", title: "Cache de desenvolvimento", desc: "npm, pnpm, Yarn, pip, NuGet, Gradle, Cargo e Go. Só o cache global, nunca projetos.", review: true },
    Item { id: "windows-installer-cache", title: "Cache do Windows Installer", desc: "Patches antigos. Reparar programas pode pedir a mídia original.", review: true },
    Item { id: "windows-old", title: "Windows.old", desc: "Instalação anterior do Windows. Remover impede voltar à versão antiga.", review: true },
    Item { id: "downloads", title: "Downloads", desc: "Conteúdo da sua pasta Downloads.", review: true },
    Item { id: "screenshots", title: "Capturas de tela", desc: "Conteúdo de Imagens > Capturas de tela.", review: true },
];

fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_default()
}

pub fn paths_for(id: &str) -> Vec<PathBuf> {
    let local = env("LOCALAPPDATA");
    let roaming = env("APPDATA");
    let win = env("WINDIR");
    let pd = env("ProgramData");
    let home = env("USERPROFILE");
    let sysdrive = env("SystemDrive");
    let v: Vec<String> = match id {
        "temp-user" => vec![env("TEMP")],
        "temp-windows" => vec![format!(r"{win}\Temp")],
        "windows-update" => vec![format!(r"{win}\SoftwareDistribution\Download")],
        "delivery-optimization" => vec![
            format!(r"{win}\ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization\Cache"),
            format!(r"{win}\SoftwareDistribution\DeliveryOptimization"),
        ],
        "prefetch" => vec![format!(r"{win}\Prefetch")],
        "internet-cache" => vec![format!(r"{local}\Microsoft\Windows\INetCache")],
        "font-cache" => vec![format!(r"{win}\ServiceProfiles\LocalService\AppData\Local\FontCache")],
        "service-temp" => vec![
            format!(r"{win}\ServiceProfiles\LocalService\AppData\Local\Temp"),
            format!(r"{win}\ServiceProfiles\NetworkService\AppData\Local\Temp"),
        ],
        "system-caches" => vec![format!(r"{win}\Performance\WinSAT\DataStore"), format!(r"{local}\Microsoft\CLR_v4.0\UsageLogs")],
        "defender-history" => vec![format!(r"{pd}\Microsoft\Windows Defender\Scans\History\Service")],
        "crash-dumps" => vec![
            format!(r"{win}\Minidump"),
            format!(r"{local}\CrashDumps"),
            format!(r"{pd}\Microsoft\Windows\WER\ReportArchive"),
            format!(r"{pd}\Microsoft\Windows\WER\ReportQueue"),
            format!(r"{local}\Microsoft\Windows\WER\ReportArchive"),
        ],
        "thumbnail-cache" => vec![format!(r"{local}\Microsoft\Windows\Explorer")],
        "directx-shader-cache" => vec![format!(r"{local}\D3DSCache"), format!(r"{local}\NVIDIA\DXCache"), format!(r"{local}\NVIDIA\GLCache"), format!(r"{local}\AMD\DxCache"), format!(r"{local}\AMD\GLCache")],
        "launcher-cache" => vec![
            format!(r"{local}\Steam\htmlcache"),
            format!(r"{local}\EpicGamesLauncher\Saved\webcache"),
            format!(r"{local}\EpicGamesLauncher\Saved\webcache_4430"),
            format!(r"{pd}\Battle.net\Agent\data\cache"),
            format!(r"{local}\GOG.com\Galaxy\webcache"),
        ],
        "browser-cache" => {
            let mut v = vec![];
            for b in [r"Google\Chrome", r"Microsoft\Edge", r"BraveSoftware\Brave-Browser", r"Vivaldi"] {
                for c in ["Cache", "Code Cache", "GPUCache"] {
                    v.push(format!(r"{local}\{b}\User Data\Default\{c}"));
                }
            }
            v.push(format!(r"{local}\Opera Software\Opera Stable\Cache"));
            if let Ok(rd) = std::fs::read_dir(format!(r"{local}\Mozilla\Firefox\Profiles")) {
                for e in rd.flatten() {
                    v.push(e.path().join("cache2").display().to_string());
                }
            }
            v
        }
        "app-cache" => vec![
            format!(r"{roaming}\discord\Cache"),
            format!(r"{roaming}\discord\Code Cache"),
            format!(r"{roaming}\Slack\Cache"),
            format!(r"{roaming}\Code\Cache"),
            format!(r"{roaming}\Code\CachedData"),
            format!(r"{local}\Packages\MSTeams_8wekyb3d8bbwe\LocalCache\Microsoft\MSTeams\EBWebView\Default\Cache"),
        ],
        "dev-cache" => vec![
            format!(r"{local}\npm-cache"),
            format!(r"{roaming}\npm-cache"),
            format!(r"{local}\pnpm-cache"),
            format!(r"{local}\Yarn\Cache"),
            format!(r"{local}\pip\cache"),
            format!(r"{home}\.nuget\packages"),
            format!(r"{home}\.gradle\caches"),
            format!(r"{home}\.cargo\registry\cache"),
            format!(r"{local}\go-build"),
        ],
        "windows-log-files" => vec![format!(r"{win}\Logs\CBS"), format!(r"{win}\Logs\DISM"), format!(r"{win}\Logs\WindowsUpdate"), format!(r"{win}\Panther")],
        "windows-installer-cache" => vec![format!(r"{win}\Installer\$PatchCache$")],
        "windows-old" => vec![format!(r"{sysdrive}\Windows.old")],
        "recent-items" => vec![format!(r"{roaming}\Microsoft\Windows\Recent")],
        "recycle-bin" => vec![format!(r"{sysdrive}\$Recycle.Bin")],
        "downloads" => vec![format!(r"{home}\Downloads")],
        "screenshots" => vec![format!(r"{home}\Pictures\Screenshots"), format!(r"{home}\OneDrive\Imagens\Capturas de tela")],
        _ => vec![],
    };
    v.into_iter().filter(|s| !s.is_empty()).map(PathBuf::from).collect()
}

fn only_files(id: &str) -> Option<&'static str> {
    match id {
        "thumbnail-cache" => Some("thumbcache_"),
        _ => None,
    }
}

pub fn dir_size(p: &Path, prefix: Option<&str>) -> (u64, u64) {
    let mut stack = vec![p.to_path_buf()];
    let (mut bytes, mut files) = (0u64, 0u64);
    let mut guard = 0;
    while let Some(d) = stack.pop() {
        guard += 1;
        if guard > 400_000 {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if prefix.is_none() {
                    stack.push(e.path());
                }
            } else if prefix.is_none_or(|pf| e.file_name().to_string_lossy().starts_with(pf)) {
                if let Ok(m) = e.metadata() {
                    bytes += m.len();
                    files += 1;
                }
            }
        }
    }
    (bytes, files)
}

/// Remove the contents of a folder; files changed in the last `keep_recent` are kept.
pub fn clean_dir(p: &Path, keep_recent: Duration, prefix: Option<&str>) -> u64 {
    let mut freed = 0;
    let Ok(rd) = std::fs::read_dir(p) else { return 0 };
    let now = SystemTime::now();
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let path = e.path();
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if prefix.is_some() {
                continue;
            }
            freed += clean_dir(&path, keep_recent, None);
            let _ = std::fs::remove_dir(&path);
        } else {
            if let Some(pf) = prefix {
                if !e.file_name().to_string_lossy().starts_with(pf) {
                    continue;
                }
            }
            let Ok(m) = e.metadata() else { continue };
            let recent = m.modified().ok().and_then(|t| now.duration_since(t).ok()).map(|age| age < keep_recent).unwrap_or(false);
            if recent {
                continue;
            }
            let len = m.len();
            if std::fs::remove_file(&path).is_ok() {
                freed += len;
            } else {
                // read-only files
                let mut perm = m.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                perm.set_readonly(false);
                let _ = std::fs::set_permissions(&path, perm);
                if std::fs::remove_file(&path).is_ok() {
                    freed += len;
                }
            }
        }
    }
    freed
}

pub fn measure(id: &str) -> u64 {
    paths_for(id).iter().map(|p| dir_size(p, only_files(id)).0).sum()
}

pub fn clean_item(id: &str) -> u64 {
    match id {
        "recycle-bin" => {
            let before = measure(id);
            let _ = win::ps("Clear-RecycleBin -Force -ErrorAction SilentlyContinue");
            before.saturating_sub(measure(id))
        }
        "windows-old" => {
            let before = measure(id);
            let p = format!(r"{}\Windows.old", env("SystemDrive"));
            let _ = win::cmd("cmd.exe", &["/c", "takeown", "/F", &p, "/R", "/A", "/D", "Y"]);
            let _ = win::cmd("cmd.exe", &["/c", "icacls", &p, "/grant", "*S-1-5-32-544:F", "/T", "/C", "/Q"]);
            let _ = std::fs::remove_dir_all(&p);
            before.saturating_sub(measure(id))
        }
        _ => {
            let keep = if id.starts_with("temp") || id == "service-temp" { Duration::from_secs(3600) } else { Duration::ZERO };
            paths_for(id).iter().map(|p| clean_dir(p, keep, only_files(id))).sum()
        }
    }
}

/// Used by the Quick Optimization: temporary files only.
pub fn quick_clean() -> u64 {
    ["temp-user", "temp-windows", "service-temp", "thumbnail-cache"].iter().map(|i| clean_item(i)).sum()
}

#[derive(Default)]
pub struct State {
    pub tab: usize,
    pub sizes: HashMap<String, u64>,
    pub selected: HashSet<String>,
    pub scan: Option<Job<HashMap<String, u64>>>,
    pub cleaning: Option<Job<(u64, Vec<String>)>>,
    pub last_freed: Option<u64>,
    pub scanned_once: bool,
    // components
    pub comp: Option<Job<Result<String, String>>>,
    pub comp_msg: Option<String>,
    // empty folders
    pub empty_job: Option<Job<Vec<PathBuf>>>,
    pub empty_progress: Arc<AtomicU64>,
    pub empty: Vec<PathBuf>,
    pub empty_scanned: bool,
    pub empty_remove: Option<Job<(usize, usize)>>,
    // disk
    pub disk_root: String,
    pub disk_job: Option<Job<Vec<(String, u64)>>>,
    pub disk_progress: Arc<AtomicU64>,
    pub disk: Vec<(String, u64)>,
    // ghost devices
    pub ghosts_job: Option<Job<Result<Vec<(String, String, String)>, String>>>,
    pub ghosts: Vec<(String, String, String)>,
    pub ghosts_sel: HashSet<String>,
    pub ghosts_scanned: bool,
    pub ghosts_remove: Option<Job<(usize, usize)>>,
}

pub fn poll(app: &mut App, ctx: &egui::Context) {
    let s = &mut app.clean;
    if let Some(m) = take(&mut s.scan) {
        s.selected = m.iter().filter(|(k, v)| **v > 0 && ITEMS.iter().any(|i| i.id == k.as_str() && !i.review)).map(|(k, _)| k.clone()).collect();
        s.sizes = m;
        s.scanned_once = true;
    }
    if let Some((freed, _)) = take(&mut s.cleaning) {
        s.last_freed = Some(freed);
        app.toast(ctx, format!("{} liberados.", ui::fmt_bytes(freed)), true);
        start_scan(app, ctx);
    }
    let s = &mut app.clean;
    if let Some(r) = take(&mut s.comp) {
        s.comp_msg = Some(match r {
            Ok(_) => "Os componentes substituídos foram removidos pelo Windows.".into(),
            Err(e) => format!("O Windows terminou sem liberar espaço, ou não terminou: {e}"),
        });
    }
    if let Some(v) = take(&mut s.empty_job) {
        s.empty = v;
        s.empty_scanned = true;
    }
    if let Some((ok, fail)) = take(&mut s.empty_remove) {
        s.empty.clear();
        s.empty_scanned = false;
        app.toast(ctx, format!("{ok} pasta(s) vazia(s) removidas. {fail} ficaram."), true);
    }
    let s = &mut app.clean;
    if let Some(v) = take(&mut s.disk_job) {
        s.disk = v;
    }
    if let Some(r) = take(&mut s.ghosts_job) {
        s.ghosts_scanned = true;
        match r {
            Ok(v) => s.ghosts = v,
            Err(e) => {
                s.ghosts.clear();
                app.toast(ctx, format!("Não foi possível listar os dispositivos: {e}"), false);
            }
        }
    }
    let s = &mut app.clean;
    if let Some((ok, fail)) = take(&mut s.ghosts_remove) {
        s.ghosts_sel.clear();
        app.toast(ctx, format!("{ok} dispositivo(s) removido(s). {fail} falharam."), fail == 0);
        start_ghosts(app, ctx);
    }
}

pub fn start_scan(app: &mut App, ctx: &egui::Context) {
    if app.clean.scan.is_some() {
        return;
    }
    app.clean.scan = Some(Job::spawn(ctx, || ITEMS.iter().map(|i| (i.id.to_string(), measure(i.id))).collect()));
}

pub fn clean(app: &mut App, ctx: &egui::Context, ids: Vec<String>) {
    if app.clean.cleaning.is_some() {
        return;
    }
    app.clean.cleaning = Some(Job::spawn(ctx, move || {
        let freed = ids.iter().map(|i| clean_item(i)).sum();
        (freed, ids)
    }));
}

pub fn components(app: &mut App, ctx: &egui::Context) {
    app.clean.comp_msg = None;
    app.clean.comp = Some(Job::spawn(ctx, || win::cmd("dism.exe", &["/Online", "/Cleanup-Image", "/StartComponentCleanup"])));
}

fn start_empty(app: &mut App, ctx: &egui::Context) {
    let prog = Arc::new(AtomicU64::new(0));
    app.clean.empty_progress = prog.clone();
    app.clean.empty_job = Some(Job::spawn(ctx, move || {
        let mut roots = vec![PathBuf::from(env("USERPROFILE"))];
        for l in b'D'..=b'Z' {
            let r = format!("{}:\\", l as char);
            if Path::new(&r).exists() {
                roots.push(PathBuf::from(r));
            }
        }
        let skip = ["appdata", "windows", "program files", "program files (x86)", "programdata", "$recycle.bin", "system volume information", "steamlibrary", ".git", "node_modules", "onedrive"];
        let mut found = vec![];
        let mut stack: Vec<(PathBuf, usize)> = roots.into_iter().map(|r| (r, 0)).collect();
        while let Some((d, depth)) = stack.pop() {
            prog.fetch_add(1, Ordering::Relaxed);
            if prog.load(Ordering::Relaxed) > 150_000 {
                break;
            }
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            let mut any = false;
            for e in rd.flatten() {
                any = true;
                let Ok(ft) = e.file_type() else { continue };
                if ft.is_dir() && !ft.is_symlink() && depth < 12 {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    if n.starts_with('.') || skip.contains(&n.as_str()) {
                        continue;
                    }
                    stack.push((e.path(), depth + 1));
                }
            }
            if !any && depth > 0 {
                found.push(d);
            }
        }
        found.sort();
        found
    }));
}

pub fn remove_empty(app: &mut App, ctx: &egui::Context) {
    let list = app.clean.empty.clone();
    app.clean.empty_remove = Some(Job::spawn(ctx, move || {
        let mut ok = 0;
        for d in &list {
            if std::fs::remove_dir(d).is_ok() {
                ok += 1;
            }
        }
        (ok, list.len() - ok)
    }));
}

fn start_disk(app: &mut App, ctx: &egui::Context, root: String) {
    let prog = Arc::new(AtomicU64::new(0));
    app.clean.disk_progress = prog.clone();
    app.clean.disk_root = root.clone();
    app.clean.disk.clear();
    app.clean.disk_job = Some(Job::spawn(ctx, move || {
        let mut out = vec![];
        let Ok(rd) = std::fs::read_dir(&root) else { return out };
        let mut loose = 0u64;
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                let (b, f) = dir_size(&e.path(), None);
                prog.fetch_add(f, Ordering::Relaxed);
                out.push((e.path().display().to_string(), b));
            } else if let Ok(m) = e.metadata() {
                loose += m.len();
            }
        }
        if loose > 0 {
            out.push(("Arquivos soltos nesta pasta".into(), loose));
        }
        out.sort_by(|a, b| b.1.cmp(&a.1));
        out
    }));
}

fn start_ghosts(app: &mut App, ctx: &egui::Context) {
    app.clean.ghosts_job = Some(Job::spawn(ctx, || {
        let out = win::ps("Get-PnpDevice | Where-Object { $_.Present -eq $false -and $_.Class -match '^(HIDClass|Keyboard|Mouse|USB|WPD|Modem|Ports|Biometric|SmartCardReader|Camera|Image|AudioEndpoint|MEDIA|Bluetooth|DiskDrive|Volume)$' } | ForEach-Object { \"$($_.InstanceId)`t$($_.FriendlyName)`t$($_.Class)\" }")?;
        Ok(out
            .lines()
            .filter_map(|l| {
                let mut it = l.split('\t');
                Some((it.next()?.trim().to_string(), it.next().unwrap_or("").trim().to_string(), it.next().unwrap_or("").trim().to_string()))
            })
            .filter(|t| !t.0.is_empty())
            .collect())
    }));
}

pub fn remove_ghosts(app: &mut App, ctx: &egui::Context, ids: Vec<String>) {
    app.clean.ghosts_remove = Some(Job::spawn(ctx, move || {
        let mut ok = 0;
        for id in &ids {
            if win::cmd("pnputil.exe", &["/remove-device", id]).is_ok() {
                ok += 1;
            }
        }
        (ok, ids.len() - ok)
    }));
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let subs = [
        "Analisamos primeiro e mostramos exatamente o que será removido. A remoção é definitiva.",
        "Limpeza do próprio Windows para componentes substituídos. Pode levar vários minutos.",
        "Ache pastas vazias nos seus discos. As que você remover são apagadas de vez.",
        "Remova pacotes de driver que já foram substituídos por uma versão mais nova e liberam espaço.",
        "Veja o que está pesando no disco, pasta por pasta. Só leitura: nada é apagado aqui.",
        "Remova dispositivos fantasma: hardware trocado que ainda aparece no Gerenciador de Dispositivos.",
    ];
    ui::page_header(ui, &p, "Limpeza", subs[app.clean.tab.min(5)]);
    ui::segmented(ui, &p, &mut app.clean.tab, &["Limpeza do sistema", "Componentes", "Pastas", "Drivers", "Espaço em disco", "Dispositivos"]);
    ui.add_space(12.0);
    match app.clean.tab {
        0 => system_tab(app, ui),
        1 => components_tab(app, ui),
        2 => empty_tab(app, ui),
        3 => crate::pages::drivers::stale_card(app, ui),
        4 => disk_tab(app, ui),
        _ => ghosts_tab(app, ui),
    }
}

fn system_tab(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    if !app.clean.scanned_once && app.clean.scan.is_none() {
        start_scan(app, &ctx);
    }
    let scanning = app.clean.scan.is_some();
    let cleaning = app.clean.cleaning.is_some();
    let total_sel: u64 = app.clean.selected.iter().map(|i| app.clean.sizes.get(i).copied().unwrap_or(0)).sum();
    let total_all: u64 = app.clean.sizes.values().sum();
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui::section_label(ui, &p, "Selecionado para limpar");
                ui.label(RichText::new(ui::fmt_bytes(total_sel)).size(30.0).family(bold()).color(p.primary_ink));
                ui::faint(ui, &p, &format!("{} encontrados no total", ui::fmt_bytes(total_all)));
                if let Some(f) = app.clean.last_freed {
                    ui::faint(ui, &p, &format!("Última limpeza: {} liberados", ui::fmt_bytes(f)));
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if cleaning { "Limpando…" } else { "Limpar selecionados" };
                if ui::primary_btn(ui, &p, label, !cleaning && !scanning && !app.clean.selected.is_empty()).clicked() {
                    let ids: Vec<String> = app.clean.selected.iter().cloned().collect();
                    app.modal = Some(Modal::Confirm {
                        title: "Limpar os itens selecionados?".into(),
                        body: format!("Vamos apagar {} em {} categoria(s). A remoção é definitiva; arquivos em uso ou criados há menos de 1 hora ficam.", ui::fmt_bytes(total_sel), ids.len()),
                        action: "Limpar".into(),
                        kind: ConfirmKind::Clean(ids),
                    });
                }
                if ui::ghost_btn(ui, &p, if scanning { "Analisando…" } else { "Analisar de novo" }, !scanning && !cleaning).clicked() {
                    start_scan(app, &ctx);
                }
                if scanning || cleaning {
                    ui.spinner();
                }
            });
        });
    });
    ui.add_space(10.0);
    for (title, review) in [("Recomendadas", false), ("Revise antes de limpar", true)] {
        ui::card(ui, &p, |ui| {
            ui::title(ui, &p, title);
            for it in ITEMS.iter().filter(|i| i.review == review) {
                ui.separator();
                ui.horizontal(|ui| {
                    let mut sel = app.clean.selected.contains(it.id);
                    if ui.checkbox(&mut sel, "").changed() {
                        if sel {
                            app.clean.selected.insert(it.id.into());
                        } else {
                            app.clean.selected.remove(it.id);
                        }
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new(it.title).family(bold()));
                        ui::faint(ui, &p, it.desc);
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        match app.clean.sizes.get(it.id) {
                            Some(0) => {
                                ui::pill(ui, "Vazio", p.text3, p.bg2);
                            }
                            Some(s) => {
                                ui.label(RichText::new(ui::fmt_bytes(*s)).family(bold()));
                            }
                            None => {
                                ui.spinner();
                            }
                        }
                    });
                });
            }
        });
        ui.add_space(10.0);
    }
}

fn components_tab(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    ui::card(ui, &p, |ui| {
        ui::title(ui, &p, "Componentes antigos do Windows");
        ui::muted(ui, &p, "Cada atualização deixa versões antigas guardadas no WinSxS. A limpeza do próprio Windows (DISM) remove só o que é seguro e nunca tira a opção de desinstalar atualizações já instaladas.");
        ui.add_space(8.0);
        let running = app.clean.comp.is_some();
        ui.horizontal(|ui| {
            if ui::primary_btn(ui, &p, if running { "Limpando, pode levar vários minutos" } else { "Limpar componentes antigos" }, !running && app.admin).clicked() {
                app.modal = Some(Modal::Confirm {
                    title: "Limpar componentes antigos?".into(),
                    body: "O Windows vai remover versões substituídas do repositório de componentes. Pode levar vários minutos.".into(),
                    action: "Limpar".into(),
                    kind: ConfirmKind::ComponentCleanup,
                });
            }
            if running {
                ui.spinner();
            }
        });
        if !app.admin {
            ui::faint(ui, &p, "Precisa do modo administrador.");
        }
        if let Some(m) = &app.clean.comp_msg {
            ui::muted(ui, &p, m);
        }
    });
}

fn empty_tab(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    ui::card(ui, &p, |ui| {
        ui::title(ui, &p, "Pastas vazias");
        ui::faint(ui, &p, "Procura na sua pasta de usuário e nos outros discos. O sistema, os programas, AppData e as bibliotecas de jogos ficam de fora.");
        ui.add_space(6.0);
        let running = app.clean.empty_job.is_some();
        ui.horizontal(|ui| {
            if ui::primary_btn(ui, &p, if app.clean.empty_scanned { "Procurar de novo" } else { "Procurar pastas vazias" }, !running).clicked() {
                start_empty(app, &ctx);
            }
            if running {
                ui.spinner();
                ui::faint(ui, &p, &format!("{} pastas verificadas", app.clean.empty_progress.load(Ordering::Relaxed)));
            }
            if !app.clean.empty.is_empty() && ui::danger_btn(ui, &p, &format!("Remover pastas ({})", app.clean.empty.len()), app.clean.empty_remove.is_none()).clicked() {
                app.modal = Some(Modal::Confirm {
                    title: "Remover pastas vazias?".into(),
                    body: format!("{} pasta(s) vazia(s) serão removidas. Cada uma é conferida de novo antes de sair.", app.clean.empty.len()),
                    action: "Remover".into(),
                    kind: ConfirmKind::RemoveEmptyFolders,
                });
            }
        });
        if app.clean.empty_scanned && app.clean.empty.is_empty() {
            ui::muted(ui, &p, "Nenhuma pasta vazia fora das áreas protegidas.");
        }
        for d in app.clean.empty.iter().take(200) {
            ui.horizontal(|ui| {
                ui.label(RichText::new(d.display().to_string()).size(12.5).color(p.text2));
                if ui.small_button("📂").on_hover_text("Mostrar no Explorador").clicked() {
                    win::open_path(&d.display().to_string());
                }
            });
        }
        if app.clean.empty.len() > 200 {
            ui::faint(ui, &p, &format!("Mostrando 200 de {}. A remoção vale para todas.", app.clean.empty.len()));
        }
    });
}

fn disk_tab(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    let drives: Vec<(String, u64, u64)> = app
        .live
        .disks
        .iter()
        .map(|d| (d.mount_point().display().to_string(), d.total_space(), d.available_space()))
        .collect();
    ui::card(ui, &p, |ui| {
        ui::title(ui, &p, "O que está ocupando o disco");
        for (m, t, f) in &drives {
            ui.horizontal(|ui| {
                ui.label(RichText::new(m).family(bold()));
                ui::faint(ui, &p, &format!("{} de {} usados · {} livres", ui::fmt_bytes(t - f), ui::fmt_bytes(*t), ui::fmt_bytes(*f)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Analisar disco").clicked() {
                        start_disk(app, &ctx, m.clone());
                    }
                });
            });
            ui::progress(ui, &p, if *t > 0 { (t - f) as f32 / *t as f32 } else { 0.0 }, p.chart3, 8.0);
        }
    });
    ui.add_space(10.0);
    if app.clean.disk_root.is_empty() {
        return;
    }
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::title(ui, &p, &app.clean.disk_root.clone());
            if let Some(parent) = Path::new(&app.clean.disk_root).parent() {
                if ui.small_button("‹ Voltar").clicked() {
                    start_disk(app, &ctx, parent.display().to_string());
                }
            }
        });
        if app.clean.disk_job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui::faint(ui, &p, &format!("{} arquivos medidos…", app.clean.disk_progress.load(Ordering::Relaxed)));
            });
        }
        let max = app.clean.disk.first().map(|d| d.1).unwrap_or(1).max(1);
        let mut go = None;
        for (path, size) in app.clean.disk.iter().take(25) {
            ui.horizontal(|ui| {
                let name = Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(path.clone());
                if Path::new(path).is_dir() {
                    if ui.link(RichText::new(name).family(bold())).clicked() {
                        go = Some(path.clone());
                    }
                } else {
                    ui.label(RichText::new(name).family(bold()));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if Path::new(path).is_dir() && ui.small_button("📂").on_hover_text("Mostrar no Explorador").clicked() {
                        win::open_path(path);
                    }
                    ui.label(ui::fmt_bytes(*size));
                });
            });
            ui::progress(ui, &p, *size as f32 / max as f32, p.primary, 4.0);
        }
        if let Some(g) = go {
            start_disk(app, &ctx, g);
        }
    });
}

fn ghosts_tab(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    ui::card(ui, &p, |ui| {
        ui::title(ui, &p, "Dispositivos fantasma");
        ui::faint(ui, &p, "Hardware que você trocou (mouse, headset, pendrive) mas cujo registro continua no Gerenciador de Dispositivos. Se for conectado de novo, o Windows o recria.");
        ui.add_space(6.0);
        let running = app.clean.ghosts_job.is_some();
        ui.horizontal(|ui| {
            if ui::primary_btn(ui, &p, "Procurar dispositivos fantasma", !running).clicked() {
                start_ghosts(app, &ctx);
            }
            if running {
                ui.spinner();
            }
            let sel: Vec<String> = app.clean.ghosts_sel.iter().cloned().collect();
            if !sel.is_empty() && ui::danger_btn(ui, &p, &format!("Remover ({})", sel.len()), app.admin && app.clean.ghosts_remove.is_none()).clicked() {
                app.modal = Some(Modal::Confirm {
                    title: format!("Remover {} dispositivo(s)?", sel.len()),
                    body: "O registro deles sai do Gerenciador de Dispositivos. Se forem conectados de novo, o Windows os recria.".into(),
                    action: "Remover".into(),
                    kind: ConfirmKind::RemoveGhosts(sel),
                });
            }
        });
        if !app.admin {
            ui::faint(ui, &p, "Remover precisa do modo administrador.");
        }
        if app.clean.ghosts_scanned && app.clean.ghosts.is_empty() {
            ui::muted(ui, &p, "Nenhum dispositivo fantasma encontrado.");
        }
        for (id, name, class) in app.clean.ghosts.clone() {
            ui.horizontal(|ui| {
                let mut s = app.clean.ghosts_sel.contains(&id);
                if ui.checkbox(&mut s, RichText::new(if name.is_empty() { &id } else { &name }).family(bold())).changed() {
                    if s {
                        app.clean.ghosts_sel.insert(id.clone());
                    } else {
                        app.clean.ghosts_sel.remove(&id);
                    }
                }
                ui::pill(ui, &class, p.text2, p.bg2);
            });
        }
    });
}
