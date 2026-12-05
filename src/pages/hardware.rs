//! BIOS / Hardware: readings that can only be fixed in the BIOS or the hardware (XMP, dual
//! channel, PCIe link, ReBAR, HPET, Secure Boot, TPM...), with where to find each one.

use eframe::egui::{self, RichText};
use serde_json::Value;

use crate::app::{bold, take, App, Job, Page};
use crate::ui;
use crate::win;

#[derive(Clone, Copy, PartialEq)]
pub enum Level {
    Ok,
    Attention,
    Info,
    Unknown,
}

#[derive(Clone)]
pub struct Reading {
    pub group: &'static str,
    pub label: &'static str,
    pub value: String,
    pub level: Level,
    pub fix: &'static str,
    pub bios_path: &'static str,
}

#[derive(Default)]
pub struct State {
    pub job: Option<Job<Result<Value, String>>>,
    pub data: Option<Value>,
    pub readings: Vec<Reading>,
    pub error: Option<String>,
    pub tab: usize,
    started: bool,
}

impl State {
    pub fn score(&self) -> Option<f32> {
        let rs: Vec<&Reading> = self.readings.iter().filter(|r| matches!(r.level, Level::Ok | Level::Attention)).collect();
        if rs.is_empty() {
            return None;
        }
        let ok = rs.iter().filter(|r| r.level == Level::Ok).count();
        Some(50.0 + 50.0 * ok as f32 / rs.len() as f32)
    }
    pub fn security_score(&self) -> Option<f32> {
        let rs: Vec<&Reading> = self.readings.iter().filter(|r| r.group == "Firmware e segurança" && r.level != Level::Unknown).collect();
        if rs.is_empty() {
            return None;
        }
        let ok = rs.iter().filter(|r| r.level == Level::Ok).count();
        Some(55.0 + 45.0 * ok as f32 / rs.len() as f32)
    }
}

pub const SCRIPT: &str = r#"
$o = [ordered]@{}
$o.modules = @(Get-CimInstance Win32_PhysicalMemory -ErrorAction SilentlyContinue | Select-Object Manufacturer, PartNumber, Capacity, Speed, ConfiguredClockSpeed, SMBIOSMemoryType)
$o.slots = (Get-CimInstance Win32_PhysicalMemoryArray -ErrorAction SilentlyContinue | Where-Object { $_.Use -eq 3 } | Measure-Object -Property MemoryDevices -Sum).Sum
$o.cpu = Get-CimInstance Win32_Processor -ErrorAction SilentlyContinue | Select-Object -First 1 Name, NumberOfCores, NumberOfLogicalProcessors, MaxClockSpeed, VirtualizationFirmwareEnabled
$b = try { bcdedit /enum '{current}' | Out-String } catch { '' }
$o.platformClock = if ($b -match '(?im)^\s*useplatformclock\s+(\S+)') { if ($matches[1] -match '(?i)^(yes|sim|true|1)$') { 'yes' } else { 'no' } } else { 'absent' }
$o.firmware = if ($env:firmware_type) { [string]$env:firmware_type } elseif ($b -match '(?i)winload\.efi') { 'UEFI' } elseif ($b -match '(?i)winload\.exe') { 'Legacy' } else { $null }
$o.secureBoot = try { [string](Confirm-SecureBootUEFI) } catch { 'unknown' }
$o.tpm = try { Get-Tpm | Select-Object TpmPresent, TpmEnabled } catch { $null }
$o.tpmVersion = try { (Get-CimInstance -Namespace root/cimv2/security/microsofttpm -ClassName Win32_Tpm -ErrorAction Stop).SpecVersion } catch { $null }
$o.board = Get-CimInstance Win32_BaseBoard -ErrorAction SilentlyContinue | Select-Object -First 1 Manufacturer, Product
$o.model = try { $cs = Get-CimInstance Win32_ComputerSystem; "$($cs.Manufacturer) $($cs.Model)" } catch { $null }
$bi = Get-CimInstance Win32_BIOS -ErrorAction SilentlyContinue | Select-Object -First 1
$o.biosVersion = [string]$bi.SMBIOSBIOSVersion
$o.biosVendor = [string]$bi.Manufacturer
$o.biosDate = if ($bi.ReleaseDate) { $bi.ReleaseDate.ToUniversalTime().ToString('yyyy-MM-dd') } else { $null }
$o.disks = @(Get-PhysicalDisk -ErrorAction SilentlyContinue | Select-Object FriendlyName, BusType, MediaType, Size)
$g = Get-CimInstance Win32_VideoController -ErrorAction SilentlyContinue | Where-Object { $_.PNPDeviceID -like 'PCI\*' } | Sort-Object AdapterRAM -Descending | Select-Object -First 1
$o.gpu = [string]$g.Name
$o.pcie = $null
if ($g) {
  $h = @{}
  Get-PnpDeviceProperty -InstanceId $g.PNPDeviceID -KeyName 'DEVPKEY_PciDevice_CurrentLinkWidth','DEVPKEY_PciDevice_MaxLinkWidth','DEVPKEY_PciDevice_CurrentLinkSpeed','DEVPKEY_PciDevice_MaxLinkSpeed' -ErrorAction SilentlyContinue | ForEach-Object { if ($null -ne $_.Data) { $h[$_.KeyName] = $_.Data } }
  $o.pcie = $h
}
$smi = @((Join-Path ([Environment]::GetFolderPath('System')) 'nvidia-smi.exe')) | Where-Object { Test-Path $_ } | Select-Object -First 1
$o.bar1 = if ($smi) { $t = (& $smi -q -d MEMORY | Out-String); $m = [regex]::Matches($t, 'BAR1 Memory Usage\s+Total\s*:\s*(\d+)\s*MiB'); if ($m.Count -ge 1) { [int]$m[0].Groups[1].Value } } else { $null }
$o.vm = try { (Get-CimInstance Win32_ComputerSystem).Model -match '(?i)virtual|vmware|kvm|qemu|hyper-v' } catch { $false }
$o | ConvertTo-Json -Depth 5 -Compress
"#;

