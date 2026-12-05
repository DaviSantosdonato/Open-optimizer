#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod catalog;
mod engine;
mod pages;
mod ui;
mod win;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let screenshot = args.iter().position(|a| a == "--screenshot").and_then(|i| args.get(i + 1).cloned());
    if args.iter().any(|a| a == "--dump-scripts") {
        // every PowerShell script the app can run, for tools/check_scripts.ps1
        for t in catalog::all() {
            for op in &t.ops {
                if let catalog::Op::Ps(a, r) = op {
                    println!("@@@ {} apply\n{a}\n@@@ {} revert\n{r}", t.id, t.id);
                }
            }
        }
        return Ok(());
    }
    if let Some(i) = args.iter().position(|a| a == "--test-roundtrip") {
        // apply then undo the given optimizations, checking the registry ends exactly as it began
        let ids: Vec<String> = args[i + 1..].to_vec();
        let tweaks = catalog::all();
        let snap = |ids: &[String]| -> Vec<Option<win::RegData>> {
            tweaks.iter().filter(|t| ids.contains(&t.id.to_string())).flat_map(|t| t.ops.iter()).filter_map(|op| match op {
                catalog::Op::Reg(h, p, n, _) => Some(win::reg_read(*h, p, n)),
                _ => None,
            }).collect()
        };
        let before = snap(&ids);
        let mut hist = engine::History::load();
        let rep = engine::apply(&tweaks, &ids, &mut hist, false);
        let applied_ok = ids.iter().all(|id| tweaks.iter().find(|t| t.id == id).map(|t| engine::status(t, &hist) == engine::TState::Applied).unwrap_or(false));
        let rev = engine::revert(&tweaks, &rep.applied, &mut hist);
        let after = snap(&ids);
        println!("aplicados: {:?} falhas: {:?}", rep.applied, rep.failed);
        println!("ficou aplicado: {applied_ok} | revertidos: {:?} falhas: {:?}", rev.applied, rev.failed);
        println!("registro igual ao de antes: {}", before == after);
        return Ok(());
    }
    if args.iter().any(|a| a == "--test-reads") {
        test_reads();
        return Ok(());
    }
    if args.iter().any(|a| a == "--self-test") {
        self_test();
        return Ok(());
    }
    // Always start as administrator (system-wide optimizations need it). Windows asks once (UAC);
    // if the person says no, the app still opens, in limited mode. The check mode is never elevated.
    if screenshot.is_none() && std::env::var_os("OO_NO_ELEVATE").is_none() && !win::is_admin() && win::relaunch_elevated_and_wait() {
        return Ok(());
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Open Optimizer")
        .with_inner_size([1360.0, std::env::var("OO_HEIGHT").ok().and_then(|h| h.parse().ok()).unwrap_or(860.0)])
        .with_min_inner_size([1040.0, 640.0])
        .with_icon(std::sync::Arc::new(icon()));
    if screenshot.is_some() {
        viewport = viewport.with_active(false);
        #[cfg(windows)]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let options = eframe::NativeOptions { viewport, persist_window: screenshot.is_none(), ..Default::default() };
    eframe::run_native("Open Optimizer", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, screenshot)))))
}

/// The window icon: our own mark drawn in code.
fn icon() -> egui::IconData {
    let n = 64usize;
    let mut rgba = vec![0u8; n * n * 4];
    let c = n as f32 / 2.0;
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            // rounded square
            let dx = (fx - c).abs() - (c - 14.0);
            let dy = (fy - c).abs() - (c - 14.0);
            let outside = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
            if outside > 12.0 {
                continue;
            }
            let d = ((fx - c).powi(2) + (fy - c).powi(2)).sqrt();
            let ring = (d - 17.0).abs() < 4.0;
            let i = (y * n + x) * 4;
            let (r, g, b) = if ring { (255, 255, 255) } else { (66, 135, 245) };
            rgba[i..i + 4].copy_from_slice(&[r, g, b, 255]);
        }
    }
    egui::IconData { rgba, width: n as u32, height: n as u32 }
}

