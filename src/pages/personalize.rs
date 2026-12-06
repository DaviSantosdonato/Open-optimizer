//! Personalização: Visual (theme, taskbar, effects, with a live preview) and Preferências.

use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, RichText, Stroke, Vec2};

use crate::app::{bold, App, TweakAction};
use crate::engine::TState;
use crate::pages::tweaks;
use crate::ui;

#[derive(Default)]
pub struct State {
    pub tab: usize,
}

const VISUAL_PERF: &[&str] = &["disable-transparency", "disable-window-animations", "disable-snap-suggestions", "disable-window-snapping", "disable-logon-acrylic-blur"];
const VISUAL_LOOK: &[&str] = &[
    "dark-mode-apps",
    "dark-mode-system",
    "taskbar-align-left",
    "hide-taskbar-search",
    "hide-taskview-button",
    "disable-taskbar-widgets",
    "disable-taskbar-chat",
    "show-clock-seconds",
    "compact-explorer",
    "classic-context-menu",
    "hide-explorer-home-gallery",
];
const PREFS: &[&str] = &[
    "numlock-on-startup",
    "skip-lock-screen",
    "optimize-keyboard-response",
    "disable-sticky-keys",
    "disable-filter-keys",
    "disable-quick-access-history",
    "enable-long-paths",
    "disable-toast-notifications",
    "disable-windows-ink",
    "disable-autoplay",
];

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    ui::page_header(ui, &p, "Personalização", "Deixe o Windows do seu jeito: visual, cores e comportamento.");
    ui::segmented(ui, &p, &mut app.pers.tab, &["Visual", "Preferências"]);
    ui.add_space(12.0);
    if app.pers.tab == 0 {
        // preset
        let preset = "visual-effects-performance";
        ui::card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Ativar preset de desempenho").size(16.0).family(bold()));
                        ui::pill(ui, "Grátis", p.success_ink, p.success_subtle);
                    });
                    ui::faint(ui, &p, "Deixa os efeitos visuais do Windows no preset de desempenho, o mesmo de Opções de Desempenho, mantendo as fontes suaves.");
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let on = app.is_applied(preset);
                    if app.busy.contains(preset) {
                        ui.spinner();
                    } else if ui::switch(ui, &p, on, !app.tweak_busy()).clicked() {
                        let ctx = ui.ctx().clone();
                        app.start_tweaks(&ctx, vec![preset.into()], if on { TweakAction::Revert } else { TweakAction::Apply });
                    }
                });
            });
        });
        ui.add_space(10.0);
        ui::responsive_columns(ui, 2, 400.0, |ui, col| {
            if col == 0 {
                tweaks::group_card(app, ui, "Desempenho", "Menos efeitos para a interface responder mais rápido", VISUAL_PERF);
                ui.add_space(10.0);
                tweaks::group_card(app, ui, "Aparência", "Cores, tema e disposição, sem efeito no desempenho", VISUAL_LOOK);
            } else {
                preview(app, ui);
            }
        });
    } else {
        tweaks::group_card(app, ui, "Comportamento", "Login, Explorer e teclado, do jeito que você prefere. Não entram na Pontuação de Desempenho.", PREFS);
    }
}

fn on(app: &App, id: &str) -> bool {
    matches!(app.statuses.get(id), Some(TState::Applied))
}