pub fn start_scan(app: &mut App, ctx: &egui::Context) {
    if app.hw.job.is_some() {
        return;
    }
    app.hw.started = true;
    app.hw.job = Some(Job::spawn(ctx, || {
        let out = win::ps(SCRIPT)?;
        serde_json::from_str::<Value>(out.trim()).map_err(|e| format!("leitura inválida: {e}"))
    }));
}

pub fn poll(app: &mut App, ctx: &egui::Context) {
    if !app.hw.started {
        start_scan(app, ctx);
    }
    if let Some(r) = take(&mut app.hw.job) {
        match r {
            Ok(v) => {
                app.hw.readings = evaluate(&v, app);
                app.hw.data = Some(v);
                app.hw.error = None;
            }
            Err(e) => app.hw.error = Some(e),
        }
    }
}

fn s(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn arr(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Null => vec![],
        o => vec![o.clone()],
    }
}

fn evaluate(v: &Value, app: &App) -> Vec<Reading> {
    let mut r = vec![];
    let modules = arr(&v["modules"]);
    // memory speed
    if let Some(m) = modules.first() {
        let rated = m["Speed"].as_u64().unwrap_or(0);
        let conf = m["ConfiguredClockSpeed"].as_u64().unwrap_or(0);
        let ddr = match m["SMBIOSMemoryType"].as_u64().unwrap_or(0) {
            24 => "DDR3",
            26 => "DDR4",
            34 => "DDR5",
            _ => "RAM",
        };
        let (level, value) = if rated == 0 || conf == 0 {
            (Level::Unknown, "N/D".to_string())
        } else if conf + 100 < rated {
            (Level::Attention, format!("{ddr} rodando a {conf} MT/s de {rated} MT/s"))
        } else {
            (Level::Ok, format!("{ddr} a {conf} MT/s"))
        };
        r.push(Reading { group: "Memória", label: "RAM (XMP/EXPO)", value, level, fix: "Ative o perfil XMP (Intel) ou EXPO (AMD) para a RAM rodar na velocidade da etiqueta.", bios_path: "Ai Tweaker / OC / Extreme Tweaker > Memory Profile > XMP/EXPO" });
    }
    let slots = v["slots"].as_u64().unwrap_or(0);
    let n = modules.len() as u64;
    let (level, value) = match (n, slots) {
        (0, _) => (Level::Unknown, "N/D".into()),
        (1, s) if s >= 2 => (Level::Attention, format!("1 pente em {s} slots")),
        (1, _) => (Level::Info, "1 pente".into()),
        (k, s) => (Level::Ok, format!("{k} pentes em {} slots", s.max(k))),
    };
    r.push(Reading { group: "Memória", label: "Dual channel", value, level, fix: "Com um pente só, a RAM roda em canal único e entrega metade da banda. Use dois pentes iguais nos slots indicados no manual (normalmente A2 e B2).", bios_path: "Hardware: manual da placa-mãe > Memory configuration" });
    // cpu
    let cpu = &v["cpu"];
    let cores = cpu["NumberOfCores"].as_u64().unwrap_or(app.info.cores as u64);
    let threads = cpu["NumberOfLogicalProcessors"].as_u64().unwrap_or(app.info.threads as u64);
    r.push(Reading {
        group: "Processador",
        label: "HT / SMT",
        value: format!("{cores} núcleos / {threads} threads"),
        level: if threads > cores { Level::Ok } else { Level::Info },
        fix: "Se o seu processador suporta Hyper-Threading/SMT e ele aparece desligado, ligue na BIOS.",
        bios_path: "Advanced > CPU Configuration > Hyper-Threading / SMT Mode",
    });
    let virt = cpu["VirtualizationFirmwareEnabled"].as_bool();
    r.push(Reading {
        group: "Processador",
        label: "VT-x / SVM",
        value: match virt { Some(true) => "Ligada".into(), Some(false) => "Desligada".into(), None => "N/D".into() },
        level: if virt.is_some() { Level::Info } else { Level::Unknown },
        fix: "A virtualização só é necessária para WSL, Android e máquinas virtuais. Não muda o desempenho de jogos.",
        bios_path: "Advanced > CPU Configuration > Intel Virtualization / SVM Mode",
    });
    let pc = s(&v["platformClock"]);
    r.push(Reading {
        group: "Processador",
        label: "Timer (HPET)",
        value: match pc.as_str() { "yes" => "HPET forçado no boot".into(), "no" => "Desligado no boot".into(), _ => "Padrão do Windows".into() },
        level: if pc == "yes" { Level::Attention } else { Level::Ok },
        fix: "O HPET forçado aumenta a latência. Use o ajuste \"Remover o HPET forçado no boot\" no FPS Boost.",
        bios_path: "FPS Boost > CPU e Kernel",
    });
    // graphics & storage
    let pcie = &v["pcie"];
    let cw = pcie["DEVPKEY_PciDevice_CurrentLinkWidth"].as_u64();
    let mw = pcie["DEVPKEY_PciDevice_MaxLinkWidth"].as_u64();
    let (level, value) = match (cw, mw) {
        (Some(c), Some(m)) if c < m => (Level::Attention, format!("x{c} de x{m}")),
        (Some(c), Some(_)) => (Level::Ok, format!("x{c}")),
        _ => (Level::Unknown, "N/D".into()),
    };
    r.push(Reading { group: "Vídeo e armazenamento", label: "GPU (PCIe)", value, level, fix: "A placa de vídeo está usando menos linhas PCIe do que suporta. Confira se ela está no slot principal (o mais próximo do processador) e bem encaixada.", bios_path: "Advanced > PCI Subsystem Settings > PCIe Speed" });
    let bar = v["bar1"].as_u64();
    r.push(Reading {
        group: "Vídeo e armazenamento",
        label: "ReBAR / SAM",
        value: match bar { Some(b) if b > 256 => format!("Ativo ({b} MiB)"), Some(b) => format!("Desligado ({b} MiB)"), None => "N/D".into() },
        level: match bar { Some(b) if b > 256 => Level::Ok, Some(_) => Level::Attention, None => Level::Unknown },
        fix: "Ative Above 4G Decoding e Re-Size BAR na BIOS para a CPU acessar toda a memória da placa de vídeo.",
        bios_path: "Advanced > PCI Subsystem Settings > Above 4G Decoding + Re-Size BAR Support",
    });
    let disks = arr(&v["disks"]);
    let nvme = disks.iter().any(|d| s(&d["BusType"]).eq_ignore_ascii_case("NVMe") || d["BusType"].as_u64() == Some(17));
    let hdd = disks.iter().any(|d| s(&d["MediaType"]).eq_ignore_ascii_case("HDD") || d["MediaType"].as_u64() == Some(3));
    r.push(Reading {
        group: "Vídeo e armazenamento",
        label: "NVMe (PCIe)",
        value: if disks.is_empty() { "N/D".into() } else { disks.iter().map(|d| s(&d["FriendlyName"])).collect::<Vec<_>>().join(", ") },
        level: if disks.is_empty() { Level::Unknown } else if nvme { Level::Ok } else if hdd { Level::Attention } else { Level::Info },
        fix: "Jogos e Windows em HD mecânico carregam muito mais devagar. Um SSD NVMe é a troca que mais se sente.",
        bios_path: "Hardware",
    });
    // firmware
    let fw = s(&v["firmware"]);
    r.push(Reading {
        group: "Firmware e segurança",
        label: "CSM",
        value: if fw.is_empty() { "N/D".into() } else if fw == "UEFI" { "UEFI (CSM desligado)".into() } else { "Legacy (CSM ligado)".into() },
        level: if fw.is_empty() { Level::Unknown } else if fw == "UEFI" { Level::Ok } else { Level::Attention },
        fix: "O modo Legacy/CSM impede Secure Boot e ReBAR. Converter para UEFI exige disco GPT (mbr2gpt).",
        bios_path: "Boot > CSM (Compatibility Support Module) > Disabled",
    });
    let sb = s(&v["secureBoot"]);
    r.push(Reading {
        group: "Firmware e segurança",
        label: "Secure Boot",
        value: match sb.as_str() { "True" => "Ligado".into(), "False" => "Desligado".into(), _ => "N/D".into() },
        level: match sb.as_str() { "True" => Level::Ok, "False" => Level::Attention, _ => Level::Unknown },
        fix: "Vários anti-cheats (Valorant, Battlefield 6, Call of Duty) exigem Secure Boot ligado.",
        bios_path: "Boot > Secure Boot > Enabled (OS Type: Windows UEFI)",
    });
    let tpm_on = v["tpm"]["TpmPresent"].as_bool() == Some(true) && v["tpm"]["TpmEnabled"].as_bool() == Some(true);
    let tver = s(&v["tpmVersion"]);
    r.push(Reading {
        group: "Firmware e segurança",
        label: "TPM 2.0",
        value: if v["tpm"].is_null() { "N/D".into() } else if tpm_on { format!("Ligado {}", tver.split(',').next().unwrap_or("")) } else { "Desligado".into() },
        level: if v["tpm"].is_null() { Level::Unknown } else if tpm_on { Level::Ok } else { Level::Attention },
        fix: "O Windows 11 e alguns anti-cheats exigem TPM 2.0. Ligue o fTPM (AMD) ou PTT (Intel).",
        bios_path: "Advanced > Trusted Computing / AMD fTPM / Intel PTT",
    });
    let bd = s(&v["biosDate"]);
    let year: i32 = bd.get(0..4).and_then(|y| y.parse().ok()).unwrap_or(0);
    r.push(Reading {
        group: "Firmware e segurança",
        label: "BIOS",
        value: format!("{} {} {}", s(&v["biosVendor"]), s(&v["biosVersion"]), if bd.is_empty() { String::new() } else { format!("({bd})") }),
        level: if year == 0 { Level::Unknown } else if year < 2024 { Level::Attention } else { Level::Ok },
        fix: "BIOS com mais de dois anos costuma ter microcódigo antigo e menos compatibilidade de memória. Baixe a versão nova no site da placa-mãe.",
        bios_path: "Tool > EZ Flash / Q-Flash / M-Flash",
    });
    r
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    ui::page_header(ui, &p, "Hardware e BIOS", "O que só se resolve na BIOS ou no hardware, lido neste PC.");
    let board = app.hw.data.as_ref().map(|v| format!("{} {}", s(&v["board"]["Manufacturer"]), s(&v["board"]["Product"]))).unwrap_or_default();
    let ok = app.hw.readings.iter().filter(|r| r.level == Level::Ok).count();
    let att = app.hw.readings.iter().filter(|r| r.level == Level::Attention).count();
    let total = app.hw.readings.len();
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::icon_tile(ui, "🖥", p.primary_ink, p.primary_subtle, 52.0);
            ui.vertical(|ui| {
                ui::section_label(ui, &p, "Placa-mãe");
                ui.label(RichText::new(if board.trim().is_empty() { "Placa-mãe não identificada".to_string() } else { board.clone() }).size(20.0).family(bold()));
                ui::faint(ui, &p, &format!("Processador: {}  ·  Vídeo: {}", app.info.cpu, if app.info.gpu.is_empty() { "—" } else { &app.info.gpu }));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let running = app.hw.job.is_some();
                if ui::ghost_btn(ui, &p, if running { "Lendo…" } else { "Analisar de novo" }, !running).clicked() {
                    start_scan(app, &ctx);
                }
                if running {
                    ui.spinner();
                }
            });
        });
        ui.add_space(8.0);
        // state bar
        if total > 0 {
            let w = ui.available_width();
            let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 10.0), egui::Sense::hover());
            let seg = w / total as f32;
            for (i, rd) in app.hw.readings.iter().enumerate() {
                let c = match rd.level {
                    Level::Ok => p.success,
                    Level::Attention => p.warning,
                    Level::Info => p.primary,
                    Level::Unknown => p.disabled,
                };
                let rr = egui::Rect::from_min_size(rect.left_top() + egui::vec2(seg * i as f32 + 1.0, 0.0), egui::vec2(seg - 2.0, 10.0));
                ui.painter().rect_filled(rr, egui::CornerRadius::same(3), c);
            }
            ui.horizontal(|ui| {
                ui::faint(ui, &p, &format!("{ok} de {total} leituras no estado certo"));
                ui::pill(ui, "Certo", p.success_ink, p.success_subtle);
                ui::pill(ui, "Ajustar", p.warning_ink, p.warning_subtle);
                ui::pill(ui, "Informativo", p.primary_ink, p.primary_subtle);
                ui::pill(ui, "Não lido", p.text3, p.bg2);
            });
        }
        if let Some(e) = &app.hw.error {
            ui::faint(ui, &p, &format!("Não foi possível ler o hardware: {e}"));
        }
        if app.hw.data.as_ref().is_some_and(|v| v["vm"].as_bool() == Some(true)) {
            ui::faint(ui, &p, "Este Windows roda numa máquina virtual. O hardware é o do hipervisor, então nenhum achado aqui vale para a máquina real.");
        }
    });
    ui.add_space(12.0);
    ui::segmented(ui, &p, &mut app.hw.tab, &["Leituras", "Passo a passo"]);
    ui.add_space(10.0);
    if app.hw.tab == 1 {
        ui::card(ui, &p, |ui| {
            ui::title(ui, &p, if att == 0 { "Tudo certo" } else { "O que ajustar" });
            if att == 0 {
                ui::muted(ui, &p, "Nenhuma leitura pede ajuste na BIOS.");
            }
            let mut goto = false;
            for rd in app.hw.readings.iter().filter(|r| r.level == Level::Attention) {
                ui.separator();
                ui.label(RichText::new(format!("{} · {}", rd.label, rd.value)).family(bold()).color(p.warning_ink));
                ui::muted(ui, &p, rd.fix);
                ui.horizontal(|ui| {
                    ui::faint(ui, &p, "Onde fica na BIOS:");
                    ui.label(RichText::new(rd.bios_path).size(12.5).color(p.text));
                });
                if rd.bios_path.starts_with("FPS Boost") && ui.small_button("Ir aplicar ›").clicked() {
                    goto = true;
                }
            }
            if goto {
                app.page = Page::Tweaks;
            }
        });
        return;
    }
    for group in ["Memória", "Processador", "Vídeo e armazenamento", "Firmware e segurança"] {
        let rs: Vec<Reading> = app.hw.readings.iter().filter(|r| r.group == group).cloned().collect();
        if rs.is_empty() && app.hw.job.is_none() {
            continue;
        }
        ui::card(ui, &p, |ui| {
            ui::title(ui, &p, group);
            if rs.is_empty() {
                ui.spinner();
            }
            for rd in rs {
                ui.separator();
                ui.horizontal(|ui| {
                    ui.add_sized([150.0, 20.0], egui::Label::new(RichText::new(rd.label).family(bold())));
                    ui.label(RichText::new(&rd.value).color(p.text2));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (t, fg, bg) = match rd.level {
                            Level::Ok => ("Certo", p.success_ink, p.success_subtle),
                            Level::Attention => ("Ajustar", p.warning_ink, p.warning_subtle),
                            Level::Info => ("Informativo", p.primary_ink, p.primary_subtle),
                            Level::Unknown => ("N/D", p.text3, p.bg2),
                        };
                        ui::pill(ui, t, fg, bg).on_hover_text(format!("{}\nOnde fica na BIOS: {}", rd.fix, rd.bios_path));
                    });
                });
            }
        });
        ui.add_space(10.0);
    }
}
