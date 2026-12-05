//! The opening animation: a blue dot pops up, slides to the edge, draws the logo ring, the ring
//! glows once and then flies into the sidebar while the app fades in. A click skips it.
//!
//! The ring is the same art as the icon (assets/icon.ico): a gap at the upper right, rounded ends
//! and a diagonal gradient. egui has no gradient strokes, so it is built as a mesh with one color
//! per vertex and a 1-point feathered edge for anti-aliasing.

use eframe::egui::{self, Color32, Mesh, Pos2, Rect, Sense, Vec2};
use std::f32::consts::PI;

/// Total length when nobody clicks, in seconds.
const END: f64 = 2.8;
/// When the logo starts flying into the sidebar.
const FLY: f64 = 2.05;

#[derive(Default)]
pub struct Intro {
    start: Option<f64>,
    skip_at: Option<f64>,
    done: bool,
    /// Developer aid: OO_INTRO_AT=1.2 holds the animation at that moment (for checking frames).
    frozen: Option<f64>,
}

impl Intro {
    pub fn disabled() -> Self {
        Intro { done: true, ..Default::default() }
    }

    pub fn frozen(at: f64) -> Self {
        Intro { frozen: Some(at), ..Default::default() }
    }

    pub fn active(&self) -> bool {
        !self.done
    }

    /// Draws one frame on top of everything. `target` is where the sidebar logo sits.
    pub fn show(&mut self, ctx: &egui::Context, bg: Color32, target: Option<Rect>) {
        if self.done {
            return;
        }
        let now = ctx.input(|i| i.time);
        let start = *self.start.get_or_insert(now);
        let mut t = now - start;
        if let Some(s) = self.skip_at {
            // a click jumps to the exit, played twice as fast
            t = t.max(FLY + (now - s) * 2.0);
        }
        if let Some(f) = self.frozen {
            t = f.min(END - 0.001);
        }
        if t >= END {
            self.done = true;
            ctx.request_repaint();
            return;
        }
        ctx.request_repaint();

        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::new("intro"))
            .order(egui::Order::Tooltip)
            .fixed_pos(screen.min)
            .interactable(true)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                if resp.clicked() && self.skip_at.is_none() {
                    self.skip_at = Some(now);
                }
                let painter = ui.painter_at(rect);
                let t = t as f32;

                let out = ease_in_out(seg(t, FLY as f32, 2.75));
                let veil = 1.0 - ease_out_expo(seg(t, 2.15, 2.75));
                painter.rect_filled(rect, 0.0, bg.gamma_multiply(veil));

                let c = rect.center();
                let l = rect.width().min(rect.height()) * 0.26;
                let (tc, tl) = match target {
                    Some(r) => (r.center(), r.width()),
                    None => (rect.min + Vec2::new(57.0, 62.0), 38.0),
                };
                let center = c.lerp(tc, out);
                let size = egui::lerp(l..=tl, out);

                let pop = ease_out_back(seg(t, 0.0, 0.45));
                let mv = ease_in_out(seg(t, 0.45, 0.8));
                let sweep = ease_in_out(seg(t, 0.8, 1.7));
                let pulse = (PI * seg(t, 1.7, FLY as f32)).sin();

                let mut mesh = Mesh::default();
                let (a0, a1) = ring_angles();
                if t < 0.8 {
                    // the dot: pops up in the middle, then slides to where the ring starts
                    let edge = c + dir(a0) * 0.375 * l;
                    let p = c.lerp(edge, mv);
                    let grow = if t < 0.45 { 1.0 } else { 1.0 + 0.25 * (1.0 - mv) };
                    let r = 0.095 * l * pop * grow;
                    if r > 0.5 {
                        for k in 1..=6 {
                            let a = 0.07 * (1.0 - k as f32 / 7.0);
                            disc(&mut mesh, p, r + k as f32 * r * 0.35, |_| glow(a), |_| glow(0.0), 0.0);
                        }
                        let hl = p - Vec2::splat(r * 0.4);
                        disc(&mut mesh, p, r, |_| rgb(90, 210, 255), |q| mix((90, 210, 255), (37, 99, 235), ((q - hl).length() / (r * 1.4)).min(1.0)), 1.0);
                    }
                } else {
                    let s = size * (1.0 + 0.06 * pulse);
                    let end = egui::lerp(a0..=a1, sweep);
                    let g = (1.0 - out) * (0.35 + 0.65 * pulse);
                    if g > 0.01 {
                        for k in 1..=6 {
                            let a = 0.09 * g * (1.0 - k as f32 / 7.0);
                            arc(&mut mesh, center, 0.375 * s, 0.095 * s + k as f32 * s * 0.03, a0, end, |_| glow(a), 0.0);
                        }
                    }
                    arc(&mut mesh, center, 0.375 * s, 0.095 * s, a0, end, |q| gradient(q, center, s), 1.0);
                }
                painter.add(egui::Shape::mesh(mesh));
            });
    }
}

/// The ring runs clockwise from a0 to a1 (degrees, 0 = east, y down), leaving a gap at the
/// upper right whose rounded ends sit at -22° and -62°, like the icon.
fn ring_angles() -> (f32, f32) {
    let ext = (0.095f32 / 0.375).asin().to_degrees();
    (-22.0 + ext, 298.0 - ext)
}

