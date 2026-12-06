//! FPS Boost, laid out like the original: an overview hero, filter chips, the sections in a list
//! on the left (each with its own progress bar) and the selected section's optimizations on the
//! right. Rows have the original's "Aplicar / Aplicado / Reverter" button, a green pulse when
//! applied, and rise in one after another.

use eframe::egui::{self, Color32, CornerRadius, Margin, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};

use crate::app::{bold, risk_label, App, Modal, TweakAction};
use crate::catalog::{Restart, Risk, FPS_CATEGORIES};
use crate::engine::TState;
use crate::ui::{self, Pal};

#[derive(Default)]
pub struct State {
    pub search: String,
    pub filter: usize,
    /// Selected section (None = the first one).
    pub open: Option<String>,
    /// When the list on the right last changed (for the staggered entrance).
    pub list_changed_at: f64,
    last_key: String,
}

pub fn glyph(cat: &str) -> &'static str {
    match cat {
        "privacy" | "debloat-privacy" => "🛡",
        "gaming" => "🎮",
        "cpu" => "⚡",
        "gpu" => "🖥",
        "performance" => "🚀",
        "network" => "🌐",
        "storage" | "debloat-storage" => "💾",
        "services" | "debloat-services" => "⚙",
        "input" => "🖱",
        "explorer" => "📁",
        "power" => "🔋",
        "visual" => "🎨",
        "preferences" => "⌨",
        "debloat-ads" => "📢",
        "debloat-apps" => "▦",
        "debloat-update" => "⟳",
        "debloat-touch" => "✍",
        _ => "✂",
    }
}

fn matches(app: &App, id: &str, q: &str, filter: usize) -> bool {
    let Some(t) = app.tweak(id) else { return false };
    let qok = q.is_empty() || t.title.to_lowercase().contains(q) || t.desc.to_lowercase().contains(q);
    let fok = match filter {
        1 => app.is_applied(id),
        2 => !app.is_applied(id),
        _ => true,
    };
    qok && fok
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    ui::page_header(ui, &p, "FPS Boost", "Otimizações reversíveis. Selecione e aplique. O ponto de restauração é criado uma única vez, na primeira otimização.");

    let cats: Vec<&str> = FPS_CATEGORIES.iter().map(|c| c.id).collect();
    let (applied, total) = app.count_in(&cats);
    let pending_low = app.pending_in(&cats, true);
    let pending_all = app.pending_in(&cats, false).len();

    hero(app, ui, applied, total, &pending_low, pending_all);
    ui.add_space(20.0);

    // search + filter chips
    ui.horizontal(|ui| {
        ui::search_box(ui, &p, &mut app.tw.search, "Buscar ajuste…", 260.0);
        ui.add_space(6.0);
        ui::chips(ui, &p, &mut app.tw.filter, &["Todos", "Aplicados", "Pendentes"]);
    });
    ui.add_space(14.0);

    let q = app.tw.search.to_lowercase();
    let sel = app.tw.open.clone().unwrap_or_else(|| FPS_CATEGORIES[0].id.to_string());
    let key = format!("{sel}|{q}|{}", app.tw.filter);
    if key != app.tw.last_key {
        app.tw.last_key = key;
        app.tw.list_changed_at = App::now(&ctx);
    }

    let full_w = ui.available_width();
    ui.horizontal_top(|ui| {
        // ---- left: sections
        let left_w = 272.0;
        let top = ui.cursor().min.y;
        ui.vertical(|ui| {
            ui.set_width(left_w);
            ui::section_label(ui, &p, "Seções");
            ui.add_space(4.0);
            for c in FPS_CATEGORIES {
                let (a, n) = app.count_in(&[c.id]);
                let n_match = app.tweaks.iter().filter(|t| t.cat == c.id && matches(app, t.id, &q, app.tw.filter)).count();
                if category_item(ui, &p, c.id, c.name, a, n, n_match, sel == c.id, !q.is_empty() || app.tw.filter != 0) {
                    app.tw.open = Some(c.id.to_string());
                }
            }
        });
        ui.add_space(8.0);
        let bottom = ui.min_rect().bottom();
        let x = ui.cursor().min.x;
        ui.painter().rect_filled(Rect::from_min_size(Pos2::new(x, top), Vec2::new(1.0, (bottom - top).max(200.0))), 0, p.border);
        ui.add_space(20.0);

        // ---- right: selected section (or search results across sections)
        ui.vertical(|ui| {
            ui.set_width((full_w - left_w - 29.0).max(360.0));
            let searching = !q.is_empty();
            let (title, hint, ids): (String, String, Vec<String>) = if searching {
                let ids: Vec<String> = app.tweaks.iter().filter(|t| cats.contains(&t.cat) && matches(app, t.id, &q, app.tw.filter)).map(|t| t.id.to_string()).collect();
                (format!("Resultados para \u{201c}{}\u{201d}", app.tw.search), format!("{} ajuste(s) encontrado(s)", ids.len()), ids)
            } else {
                let c = FPS_CATEGORIES.iter().find(|c| c.id == sel).unwrap_or(&FPS_CATEGORIES[0]);
                let ids: Vec<String> = app.tweaks.iter().filter(|t| t.cat == c.id && matches(app, t.id, &q, app.tw.filter)).map(|t| t.id.to_string()).collect();
                let (a, n) = app.count_in(&[c.id]);
                (c.name.to_string(), format!("{a} de {n} aplicados · {}", c.hint), ids)
            };
            let glyph_cat = if searching { "performance".to_string() } else { sel.clone() };
            list_card(app, ui, &title, &hint, glyph(&glyph_cat), &ids, true);
        });
    });
}