/// `--test-reads`: run every read-only scan the pages use (nothing on the PC is changed) and
/// report which worked.
fn test_reads() {
    use std::time::Instant;
    let mut fails = 0;
    let mut run = |name: &str, f: &dyn Fn() -> Result<String, String>| {
        let t0 = Instant::now();
        let r = f();
        let ms = t0.elapsed().as_millis();
        match r {
            Ok(s) => println!("OK    {name:<34} {ms:>6} ms  {}", s.chars().take(90).collect::<String>().replace('\n', " ")),
            Err(e) => {
                fails += 1;
                println!("FALHA {name:<34} {ms:>6} ms  {e}");
            }
        }
    };
    run("hardware (BIOS)", &|| {
        let out = win::ps(pages::hardware::SCRIPT)?;
        serde_json::from_str::<serde_json::Value>(out.trim()).map(|v| format!("board={}", v["board"])).map_err(|e| format!("JSON inválido: {e}"))
    });
    run("drivers antigos (Driver Store)", &|| win::ps(pages::drivers::STALE_SCRIPT).map(|o| format!("{} pacotes lidos", o.lines().count())));
    run("dispositivos fantasma", &|| win::ps("Get-PnpDevice | Where-Object { $_.Present -eq $false } | Measure-Object | ForEach-Object Count").map(|o| o.trim().to_string()));
    run("apps de fábrica (Appx)", &|| win::ps("Get-AppxPackage | Measure-Object | ForEach-Object Count").map(|o| o.trim().to_string()));
    run("rede (adaptador/DNS)", &|| win::ps("$c = Get-NetIPConfiguration | Where-Object { $_.IPv4DefaultGateway } | Select-Object -First 1; \"$($c.InterfaceAlias) gw=$($c.IPv4DefaultGateway.NextHop)\""));
    run("placa de vídeo", &|| win::ps("(Get-CimInstance Win32_VideoController | Select-Object -First 1).Name"));
    run("planos de energia", &|| win::cmd("powercfg.exe", &["/list"]).map(|o| format!("{} linhas", o.lines().count())));
    run("winget", &|| win::cmd("winget.exe", &["--version"]));
    run("programas instalados", &|| Ok(format!("{} programas", pages::apps::read_installed().len())));
    run("inicialização", &|| Ok(format!("{} itens", pages::apps::read_startup().len())));
    run("jogos (Steam/Epic)", &|| Ok(format!("{} jogos", pages::games::detect(vec![]).len())));
    run("limpeza: medir temporários", &|| Ok(format!("{} bytes", pages::cleanup::measure("temp-user"))));
    run("ping 1.1.1.1", &|| app::ping_once("1.1.1.1").map(|v| format!("{v} ms")).ok_or_else(|| "sem resposta".into()));
    run("estado dos 159 ajustes", &|| {
        let t = catalog::all();
        let st = engine::statuses(&t, &engine::History::load());
        Ok(format!("{} lidos", st.len()))
    });
    println!("\n{fails} falha(s). Administrador: {}", win::is_admin());
}

/// `--self-test`: check the catalog and print the status of every optimization, without changing anything.
fn self_test() {
    let tweaks = catalog::all();
    let hist = engine::History::load();
    let mut ids = std::collections::HashSet::new();
    for t in &tweaks {
        assert!(ids.insert(t.id), "duplicate id {}", t.id);
        println!("{:<40} {:<18} {:?}", t.id, t.cat, engine::status(t, &hist));
    }
    println!("total: {} optimizations, admin: {}", tweaks.len(), win::is_admin());
    let mut s = sysinfo::System::new().expect("sysinfo");
    s.refresh_cpu_all();
    win::cpu_percent();
    std::thread::sleep(std::time::Duration::from_millis(500));
    s.refresh_cpu_all();
    std::thread::sleep(std::time::Duration::from_millis(500));
    s.refresh_cpu_all();
    let avg: f32 = s.cpus().iter().map(|c| c.usage()).sum::<f32>() / s.cpus().len().max(1) as f32;
    println!("cpus: {} usage: {:.1}% avg {:.1}% ({})", s.cpus().len(), s.global_cpu_usage(), avg, win::cpu_percent());
}
