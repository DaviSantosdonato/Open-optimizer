//! Rede: measure the public DNS servers, switch to the fastest (reversibly), clean the network
//! caches and apply the network tweaks.

use std::collections::HashMap;

use eframe::egui::{self, RichText};

use crate::app::{bold, ping_once, take, App, Job};
use crate::catalog::DNS_PROVIDERS;
use crate::engine::{self, Backup, History};
use crate::pages::tweaks;
use crate::ui;
use crate::win;

#[derive(Default, Clone)]
pub struct NetInfo {
    pub adapter: String,
    pub ip: String,
    pub gateway: String,
    pub dns: Vec<String>,
    pub dhcp: bool,
}

#[derive(Default)]
pub struct State {
    pub info: Option<NetInfo>,
    pub info_job: Option<Job<NetInfo>>,
    pub bench: HashMap<String, Option<f32>>,
    pub bench_job: Option<Job<HashMap<String, Option<f32>>>>,
    pub switch_job: Option<Job<Result<String, String>>>,
    pub clean_job: Option<Job<(bool, bool)>>,
    pub clean_msg: Option<String>,
    pub gw_ping: Option<f32>,
}

pub fn poll(app: &mut App, ctx: &egui::Context) {
    let s = &mut app.net;
    if let Some(i) = take(&mut s.info_job) {
        s.info = Some(i);
    }
    if let Some(b) = take(&mut s.bench_job) {
        s.bench = b;
    }
    if let Some((dns, arp)) = take(&mut s.clean_job) {
        s.clean_msg = Some(match (dns, arp) {
            (true, true) => "Cache DNS e tabela ARP esvaziados. O Windows os reconstrói sozinho.".into(),
            (true, false) => "Cache DNS esvaziado, mas a tabela ARP não pôde ser limpa (precisa de administrador).".into(),
            (false, true) => "Tabela ARP esvaziada, mas o cache DNS não pôde ser limpo.".into(),
            _ => "Não foi possível limpar o cache DNS nem a tabela ARP.".into(),
        });
    }
    if let Some(r) = take(&mut app.net.switch_job) {
        match r {
            Ok(m) => app.toast(ctx, m, true),
            Err(e) => app.toast(ctx, format!("Não foi possível trocar o DNS: {e}"), false),
        }
        app.history = History::load();
        load_info(app, ctx);
    }
}

pub fn load_info(app: &mut App, ctx: &egui::Context) {
    app.net.info_job = Some(Job::spawn(ctx, || {
        let out = win::ps(
            "$c = Get-NetIPConfiguration | Where-Object { $_.IPv4DefaultGateway -and $_.NetAdapter.Status -eq 'Up' } | Select-Object -First 1\n\
             if ($c) { $d = (Get-NetIPInterface -InterfaceIndex $c.InterfaceIndex -AddressFamily IPv4).Dhcp\n\
             \"$($c.InterfaceAlias)`t$($c.IPv4Address.IPAddress | Select-Object -First 1)`t$($c.IPv4DefaultGateway.NextHop | Select-Object -First 1)`t$(($c.DNSServer | Where-Object AddressFamily -eq 2).ServerAddresses -join ',')`t$d\" }",
        )
        .unwrap_or_default();
        let mut it = out.trim().split('\t');
        NetInfo {
            adapter: it.next().unwrap_or("").into(),
            ip: it.next().unwrap_or("").into(),
            gateway: it.next().unwrap_or("").into(),
            dns: it.next().unwrap_or("").split(',').filter(|s| !s.is_empty()).map(|s| s.to_string()).collect(),
            dhcp: it.next().unwrap_or("").trim().eq_ignore_ascii_case("Enabled"),
        }
    }));
}