fn hero(app: &mut App, ui: &mut egui::Ui, applied: usize, total: usize, pending_low: &[String], pending_all: usize) {
    let p = app.pal;
    egui::Frame::new()
        .fill(p.hero)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::same(24))
        .shadow(ui::card_shadow(&p))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let frac = if total > 0 { applied as f32 / total as f32 } else { 0.0 };
                let shown = ui.ctx().animate_value_with_time(egui::Id::new("fps-ring"), frac, 0.5);
                ui::ring(ui, &p, 112.0, shown, if frac >= 1.0 { p.success } else { p.primary }, &format!("{:.0}%", shown * 100.0), "aplicado");
                ui.add_space(22.0);
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - 250.0).max(260.0));
                    ui::section_label(ui, &p, "Visão geral");
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.label(RichText::new(applied.to_string()).size(30.0).family(bold()).color(p.text));
                        ui.label(RichText::new(format!("/{total}")).size(20.0).color(p.text3));
                        ui.add_space(8.0);
                        ui.label(RichText::new("ajustes aplicados").size(14.0).color(p.text2));
                    });
                    ui.add_space(4.0);
                    ui.label(RichText::new("Cada mudança guarda o valor anterior e pode ser desfeita no Histórico. O ponto de restauração é criado uma única vez.").size(13.0).color(p.text2));
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        dot_stat(ui, &p, p.success, &format!("{applied} aplicados"));
                        dot_stat(ui, &p, p.primary, &format!("{} sem risco por aplicar", pending_low.len()));
                        dot_stat(ui, &p, p.warning, &format!("{} com trade-off", pending_all - pending_low.len()));
                        dot_stat(ui, &p, p.text3, &format!("{} seções", FPS_CATEGORIES.len()));
                    });
                });
                // right box (w-56 in the original)
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    egui::Frame::new()
                        .fill(p.surface.gamma_multiply(0.4))
                        .stroke(Stroke::new(1.0, p.border))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                            ui.set_width(196.0);
                            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                                ui::section_label(ui, &p, "Aplicar de uma vez");
                                ui.add_space(6.0);
                                let busy = app.tweak_busy();
                                if pending_low.is_empty() {
                                    ui::pill(ui, "✔ Tudo aplicado", p.success_ink, p.success_subtle);
                                } else {
                                    let label = if busy { "Aplicando tudo…".to_string() } else { format!("Aplicar tudo ({})", pending_low.len()) };
                                    if ui::pill_btn(ui, &p, &label, !busy).clicked() {
                                        app.modal = Some(Modal::ConfirmApplyAll {
                                            skipped: pending_all - pending_low.len(),
                                            ids: pending_low.to_vec(),
                                            title: "Aplicar os ajustes sem risco".into(),
                                        });
                                    }
                                }
                                ui.add_space(6.0);
                                ui.label(RichText::new("Só os classificados como sem risco. Os de trade-off ficam para você decidir na lista.").size(11.5).color(p.text3));
                            });
                        });
                });
            });
        });
}

