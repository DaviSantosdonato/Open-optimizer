#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod autostart;
mod catalog;
mod engine;
mod netmon;
mod splash;
mod pages;
mod tray;
mod ui;
mod update;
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
    // Developer aid: OO_SPLASH_FRAMES=folder saves frames of the opening animation and exits.
    if let Ok(dir) = std::env::var("OO_SPLASH_FRAMES") {
        splash::write_frames(&dir);
        return Ok(());
    }
    if args.iter().any(|a| a == "--self-test") {
        self_test();
        return Ok(());
    }
    // Started with Windows (--autostart): minimized, no opening animation, and never a UAC prompt
    // at boot (the scheduled task already runs it as administrator).
    let boot = args.iter().any(|a| a == autostart::ARG);
    // Started by an update: wait for the old copy to close, then clear it away.
    update::after_start(&args);
    // Already running (in the tray, for one): bring that window up instead of opening another.
    // (OO_SECOND_INSTANCE: developer aid, a test copy next to the one in use)
    if screenshot.is_none() && std::env::var_os("OO_SECOND_INSTANCE").is_none() && tray::signal_running_instance() {
        return Ok(());
    }
    // An update downloaded earlier, with "Instalar sozinho" on: install it before opening (the
    // new copy starts in this one's place, with the same arguments).
    if screenshot.is_none() && update::enabled() && app::Settings::load().auto_update && update::pending().is_some() && update::install().is_ok() {
        return Ok(());
    }
    // The copy started elevated never asks again, even if the check below were wrong: otherwise
    // it would keep starting new copies of itself.
    let relaunched = args.iter().any(|a| a == win::ELEVATED_ARG);
    // Always start as administrator (system-wide optimizations need it). Windows asks once (UAC);
    // if the person says no, the app still opens, in limited mode. The check mode is never elevated.
    if screenshot.is_none() && !boot && !relaunched && std::env::var_os("OO_NO_ELEVATE").is_none() && !win::is_admin() && win::relaunch_elevated_and_wait() {
        return Ok(());
    }

    // The opening animation plays in a window of its own while the app loads (not in the check
    // mode, nor with OO_NO_INTRO set).
    let splash = if screenshot.is_none() && !boot && std::env::var_os("OO_NO_INTRO").is_none() { splash::Splash::start() } else { None };

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Open Optimizer")
        .with_inner_size([std::env::var("OO_WIDTH").ok().and_then(|w| w.parse().ok()).unwrap_or(1360.0), std::env::var("OO_HEIGHT").ok().and_then(|h| h.parse().ok()).unwrap_or(860.0)])
        .with_min_inner_size([820.0, 560.0])
        .with_icon(std::sync::Arc::new(icon()));
    if boot {
        // it goes straight to the tray: don't take the focus from whatever the person opens first
        viewport = viewport.with_active(false);
    }
    if screenshot.is_some() {
        viewport = viewport.with_active(false);
        #[cfg(windows)]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let options = eframe::NativeOptions { viewport, persist_window: screenshot.is_none(), ..Default::default() };
    eframe::run_native("Open Optimizer", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, screenshot, splash, boot)))))
}

/// The window icon: the same art as the .exe icon (assets/icon.ico, embedded by build.rs).
fn icon() -> egui::IconData {
    let img = image::load_from_memory(include_bytes!("../assets/icon.png")).expect("assets/icon.png").to_rgba8();
    let (width, height) = img.dimensions();
    egui::IconData { rgba: img.into_raw(), width, height }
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