fn start_bench(app: &mut App, ctx: &egui::Context) {
    app.net.bench.clear();
    app.net.bench_job = Some(Job::spawn(ctx, || {
        let handles: Vec<_> = DNS_PROVIDERS
            .iter()
            .map(|(n, ip, _)| {
                let (n, ip) = (n.to_string(), ip.to_string());
                std::thread::spawn(move || {
                    // best of two pings
                    let a = ping_once(&ip);
                    let b = ping_once(&ip);
                    let best = match (a, b) {
                        (Some(x), Some(y)) => Some(x.min(y)),
                        (x, y) => x.or(y),
                    };
                    (n, best)
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    }));
}

fn switch_dns(app: &mut App, ctx: &egui::Context, name: Option<(String, String, String)>) {
    let flush = app.settings.flush_dns_after;
    let renew = app.settings.renew_ip_after;
    app.net.switch_job = Some(Job::spawn(ctx, move || {
        // Record how each adapter was set before changing it, so the change can be undone.
        let snapshot = win::ps(
            "Get-NetAdapter -Physical | Where-Object Status -eq 'Up' | ForEach-Object {\n\
             $p = 'HKLM:\\SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters\\Interfaces\\' + $_.InterfaceGuid\n\
             $s = [string](Get-ItemProperty -LiteralPath $p -Name NameServer -ErrorAction SilentlyContinue).NameServer\n\
             if ($s) { $l = ($s -split '[,; ]+' | Where-Object { $_ } | ForEach-Object { \"'$_'\" }) -join ','; \"Set-DnsClientServerAddress -InterfaceIndex $($_.ifIndex) -ServerAddresses ($l)\" }\n\
             else { \"Set-DnsClientServerAddress -InterfaceIndex $($_.ifIndex) -ResetServerAddresses\" } }",
        )?;
        let revert = snapshot.lines().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join("; ");
        let (script, msg, title) = match &name {
            Some((n, a, b)) => (
                format!("Get-NetAdapter -Physical | Where-Object Status -eq 'Up' | ForEach-Object {{ Set-DnsClientServerAddress -InterfaceIndex $_.ifIndex -ServerAddresses ('{a}','{b}') }}"),
                format!("DNS alterado para {n}."),
                format!("DNS: {n}"),
            ),
            None => (
                "Get-NetAdapter -Physical | Where-Object Status -eq 'Up' | ForEach-Object { Set-DnsClientServerAddress -InterfaceIndex $_.ifIndex -ResetServerAddresses }".to_string(),
                "DNS restaurado para automático (DHCP).".to_string(),
                "DNS automático".to_string(),
            ),
        };
        win::ps(&script)?;
        if flush {
            let _ = win::cmd("ipconfig.exe", &["/flushdns"]);
        }
        if renew {
            let _ = win::cmd("ipconfig.exe", &["/renew"]);
        }
        let mut hist = History::load();
        if !revert.is_empty() {
            engine::record(&mut hist, "dns", &title, "dns", vec![Backup::Ps { revert }]);
        }
        Ok(msg)
    }));
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    ui::page_header(ui, &p, "Rede", "Meça os principais servidores DNS públicos e troque para o mais rápido de forma reversível.");
    if app.net.info.is_none() && app.net.info_job.is_none() {
        load_info(app, &ctx);
    }
    let info = app.net.info.clone().unwrap_or_default();
    let current_name = DNS_PROVIDERS
        .iter()
        .find(|(_, a, b)| info.dns.iter().any(|d| d == a || d == b))
        .map(|(n, _, _)| n.to_string());

    ui::responsive_columns(ui, 2, 340.0, |ui, col| {
        if col == 0 {
        ui::card(ui, &p, |ui| {
            ui::section_label(ui, &p, "DNS em uso");
            let label = current_name.clone().unwrap_or_else(|| if info.dns.is_empty() { "Lendo…".into() } else if info.dhcp { "Automático".into() } else { "Personalizado".into() });
            ui.label(RichText::new(label).size(24.0).family(bold()));
            ui::faint(ui, &p, &info.dns.join("  ·  "));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui::pill(ui, if info.dhcp { "DHCP ativado" } else { "DHCP desativado" }, p.text2, p.bg2);
                if !info.adapter.is_empty() {
                    ui::pill(ui, &info.adapter, p.text2, p.bg2);
                }
            });
            // best
            let best = app.net.bench.iter().filter_map(|(n, v)| v.map(|v| (n.clone(), v))).min_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
            ui.add_space(6.0);
            match (&best, &current_name) {
                (Some((n, ms)), cur) => {
                    let cur_ms = cur.as_ref().and_then(|c| app.net.bench.get(c).copied().flatten());
                    if cur.as_deref() == Some(n.as_str()) {
                        ui::muted(ui, &p, &format!("Você já usa o mais rápido entre {} servidores medidos ({ms:.0} ms).", DNS_PROVIDERS.len()));
                    } else if let Some(c) = cur_ms {
                        ui::muted(ui, &p, &format!("{n}: ping de {ms:.0} ms, {:.0} ms a menos.", (c - ms).max(0.0)));
                    } else {
                        ui::muted(ui, &p, &format!("{n} é o mais rápido: ping de {ms:.0} ms."));
                    }
                }
                _ => {
                    ui::faint(ui, &p, "Rode a análise para comparar com outros DNS.");
                }
            }
        });
        } else {
        ui::card(ui, &p, |ui| {
            ui::section_label(ui, &p, "Rota da conexão");
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for (i, (t, v)) in [("Este PC", info.ip.clone()), ("Gateway", info.gateway.clone()), ("DNS", info.dns.first().cloned().unwrap_or_default()), ("Internet", if app.live.ping.is_empty() { "Sem conexão".into() } else { "Conectado".into() })]
                    .iter()
                    .enumerate()
                {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(*t).family(bold()));
                        ui::faint(ui, &p, if v.is_empty() { "—" } else { v });
                    });
                    if i < 3 {
                        ui.label(RichText::new("→").color(p.text3));
                    }
                }
            });
            ui.add_space(8.0);
            ui.separator();
            ui::title(ui, &p, "Limpar cache de rede");
            ui::faint(ui, &p, "Use quando um site não abre ou um jogo não conecta.");
            ui.horizontal(|ui| {
                let running = app.net.clean_job.is_some();
                if ui::ghost_btn(ui, &p, if running { "Limpando" } else { "Limpar cache de rede" }, !running).clicked() {
                    app.net.clean_job = Some(Job::spawn(&ctx, || {
                        let dns = win::cmd("ipconfig.exe", &["/flushdns"]).is_ok();
                        let arp = win::ps("try { Get-NetNeighbor -ErrorAction Stop | Remove-NetNeighbor -Confirm:$false -ErrorAction Stop } catch { & \"$env:SystemRoot\\System32\\netsh.exe\" interface ip delete arpcache | Out-Null; if ($LASTEXITCODE -ne 0) { throw 'arp' } }").is_ok();
                        (dns, arp)
                    }));
                }
                if running {
                    ui.spinner();
                }
            });
            if let Some(m) = &app.net.clean_msg {
                ui::faint(ui, &p, m);
            }
        });
        }
    });
    ui.add_space(12.0);

    ui::card(ui, &p, |ui| {
        let wide = ui.available_width() > 860.0;
        let mut buttons = |ui: &mut egui::Ui, app: &mut App| {
            let running = app.net.bench_job.is_some();
            if ui::primary_btn(ui, &p, if running { "Analisando…" } else { "Analisar DNS" }, !running).clicked() {
                start_bench(app, &ctx);
            }
            if ui::ghost_btn(ui, &p, "Restaurar DNS automático", app.net.switch_job.is_none()).clicked() {
                switch_dns(app, &ctx, None);
            }
        };
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui::title(ui, &p, "Benchmark DNS");
                ui::faint(ui, &p, "Ping até cada servidor DNS: o atraso que você sente ao abrir sites e conectar em jogos.");
            });
            if wide {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| buttons(ui, app));
            }
        });
        if !wide {
            // narrow window: the buttons get a row of their own
            ui.add_space(6.0);
            ui.horizontal(|ui| buttons(ui, app));
        }
        ui.horizontal(|ui| {
            if ui.checkbox(&mut app.settings.flush_dns_after, "Limpar DNS após aplicar").changed() {
                app.settings.save();
            }
            if ui.checkbox(&mut app.settings.renew_ip_after, "Renovar IP após aplicar (reconecta por alguns segundos)").changed() {
                app.settings.save();
            }
        });
        ui.add_space(4.0);
        if app.net.bench.is_empty() && app.net.bench_job.is_none() {
            ui::muted(ui, &p, "Clique em \"Analisar DNS\" para medir os provedores.");
        }
        let mut rows: Vec<(&str, &str, &str, Option<f32>)> =
            DNS_PROVIDERS.iter().map(|(n, a, b)| (*n, *a, *b, app.net.bench.get(*n).copied().flatten())).collect();
        if !app.net.bench.is_empty() {
            rows.sort_by(|x, y| match (x.3, y.3) {
                (Some(a), Some(b)) => a.partial_cmp(&b).unwrap(),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                _ => std::cmp::Ordering::Equal,
            });
        }
        let fastest = rows.first().and_then(|r| r.3.map(|_| r.0));
        let maxms = rows.iter().filter_map(|r| r.3).fold(1.0f32, f32::max);
        let mut choose = None;
        let busy = app.net.switch_job.is_some();
        for (n, a, b, ms) in &rows {
            ui.separator();
            ui.horizontal(|ui| {
                ui.add_sized([170.0, 20.0], egui::Label::new(RichText::new(*n).family(bold())));
                ui.add_sized([210.0, 20.0], egui::Label::new(RichText::new(format!("{a}  ·  {b}")).size(12.0).color(p.text3)));
                if Some(*n) == fastest {
                    ui::pill(ui, "Mais rápido", p.success_ink, p.success_subtle);
                }
                if current_name.as_deref() == Some(*n) {
                    ui::pill(ui, "Aplicado", p.primary_ink, p.primary_subtle);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(!busy && current_name.as_deref() != Some(*n), egui::Button::new("Escolher")).clicked() {
                        choose = Some((n.to_string(), a.to_string(), b.to_string()));
                    }
                    match ms {
                        Some(v) => {
                            ui.add_sized([60.0, 20.0], egui::Label::new(RichText::new(format!("{v:.0} ms")).family(bold())));
                            let w = 120.0;
                            let (r, _) = ui.allocate_exact_size(egui::vec2(w, 6.0), egui::Sense::hover());
                            ui.painter().rect_filled(r, 3, p.bg2);
                            let mut f = r;
                            f.set_width(w * (v / maxms).clamp(0.03, 1.0));
                            ui.painter().rect_filled(f, 3, if Some(*n) == fastest { p.success } else { p.primary });
                        }
                        None if app.net.bench_job.is_some() => {
                            ui.spinner();
                        }
                        None if !app.net.bench.is_empty() => {
                            ui::faint(ui, &p, "Sem resposta");
                        }
                        None => {}
                    }
                });
            });
        }
        if let Some(c) = choose {
            switch_dns(app, &ctx, Some(c));
        }
    });
    ui.add_space(12.0);
    let ids: Vec<&str> = app.tweaks.iter().filter(|t| t.cat == "network").map(|t| t.id).collect();
    tweaks::group_card(app, ui, "Tweaks de rede", "Ajustes reversíveis para a sua conexão. Gaming / baixa latência.", &ids);
}