fn dot_stat(ui: &mut egui::Ui, p: &Pal, c: Color32, text: &str) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
    ui.painter().circle_filled(r.center(), 3.0, c);
    ui.label(RichText::new(text).size(12.0).color(p.text2));
    ui.add_space(10.0);
}

/// One section in the left list: icon tile, name, count and a thin progress bar.
#[allow(clippy::too_many_arguments)]
fn category_item(ui: &mut egui::Ui, p: &Pal, id: &str, name: &str, applied: usize, total: usize, n_match: usize, selected: bool, filtering: bool) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::click());
    let ctx = ui.ctx().clone();
    let hov = ctx.animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let selt = ctx.animate_bool_with_time(resp.id.with("s"), selected, 0.18);
    let press = ctx.animate_bool_with_time(resp.id.with("p"), resp.is_pointer_button_down_on(), 0.08);
    let r = Rect::from_center_size(rect.center(), rect.size() * (1.0 - 0.01 * press));
    let painter = ui.painter();
    if selt > 0.0 {
        painter.rect_filled(r, CornerRadius::same(8), p.primary_subtle.gamma_multiply(selt));
    }
    if hov > 0.0 && !selected {
        painter.rect_filled(r, CornerRadius::same(8), p.surface_hover.gamma_multiply(hov));
    }
    let complete = total > 0 && applied == total;
    // icon tile
    let tile = Rect::from_min_size(r.left_center() + Vec2::new(10.0, -16.0), Vec2::splat(32.0));
    let (tfg, tbg) = if complete {
        (p.success_ink, p.success_subtle)
    } else if selected {
        (Color32::WHITE, ui::action_primary())
    } else {
        (p.text2, p.surface_hover)
    };
    painter.rect_filled(tile, CornerRadius::same(6), tbg);
    painter.text(tile.center(), egui::Align2::CENTER_CENTER, glyph(id), egui::FontId::proportional(15.0), tfg);
    // name + count
    let x0 = tile.right() + 12.0;
    let name_col = if selected { p.text } else { ui::lerp_color(p.text2, p.text, hov) };
    painter.text(Pos2::new(x0, r.top() + 17.0), egui::Align2::LEFT_CENTER, name, egui::FontId::new(13.5, bold()), name_col);
    let count = if filtering { format!("{n_match}") } else { format!("{applied}/{total}") };
    painter.text(Pos2::new(r.right() - 10.0, r.top() + 17.0), egui::Align2::RIGHT_CENTER, count, egui::FontId::proportional(11.5), if complete { p.success_ink } else { p.text3 });
    // progress bar (h-1, width animates over 0.5s)
    let bar = Rect::from_min_max(Pos2::new(x0, r.top() + 33.0), Pos2::new(r.right() - 10.0, r.top() + 37.0));
    painter.rect_filled(bar, CornerRadius::same(2), p.bg2);
    let frac = if total > 0 { applied as f32 / total as f32 } else { 0.0 };
    let shown = ctx.animate_value_with_time(resp.id.with("bar"), frac, 0.5);
    if shown > 0.0 {
        let mut f = bar;
        f.set_width(bar.width() * shown);
        painter.rect_filled(f, CornerRadius::same(2), if complete { p.success } else { p.primary });
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// A card listing optimizations: header with icon + title, then rows.
pub fn list_card(app: &mut App, ui: &mut egui::Ui, title: &str, hint: &str, glyph: &str, ids: &[String], apply_all: bool) {
    let p = app.pal;
    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(16))
        .shadow(ui::card_shadow(&p))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            // header (border-b, px-4 py-3)
            egui::Frame::new().inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui::icon_tile(ui, glyph, p.text2, p.surface_hover, 32.0);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 170.0).max(160.0));
                        ui.label(RichText::new(title).size(14.0).family(bold()).color(p.text));
                        ui.label(RichText::new(hint).size(11.5).color(p.text3));
                    });
                    if apply_all {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let pending: Vec<String> = ids.iter().filter(|i| matches!(app.statuses.get(*i), Some(TState::NotApplied))).cloned().collect();
                            if !pending.is_empty() && ui::ghost_btn(ui, &p, &format!("Aplicar seção ({})", pending.len()), !app.tweak_busy()).clicked() {
                                let ctx = ui.ctx().clone();
                                app.start_tweaks(&ctx, pending, TweakAction::Apply);
                            }
                        });
                    }
                });
            });
            let w = ui.available_width();
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
            ui.painter().rect_filled(r, 0, p.border);
            if ids.is_empty() {
                egui::Frame::new().inner_margin(Margin::symmetric(24, 48)).show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui::icon_tile(ui, "🔍", p.text3, p.surface_hover, 40.0);
                        ui.add_space(8.0);
                        ui.label(RichText::new("Nenhum ajuste nesta seleção").size(14.0).family(bold()));
                        ui::faint(ui, &p, "Troque o filtro ou limpe a busca para ver os outros.");
                    });
                });
            }
            let start = app.tw.list_changed_at.max(app.page_changed_at);
            let n = ids.len();
            for (i, id) in ids.iter().enumerate() {
                tweak_row(app, ui, id, i, start, i + 1 == n);
            }
        });
}

