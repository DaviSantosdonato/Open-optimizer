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
