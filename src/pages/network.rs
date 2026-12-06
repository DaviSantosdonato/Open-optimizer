//! Rede: measure the public DNS servers, switch to the fastest (reversibly), clean the network
//! caches and apply the network tweaks.

use std::collections::HashMap;

use eframe::egui::{self, RichText};

use crate::app::{bold, ping_once, take, App, Job};
use crate::catalog::DNS_PROVIDERS;
use crate::netmon::{self, NetMon, Phase};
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
    /// live speed, speed test and DNS response times (started when the page is first opened)
    pub mon: Option<NetMon>,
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
    ui::page_header(ui, &p, "Rede", "A velocidade da sua internet ao vivo, um teste de velocidade e os servidores DNS: meça, compare e troque para o mais rápido de forma reversível.");
    if app.net.info.is_none() && app.net.info_job.is_none() {
        load_info(app, &ctx);
    }
    let mut info = app.net.info.clone().unwrap_or_default();
    // developer aid: OO_DEMO_NET=1 shows made-up local addresses and public DNS (README screenshots
    // must not carry the network of whoever took them)
    if std::env::var_os("OO_DEMO_NET").is_some() && !info.dns.is_empty() {
        info = NetInfo {
            adapter: info.adapter.clone(),
            ip: "192.168.1.20".into(),
            gateway: "192.168.1.1".into(),
            dns: vec!["1.1.1.1".into(), "1.0.0.1".into()],
            dhcp: false,
        };
        app.net.info = Some(info.clone());
    }
    let mon = app.net.mon.get_or_insert_with(|| NetMon::start(&ctx));
    mon.touch();
    mon.set_dns(&info.dns);
    let probes = mon.shared.lock().unwrap().dns.clone();
    // developer aid: OO_NETTEST=1 starts a speed test as soon as the page opens (screenshots)
    static AUTO_TEST: std::sync::Once = std::sync::Once::new();
    if std::env::var_os("OO_NETTEST").is_some() {
        AUTO_TEST.call_once(|| mon.start_test());
    }
    speed_card(app, ui);
    ui.add_space(12.0);
    let current_name = DNS_PROVIDERS
        .iter()
        .find(|(_, a, b)| info.dns.iter().any(|d| d == a || d == b))
        .map(|(n, _, _)| n.to_string());

    ui::responsive_columns(ui, 2, 340.0, |ui, col| {
        if col == 0 {
        ui::card(ui, &p, |ui| {
            ui::section_label(ui, &p, "DNS em uso");
            let label = current_name.clone().unwrap_or_else(|| if info.dns.is_empty() { "Lendo…".into() } else if info.dhcp { "Do provedor".into() } else { "Personalizado".into() });
            ui.horizontal(|ui| {
                ui.label(RichText::new(label).size(24.0).family(bold()));
                if !probes.is_empty() {
                    ui::pill(ui, "● Ao vivo", p.success_ink, p.success_subtle);
                }
            });
            ui.add_space(4.0);
            for d in &probes {
                dns_row(ui, &p, d, &info, current_name.as_deref());
            }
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

/// Who a DNS server in use is: a known public one, the router (which passes questions on to the
/// provider's DNS), or the provider's own.
fn dns_role(ip: &str, info: &NetInfo, known: Option<&str>) -> String {
    if let Some((n, _, _)) = DNS_PROVIDERS.iter().find(|(_, a, b)| *a == ip || *b == ip) {
        return format!("{n} · DNS público");
    }
    let private = ip.starts_with("192.168.") || ip.starts_with("10.") || ip == info.gateway
        || ip.strip_prefix("172.").and_then(|r| r.split('.').next()).and_then(|o| o.parse::<u8>().ok()).is_some_and(|o| (16..=31).contains(&o));
    if private {
        "Roteador · repassa ao DNS do provedor".into()
    } else if info.dhcp && known.is_none() {
        "DNS do provedor de internet".into()
    } else {
        "DNS configurado".into()
    }
}

/// Color and word for a DNS answer time.
fn dns_quality(p: &ui::Pal, ms: f32) -> (egui::Color32, &'static str) {
    if ms < 25.0 {
        (p.success, "Rápido")
    } else if ms < 70.0 {
        (p.warning, "Razoável")
    } else {
        (p.danger, "Lento")
    }
}

/// One DNS server in use: who it is, its last answers as a small chart, and how long it takes
/// to answer now. Laid out in fixed slots (name | chart | time) so nothing ever sits on top of
/// the text; when the row is too narrow for the chart beside the text, the chart goes under it.
fn dns_row(ui: &mut egui::Ui, p: &ui::Pal, d: &netmon::DnsProbe, info: &NetInfo, known: Option<&str>) {
    let color = match d.last {
        Some(ms) => dns_quality(p, ms).0,
        None if d.misses > 0 => p.danger,
        None => p.text3,
    };
    let w = ui.available_width();
    let time_w = 78.0;
    let text_left = 24.0;
    let role = dns_role(&d.server, info, known);
    let role_galley = ui.painter().layout_no_wrap(role, egui::FontId::proportional(12.0), p.text3);
    let ip_galley = ui.painter().layout_no_wrap(d.server.clone(), egui::FontId::new(14.0, bold()), p.text);
    let text_w = role_galley.size().x.max(ip_galley.size().x);
    // the chart: up to 160 px between the text and the time
    let beside = (w - time_w - 16.0 - (text_left + text_w + 20.0)).min(160.0);
    let under = beside < 70.0;
    let h = if under { 46.0 + 30.0 } else { 46.0 };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let cy = rect.top() + 23.0;
    let right = rect.right();
    // status dot with a soft halo
    let dot = egui::pos2(rect.left() + 7.0, cy);
    painter.circle_filled(dot, 7.0, color.gamma_multiply(0.16));
    painter.circle_filled(dot, 3.5, color);
    // right slot: the time and its word
    match d.last {
        Some(ms) => {
            painter.text(egui::pos2(right, cy - 1.0), egui::Align2::RIGHT_BOTTOM, format!("{ms:.0} ms"), egui::FontId::new(17.0, bold()), p.text);
            painter.text(egui::pos2(right, cy + 1.0), egui::Align2::RIGHT_TOP, dns_quality(p, ms).1, egui::FontId::proportional(11.5), color);
        }
        None if d.misses > 0 => {
            painter.text(egui::pos2(right, cy), egui::Align2::RIGHT_CENTER, "sem resposta", egui::FontId::proportional(12.5), p.danger);
        }
        None => {
            painter.text(egui::pos2(right, cy), egui::Align2::RIGHT_CENTER, "medindo…", egui::FontId::proportional(12.5), p.text3);
        }
    }
    // left slot: address and role (cut short only if the row is really narrow)
    let tl = rect.left() + text_left;
    let clip = egui::Rect::from_min_max(egui::pos2(tl, rect.top()), egui::pos2((right - time_w - 12.0).max(tl + 40.0), rect.top() + 46.0));
    let tp = ui.painter_at(clip);
    tp.galley(egui::pos2(tl, cy - 1.0 - ip_galley.size().y), ip_galley, p.text);
    tp.galley(egui::pos2(tl, cy + 2.0), role_galley, p.text3);
    // the chart
    let chart = if under {
        egui::Rect::from_min_max(egui::pos2(tl, rect.top() + 48.0), egui::pos2(right - time_w - 12.0, rect.bottom() - 2.0))
    } else {
        let r = right - time_w - 16.0;
        egui::Rect::from_min_max(egui::pos2(r - beside, cy - 14.0), egui::pos2(r, cy + 14.0))
    };
    if d.history.len() > 1 {
        let hist: Vec<f32> = d.history.iter().copied().collect();
        let top = hist.iter().copied().fold(20.0f32, f32::max) * 1.15;
        ui.scope_builder(egui::UiBuilder::new().max_rect(chart), |ui| ui::sparkline(ui, p, &hist, top, color, chart.height()));
    } else {
        // first seconds: a faint line where the chart will grow
        let y = chart.bottom() - 3.0;
        painter.line_segment([egui::pos2(chart.left(), y), egui::pos2(chart.right(), y)], egui::Stroke::new(2.0, p.border));
    }
}

/// The live download / upload gauges and the speed test.
fn speed_card(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    let Some(mon) = &app.net.mon else { return };
    let (down, up, test) = {
        let s = mon.shared.lock().unwrap();
        (s.down.iter().copied().collect::<Vec<f32>>(), s.up.iter().copied().collect::<Vec<f32>>(), s.test.clone())
    };
    if test.running() {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
    let peak = |v: &[f32]| v.iter().copied().fold(0.0f32, f32::max);
    // the gauges glide between samples, and their scale grows with what they have seen
    let now_d = ctx.animate_value_with_time(egui::Id::new("net-down"), down.last().copied().unwrap_or(0.0), 0.45);
    let now_u = ctx.animate_value_with_time(egui::Id::new("net-up"), up.last().copied().unwrap_or(0.0), 0.45);
    let scale_d = ctx.animate_value_with_time(egui::Id::new("net-down-scale"), netmon::nice_scale(peak(&down).max(test.down_mbps.unwrap_or(0.0)).max(10.0)), 0.6);
    let scale_u = ctx.animate_value_with_time(egui::Id::new("net-up-scale"), netmon::nice_scale(peak(&up).max(test.up_mbps.unwrap_or(0.0)).max(10.0)), 0.6);
    let mut start = false;
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui::title(ui, &p, "Velocidade da internet");
            ui::pill(ui, "● Ao vivo", p.success_ink, p.success_subtle);
        });
        ui::faint(ui, &p, "O que está passando pela sua conexão agora, a cada meio segundo. O teste mede o máximo que ela aguenta.");
        ui.add_space(10.0);
        let gap = ui.spacing().item_spacing.x;
        if ui.available_width() >= 3.0 * 230.0 + 2.0 * gap {
            ui::responsive_columns(ui, 3, 230.0, |ui, col| match col {
                0 => gauge(ui, &p, "↓  Download", now_d, scale_d, p.primary, &down, test.phase == Phase::Download),
                1 => gauge(ui, &p, "↑  Upload", now_u, scale_u, p.chart5, &up, test.phase == Phase::Upload),
                _ => start = test_panel(ui, &p, &test),
            });
        } else {
            // narrower window: the two gauges side by side, the test below them
            ui::responsive_columns(ui, 2, 190.0, |ui, col| match col {
                0 => gauge(ui, &p, "↓  Download", now_d, scale_d, p.primary, &down, test.phase == Phase::Download),
                _ => gauge(ui, &p, "↑  Upload", now_u, scale_u, p.chart5, &up, test.phase == Phase::Upload),
            });
            ui.add_space(12.0);
            start = test_panel(ui, &p, &test);
        }
    });
    if start {
        mon.start_test();
    }
}

#[allow(clippy::too_many_arguments)]
fn gauge(ui: &mut egui::Ui, p: &ui::Pal, label: &str, mbps: f32, scale: f32, color: egui::Color32, hist: &[f32], testing: bool) {
    ui.vertical_centered(|ui| {
        ui.horizontal(|ui| {
            let w = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::new(13.5, bold()), p.text2).size().x + if testing { 74.0 } else { 0.0 };
            ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
            ui.label(RichText::new(label).size(13.5).family(bold()).color(p.text2));
            if testing {
                ui::pill(ui, "Testando", p.primary_ink, p.primary_subtle);
            }
        });
        ui.add_space(4.0);
        // square-root scale, like a speedometer: small speeds still move the needle visibly
        ui::ring(ui, p, 172.0, (mbps / scale.max(1.0)).clamp(0.0, 1.0).sqrt(), color, &netmon::fmt_mbps(mbps), "Mbps");
        ui.add_space(2.0);
        ui::faint(ui, p, &format!("escala até {:.0} Mbps", scale));
        ui.add_space(6.0);
        let top = hist.iter().copied().fold(0.0f32, f32::max);
        // the line follows the last 30 s on its own scale, so quiet moments still show their shape
        ui::sparkline(ui, p, hist, (top * 1.25).max(0.5), color, 34.0);
        ui::faint(ui, p, &format!("pico nos últimos 30 s: {} Mbps", netmon::fmt_mbps(top)));
    });
}

/// The speed test: its button, its progress while it runs and the last result. True = start it.
fn test_panel(ui: &mut egui::Ui, p: &ui::Pal, t: &netmon::SpeedTest) -> bool {
    let mut start = false;
    egui::Frame::new()
        .fill(p.surface.gamma_multiply(0.4))
        .stroke(egui::Stroke::new(1.0, p.border))
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // plain left-aligned text (the columns would stretch wrapped lines to full width)
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            ui::section_label(ui, p, "Teste de velocidade");
            ui.add_space(6.0);
            if t.running() {
                let what = match t.phase {
                    Phase::Ping => "Medindo o ping…",
                    Phase::Download => "Medindo o download…",
                    _ => "Medindo o upload…",
                };
                ui.label(RichText::new(what).size(17.0).family(bold()));
                ui.add_space(8.0);
                ui::progress(ui, p, t.progress(), p.primary, 8.0);
                ui.add_space(8.0);
                ui::faint(ui, p, "Leva uns 20 segundos. Para um resultado fiel, pause downloads e vídeos enquanto mede.");
            } else {
                if t.down_mbps.is_some() || t.up_mbps.is_some() {
                    let row = |ui: &mut egui::Ui, k: &str, v: String, unit: &str| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(k).size(13.0).color(p.text2));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(RichText::new(unit).size(12.0).color(p.text3));
                                ui.label(RichText::new(v).size(20.0).family(bold()));
                            });
                        });
                    };
                    row(ui, "Download", t.down_mbps.map(netmon::fmt_mbps).unwrap_or_else(|| "—".into()), "Mbps");
                    row(ui, "Upload", t.up_mbps.map(netmon::fmt_mbps).unwrap_or_else(|| "—".into()), "Mbps");
                    row(ui, "Ping", t.ping_ms.map(|v| format!("{v:.0}")).unwrap_or_else(|| "—".into()), "ms");
                    ui.add_space(6.0);
                    if let Some(d) = t.down_mbps {
                    let (txt, fg, bg) = if d >= 100.0 && t.ping_ms.unwrap_or(99.0) < 40.0 {
                        ("Ótima para jogos, 4K e chamadas", p.success_ink, p.success_subtle)
                    } else if d >= 25.0 {
                        ("Boa para streaming em HD e jogos", p.success_ink, p.success_subtle)
                    } else if d >= 10.0 {
                        ("Dá para navegar e ver vídeos", p.warning_ink, p.warning_subtle)
                    } else {
                        ("Conexão lenta", p.danger_ink, p.danger_subtle)
                    };
                    ui::pill(ui, txt, fg, bg);
                    }
                    ui.add_space(4.0);
                    if let Some(w) = &t.when {
                        let who = t.server.as_deref().unwrap_or("Cloudflare");
                        ui::faint(ui, p, &format!("Medido às {w}, com os servidores da {who}."));
                    }
                } else {
                    ui.label(RichText::new("Quanto a sua internet aguenta?").size(16.0).family(bold()));
                    ui::faint(ui, p, "Mede o ping, o download e o upload máximos da conexão, em uns 20 segundos, com os servidores da Cloudflare (e um reserva em São Paulo, se ela estiver ocupada).");
                }
                if let Some(n) = &t.note {
                    ui.add_space(4.0);
                    ui.label(RichText::new(n).size(12.5).color(p.warning_ink));
                }
                if let Some(e) = &t.error {
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("Não foi possível terminar o teste: {e}")).size(12.5).color(p.danger_ink));
                }
                ui.add_space(10.0);
                let label = if t.when.is_some() { "Testar de novo" } else { "Testar velocidade" };
                if ui::primary_btn(ui, p, label, true).clicked() {
                    start = true;
                }
            }
            });
        });
    start
}