/// One optimization row, as in the original's TweakRow.
pub fn tweak_row(app: &mut App, ui: &mut egui::Ui, id: &str, index: usize, start: f64, last: bool) {
    let p = app.pal;
    let Some(t) = app.tweak(id).cloned() else { return };
    let ctx = ui.ctx().clone();
    let now = App::now(&ctx);
    let state = app.statuses.get(id).cloned().unwrap_or(TState::NotApplied);
    let applied = matches!(state, TState::Applied);
    let pending = app.busy.contains(id);

    // staggered entrance: fade + rise 6px, 0.26s, 25ms apart (capped at 0.2s)
    let delay = (index as f64 * 0.025).min(0.2);
    let k = (((now - start - delay) / 0.26).clamp(0.0, 1.0)) as f32;
    let e = ui::ease_out_expo(k);
    if k < 1.0 {
        ctx.request_repaint();
    }

    let bg_slot = ui.painter().add(egui::Shape::Noop);
    let resp = ui
        .scope(|ui| {
            ui.multiply_opacity(if pending { 0.7 * e } else { e });
            egui::Frame::new()
                .inner_margin(Margin { left: 16, right: 16, top: (12.0 + 6.0 * (1.0 - e)) as i8, bottom: 12 })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        // icon tile (size-9, rounded-sm, border; green when applied)
                        let (tile, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                        let (fg, bg, st) = if applied {
                            (p.success_ink, p.success.gamma_multiply(0.10), p.success.gamma_multiply(0.30))
                        } else {
                            (p.text2, p.surface_hover.gamma_multiply(0.5), p.border)
                        };
                        ui.painter().rect_filled(tile, CornerRadius::same(6), bg);
                        ui.painter().rect_stroke(tile, CornerRadius::same(6), Stroke::new(1.0, st), StrokeKind::Inside);
                        ui.painter().text(tile.center(), egui::Align2::CENTER_CENTER, glyph(t.cat), egui::FontId::proportional(15.0), fg);
                        ui.add_space(6.0);
                        let btn_w = if applied && app.restart_pending.contains(id) { 172.0 } else { 104.0 };
                        ui.vertical(|ui| {
                            ui.set_width((ui.available_width() - btn_w - 16.0).max(200.0));
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                ui.label(RichText::new(t.title).size(14.0).family(bold()).color(p.text));
                                if t.risk != Risk::Low {
                                    let (fg, bg) = match t.risk {
                                        Risk::High => (p.danger_ink, p.danger_subtle),
                                        _ => (p.warning_ink, p.warning_subtle),
                                    };
                                    let r = ui::pill(ui, risk_label(t.risk), fg, bg);
                                    if let Some(w) = t.warn {
                                        r.on_hover_ui(|ui| {
                                            ui.set_max_width(260.0);
                                            ui.label(RichText::new("⚠ NÃO RECOMENDADO SE").size(11.0).family(bold()).color(fg));
                                            ui.label(RichText::new(w).size(12.0));
                                        });
                                    }
                                }
                                match t.restart {
                                    Restart::Reboot => {
                                        ui.label(RichText::new("⚑").size(12.0).color(p.text3)).on_hover_text("Este ajuste só vale depois de reiniciar o Windows. Use Reiniciar: Desligar não conta, porque a Inicialização rápida mantém o sistema.");
                                    }
                                    Restart::Logon => {
                                        ui.label(RichText::new("⚑").size(12.0).color(p.text3)).on_hover_text("O Windows só lê este ajuste ao entrar na conta. Saia da conta e entre de novo.");
                                    }
                                    Restart::None => {}
                                }
                            });
                            ui.add_space(2.0);
                            ui.label(RichText::new(t.desc).size(12.0).color(p.text2));
                            if let TState::Unsupported(r) = &state {
                                ui.label(RichText::new(r).size(11.5).color(p.text3));
                            }
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let just = app.just_applied.get(id).map(|t0| (now - t0) as f32);
                            let clicked = action_button(ui, &p, &state, pending, app.restart_pending.contains(id), t.restart, just, !app.tweak_busy());
                            if clicked {
                                app.start_tweaks(&ctx, vec![t.id.to_string()], if applied { TweakAction::Revert } else { TweakAction::Apply });
                            }
                        });
                    });
                })
                .response
        })
        .inner;
    let rect = resp.rect;
    let hov = ctx.animate_bool_with_time(egui::Id::new(("row-hover", id)), ui.rect_contains_pointer(rect), 0.15);
    let mut shapes = vec![];
    if hov > 0.0 {
        shapes.push(egui::Shape::rect_filled(rect, 0, p.surface_hover.gamma_multiply(0.4 * hov)));
    }
    ui.painter().set(bg_slot, egui::Shape::Vec(shapes));
    if !last {
        // separator fading at both ends (after:bg-gradient-to-r from-transparent via-border to-transparent)
        let y = rect.bottom();
        let (x0, x1) = (rect.left() + 16.0, rect.right() - 16.0);
        let n = 24;
        for s in 0..n {
            let a = s as f32 / n as f32;
            let b = (s + 1) as f32 / n as f32;
            let m = (a + b) / 2.0;
            let alpha = 1.0 - (2.0 * m - 1.0).abs();
            ui.painter().line_segment(
                [Pos2::new(egui::lerp(x0..=x1, a), y), Pos2::new(egui::lerp(x0..=x1, b), y)],
                Stroke::new(1.0, p.border_strong.gamma_multiply(alpha)),
            );
        }
    }
}