/// A drawn preview of the desktop that follows the visual options.
fn preview(app: &App, ui: &mut egui::Ui) {
    let p = app.pal;
    ui::card(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Prévia ao vivo").size(16.0).family(bold()));
            ui::pill(ui, "● Ao vivo", p.success_ink, p.success_subtle);
        });
        let w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, w * 0.62), egui::Sense::hover());
        let painter = ui.painter();
        // wallpaper gradient (simple two-tone)
        painter.rect_filled(rect, CornerRadius::same(12), Color32::from_rgb(38, 70, 140));
        let lower = Rect::from_min_max(Pos2::new(rect.left(), rect.center().y), rect.right_bottom());
        painter.rect_filled(lower, CornerRadius { nw: 0, ne: 0, sw: 12, se: 12 }, Color32::from_rgb(70, 46, 120));
        let dark_apps = on(app, "dark-mode-apps");
        let dark_sys = on(app, "dark-mode-system");
        let transparent = !on(app, "disable-transparency");
        // window
        let win = Rect::from_min_size(rect.left_top() + Vec2::new(w * 0.12, 22.0), Vec2::new(w * 0.62, w * 0.36));
        let wfill = if dark_apps { Color32::from_rgb(32, 33, 38) } else { Color32::from_rgb(246, 247, 250) };
        let wtext = if dark_apps { Color32::from_rgb(230, 232, 238) } else { Color32::from_rgb(30, 32, 40) };
        painter.rect_filled(win.translate(Vec2::new(0.0, 4.0)), CornerRadius::same(10), Color32::from_black_alpha(60));
        painter.rect_filled(win, CornerRadius::same(10), wfill);
        painter.text(win.left_top() + Vec2::new(12.0, 14.0), egui::Align2::LEFT_CENTER, "Explorador de Arquivos", egui::FontId::proportional(12.0), wtext);
        let rows = if on(app, "compact-explorer") { 7 } else { 5 };
        let step = (win.height() - 40.0) / rows as f32;
        for i in 0..rows {
            let y = win.top() + 34.0 + i as f32 * step;
            painter.rect_filled(Rect::from_min_size(Pos2::new(win.left() + 12.0, y), Vec2::new(14.0, step * 0.6)), CornerRadius::same(3), p.warning);
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(win.left() + 34.0, y + step * 0.18), Vec2::new(win.width() * (0.5 - (i % 3) as f32 * 0.08), step * 0.26)),
                CornerRadius::same(3),
                wtext.gamma_multiply(0.35),
            );
        }
        // taskbar
        let tb = Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - 30.0), rect.right_bottom());
        let mut tfill = if dark_sys { Color32::from_rgb(28, 29, 34) } else { Color32::from_rgb(238, 240, 245) };
        if transparent {
            tfill = tfill.gamma_multiply(0.82);
        }
        painter.rect_filled(tb, CornerRadius { nw: 0, ne: 0, sw: 12, se: 12 }, tfill);
        let icon = if dark_sys { Color32::from_rgb(200, 205, 215) } else { Color32::from_rgb(60, 64, 76) };
        let mut icons = vec!["start"];
        if !on(app, "hide-taskbar-search") {
            icons.push("search");
        }
        if !on(app, "hide-taskview-button") {
            icons.push("view");
        }
        if !on(app, "disable-taskbar-widgets") {
            icons.push("widgets");
        }
        if !on(app, "disable-taskbar-chat") {
            icons.push("chat");
        }
        icons.extend(["app", "app", "app"]);
        let total_w = icons.iter().map(|i| if *i == "search" { 70.0 } else { 22.0 }).sum::<f32>() + 6.0 * icons.len() as f32;
        let mut x = if on(app, "taskbar-align-left") { tb.left() + 10.0 } else { tb.center().x - total_w / 2.0 };
        for i in icons {
            let wdt = if i == "search" { 70.0 } else { 22.0 };
            let r = Rect::from_min_size(Pos2::new(x, tb.center().y - 9.0), Vec2::new(wdt, 18.0));
            let col = if i == "start" { p.primary } else { icon.gamma_multiply(0.6) };
            painter.rect_filled(r, CornerRadius::same(5), col);
            x += wdt + 6.0;
        }
        let clock = if on(app, "show-clock-seconds") { "14:32:07" } else { "14:32" };
        painter.text(Pos2::new(tb.right() - 12.0, tb.center().y), egui::Align2::RIGHT_CENTER, clock, egui::FontId::proportional(11.5), icon);
        painter.rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
        ui.add_space(6.0);
        ui::faint(ui, &p, "A prévia acompanha as opções ao lado. Algumas mudanças da barra de tarefas só aparecem no Windows depois de reiniciar o Explorer.");
    });
}