fn dir(deg: f32) -> Vec2 {
    let a = deg.to_radians();
    Vec2::new(a.cos(), a.sin())
}

fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn mix(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    rgb(l(a.0, b.0), l(a.1, b.1), l(a.2, b.2))
}

fn glow(alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(59, 130, 246, (alpha.clamp(0.0, 1.0) * 255.0) as u8)
}

/// The icon's diagonal gradient: light cyan at the top left, deep blue at the bottom right.
fn gradient(p: Pos2, center: Pos2, size: f32) -> Color32 {
    let o = center - Vec2::splat(size / 2.0);
    let d = ((p.x - o.x) + (p.y - o.y)) / (2.0 * size);
    mix((56, 200, 255), (29, 78, 216), ((d - 0.15) / 0.7).clamp(0.0, 1.0))
}

fn transparent(c: Color32) -> Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, 0)
}

/// A filled circle. `inner` colors the center, `edge` the rim; `feather` softens the outline.
fn disc(mesh: &mut Mesh, c: Pos2, r: f32, inner: impl Fn(Pos2) -> Color32, edge: impl Fn(Pos2) -> Color32, feather: f32) {
    let n = ((r * 0.8) as usize).clamp(24, 160);
    let ci = mesh.vertices.len() as u32;
    mesh.colored_vertex(c, inner(c));
    let base = mesh.vertices.len() as u32;
    for i in 0..=n {
        let v = dir(i as f32 / n as f32 * 360.0);
        let p = c + v * (r - feather / 2.0);
        let col = edge(p);
        mesh.colored_vertex(p, col);
        mesh.colored_vertex(c + v * (r + feather / 2.0), transparent(col));
    }
    for i in 0..n as u32 {
        let (a, b) = (base + i * 2, base + (i + 1) * 2);
        mesh.add_triangle(ci, a, b);
        if feather > 0.0 {
            mesh.add_triangle(a, a + 1, b + 1);
            mesh.add_triangle(a, b + 1, b);
        }
    }
}

/// A thick arc with rounded ends, from `from` to `to` degrees (clockwise).
fn arc(mesh: &mut Mesh, c: Pos2, r: f32, half: f32, from: f32, to: f32, color: impl Fn(Pos2) -> Color32, f: f32) {
    let span = to - from;
    if span < 0.5 {
        disc(mesh, c + dir(from) * r, half, &color, &color, f);
        return;
    }
    // band: feather-in, inner, outer, feather-out for every step
    let n = ((span / 2.0).ceil() as usize).max(2);
    let base = mesh.vertices.len() as u32;
    for i in 0..=n {
        let v = dir(from + span * i as f32 / n as f32);
        let col = color(c + v * r);
        mesh.colored_vertex(c + v * (r - half - f / 2.0), transparent(col));
        mesh.colored_vertex(c + v * (r - half + f / 2.0), col);
        mesh.colored_vertex(c + v * (r + half - f / 2.0), col);
        mesh.colored_vertex(c + v * (r + half + f / 2.0), transparent(col));
    }
    for i in 0..n as u32 {
        let (a, b) = (base + i * 4, base + (i + 1) * 4);
        for k in 0..3 {
            mesh.add_triangle(a + k, a + k + 1, b + k + 1);
            mesh.add_triangle(a + k, b + k + 1, b + k);
        }
    }
    // rounded ends: half discs facing away from the band
    cap(mesh, c + dir(from) * r, half, from - 90.0, &color, f);
    cap(mesh, c + dir(to) * r, half, to + 90.0, &color, f);
}

/// A half disc at `p` that bulges toward `facing` (degrees).
fn cap(mesh: &mut Mesh, p: Pos2, half: f32, facing: f32, color: impl Fn(Pos2) -> Color32, f: f32) {
    let n = ((half * 0.6) as usize).clamp(12, 64);
    let ci = mesh.vertices.len() as u32;
    mesh.colored_vertex(p, color(p));
    let base = mesh.vertices.len() as u32;
    for i in 0..=n {
        // from one side of the band, around the outside, to the other side
        let v = dir(facing + 180.0 + 90.0 - 180.0 * i as f32 / n as f32);
        let q = p - v * (half - f / 2.0);
        let col = color(q);
        mesh.colored_vertex(q, col);
        mesh.colored_vertex(p - v * (half + f / 2.0), transparent(col));
    }
    for i in 0..n as u32 {
        let (a, b) = (base + i * 2, base + (i + 1) * 2);
        mesh.add_triangle(ci, a, b);
        mesh.add_triangle(a, a + 1, b + 1);
        mesh.add_triangle(a, b + 1, b);
    }
}

fn seg(t: f32, a: f32, b: f32) -> f32 {
    ((t - a) / (b - a)).clamp(0.0, 1.0)
}

fn ease_in_out(x: f32) -> f32 {
    if x < 0.5 { 4.0 * x * x * x } else { 1.0 - (-2.0 * x + 2.0).powi(3) / 2.0 }
}

fn ease_out_back(x: f32) -> f32 {
    let (c1, c3) = (1.70158, 2.70158);
    1.0 + c3 * (x - 1.0).powi(3) + c1 * (x - 1.0).powi(2)
}

fn ease_out_expo(x: f32) -> f32 {
    if x >= 1.0 { 1.0 } else { 1.0 - 2f32.powf(-10.0 * x) }
}