/// "Aplicar" (primary) / "Aplicado" (green, turns into "Reverter" on hover) /
/// "Requer reinicialização" (warning) / "Aplicando…" / "Indisponível", with the green pulse ring.
#[allow(clippy::too_many_arguments)]
fn action_button(ui: &mut egui::Ui, p: &Pal, state: &TState, pending: bool, restart_pending: bool, restart: Restart, just: Option<f32>, enabled: bool) -> bool {
    let applied = matches!(state, TState::Applied);
    let unsupported = matches!(state, TState::Unsupported(_));
    let w = if applied && restart_pending { 172.0 } else { 104.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 32.0), if enabled && !unsupported && !pending { Sense::click() } else { Sense::hover() });
    let ctx = ui.ctx().clone();
    let hov = ctx.animate_bool_with_time(resp.id, resp.hovered() && enabled && !unsupported, 0.15);
    let press = ctx.animate_bool_with_time(resp.id.with("p"), resp.is_pointer_button_down_on(), 0.08);
    let r = Rect::from_center_size(rect.center(), rect.size() * (1.0 - 0.03 * press));
    let painter = ui.painter();
    let radius = CornerRadius::same(8);
    let font = egui::FontId::new(12.5, bold());
    let (label, fg, fill, stroke): (String, Color32, Color32, Color32) = if unsupported {
        ("⦸ Indisponível".into(), p.text3, Color32::TRANSPARENT, p.border_strong)
    } else if pending {
        (if applied { "Revertendo…" } else { "Aplicando…" }.into(), p.text2, p.surface_hover, p.border)
    } else if applied {
        if hov > 0.5 {
            ("↺ Reverter".into(), p.text, p.surface_active, p.border_strong)
        } else if restart_pending {
            let l = if restart == Restart::Logon { "⚑ Requer novo login" } else { "⚑ Requer reinicialização" };
            (l.into(), p.warning_ink, p.warning.gamma_multiply(0.10), p.warning.gamma_multiply(0.40))
        } else {
            ("✔ Aplicado".into(), p.success_ink, p.success.gamma_multiply(0.10), p.success.gamma_multiply(0.40))
        }
    } else {
        let base = ui::lerp_color(ui::action_primary(), Color32::WHITE, 0.10 * hov);
        ("Aplicar".into(), Color32::WHITE, base, Color32::TRANSPARENT)
    };
    if !applied && !unsupported && !pending && enabled {
        let sh = egui::epaint::Shadow { offset: [0, 4], blur: 10, spread: 0, color: p.primary.gamma_multiply(0.25 + 0.25 * hov) };
        painter.add(sh.as_shape(r.shrink(3.0), radius));
    }
    painter.rect_filled(r, radius, if enabled || applied { fill } else { fill.gamma_multiply(0.6) });
    if stroke != Color32::TRANSPARENT {
        painter.rect_stroke(r, radius, Stroke::new(1.0, stroke), StrokeKind::Inside);
    }
    if pending {
        let c = Pos2::new(r.left() + 16.0, r.center().y);
        let t = ctx.input(|i| i.time) as f32 * 6.0;
        let pts: Vec<Pos2> = (0..12).map(|k| {
            let a = t + k as f32 * 0.35;
            c + Vec2::angled(a) * 5.5
        }).collect();
        painter.add(egui::Shape::line(pts, Stroke::new(1.6, p.primary)));
        painter.text(r.center() + Vec2::new(8.0, 0.0), egui::Align2::CENTER_CENTER, label, font, fg);
        ctx.request_repaint();
    } else {
        painter.text(r.center(), egui::Align2::CENTER_CENTER, label, font, fg);
    }
    // green pulse when just applied: ring scales .92 → 1.3 and fades .8 → 0 over 0.6s
    if let Some(age) = just {
        if (0.0..0.6).contains(&age) && applied {
            let k = ui::ease_out_expo(age / 0.6);
            let scale = 0.92 + 0.38 * k;
            let ring = Rect::from_center_size(r.center(), (r.size() + Vec2::splat(8.0)) * scale);
            painter.rect_stroke(ring, CornerRadius::same(10), Stroke::new(2.0, p.success.gamma_multiply(0.8 * (1.0 - k))), StrokeKind::Middle);
            ctx.request_repaint();
        }
    }
    let resp = if unsupported { resp.on_hover_text(if let TState::Unsupported(r) = state { r.as_str() } else { "" }) } else { resp };
    let resp = if enabled && !unsupported && !pending { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    resp.clicked()
}

/// A collapsible card for one section (used by Debloat).
#[allow(clippy::too_many_arguments)]
pub fn category_block(app: &mut App, ui: &mut egui::Ui, name: &str, hint: &str, applied: usize, total: usize, ids: &[String], open: bool, _key: Option<&str>) {
    let p = app.pal;
    let cat = ids.first().and_then(|i| app.tweak(i)).map(|t| t.cat).unwrap_or("debloat");
    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(16))
        .shadow(ui::card_shadow(&p))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::Frame::new().inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui::icon_tile(ui, glyph(cat), p.text2, p.surface_hover, 32.0);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 190.0).max(160.0));
                        ui.label(RichText::new(name).size(14.0).family(bold()).color(p.text));
                        ui.label(RichText::new(hint).size(11.5).color(p.text3));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(if open { "▲" } else { "▼" }).color(p.text3));
                        let complete = applied == total && total > 0;
                        let (fg, bg) = if complete { (p.success_ink, p.success_subtle) } else { (p.text2, p.bg2) };
                        ui::pill(ui, &format!("{applied} de {total} aplicados"), fg, bg);
                    });
                });
            });
            if open {
                let w = ui.available_width();
                let (r, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
                ui.painter().rect_filled(r, 0, p.border);
                let start = app.page_changed_at;
                let n = ids.len();
                for (i, id) in ids.iter().enumerate() {
                    tweak_row(app, ui, id, i, start, i + 1 == n);
                }
            }
        });
}

/// A card with a group of rows and an "apply all" button (Input Lag, Personalização, Rede…).
pub fn group_card(app: &mut App, ui: &mut egui::Ui, title: &str, hint: &str, ids: &[&str]) {
    let ids: Vec<String> = ids.iter().filter(|i| app.tweak(i).is_some()).map(|s| s.to_string()).collect();
    let applied = ids.iter().filter(|i| app.is_applied(i)).count();
    let total = ids.iter().filter(|i| app.is_supported(i)).count();
    let cat = ids.first().and_then(|i| app.tweak(i)).map(|t| t.cat).unwrap_or("performance");
    let hint = format!("{applied} de {total} aplicados · {hint}");
    list_card(app, ui, title, &hint, glyph(cat), &ids, true);
}
