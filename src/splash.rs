//! The opening animation: the logo alone in the middle of the screen, in a window of its own
//! with real per-pixel transparency (a layered window), so it floats over the desktop whatever
//! the graphics driver does with OpenGL. A blue dot pops up, slides to the edge and draws the
//! ring, which glows once. It plays while the app loads; once the app's window shows, the logo
//! fades out over it and the app's content fades in.
//!
//! The logo is drawn in software, from distance fields: the same art as the icon (a gap at the
//! upper right, rounded ends, a diagonal gradient), smooth at any size.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The ring is complete and has glowed once; the app may show from here on.
pub const DRAWN: f32 = 2.05;
/// How long the logo takes to fade out once the app shows.
const EXIT: f32 = 0.4;
/// Size of the logo's box, in points (the ring fills it like the icon fills its square).
const LOGO: f32 = 210.0;

#[derive(Default)]
struct Shared {
    drawn: AtomicBool,
    app_shown: AtomicBool,
}

pub struct Splash {
    shared: Arc<Shared>,
}

impl Splash {
    /// Opens the splash window and starts the animation on its own thread.
    pub fn start() -> Option<Splash> {
        let shared = Arc::new(Shared::default());
        let s = shared.clone();
        std::thread::Builder::new()
            .name("splash".into())
            .spawn(move || {
                #[cfg(windows)]
                win::run(&s);
                // whatever happened, never hold the app back
                s.drawn.store(true, Ordering::SeqCst);
            })
            .ok()?;
        Some(Splash { shared })
    }

    /// Blocks until the logo has been drawn (at most a few seconds), so the app never shows
    /// before the animation has played. Called while the app's window is still hidden.
    pub fn wait_until_drawn(&self) {
        let until = Instant::now() + Duration::from_secs(4);
        while !self.shared.drawn.load(Ordering::SeqCst) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The app's window is on screen: the logo fades out.
    pub fn app_shown(&self) {
        self.shared.app_shown.store(true, Ordering::SeqCst);
    }
}

/// One frame as premultiplied BGRA (the layout a layered window takes), `n` × `n` pixels.
/// `t` is the time since the start, `exit` goes 0 → 1 as the logo fades out.
pub fn render(buf: &mut [u8], n: usize, l: f32, t: f32, exit: f32) {
    let c = n as f32 / 2.0;
    let (a0, a1) = ring_angles();
    let pop = ease_out_back(seg(t, 0.0, 0.45));
    let mv = ease_in_out(seg(t, 0.45, 0.8));
    let sweep = ease_in_out(seg(t, 0.8, 1.7));
    let pulse = (std::f32::consts::PI * seg(t, 1.7, DRAWN)).sin();
    // while waiting for the app, the glow breathes slowly
    let breathe = if t > DRAWN { 0.5 - 0.5 * (std::f32::consts::TAU * (t - DRAWN) / 1.6).cos() } else { 0.0 };
    let ex = ease_in_out(exit);
    let fade = 1.0 - ex;

    enum Shape {
        Dot { x: f32, y: f32, r: f32 },
        Ring { s: f32, span: f32, glow: f32 },
    }
    let shape = if t < 0.8 {
        let (ex_, ey_) = dir(a0);
        let grow = if t < 0.45 { 1.0 } else { 1.0 + 0.25 * (1.0 - mv) };
        Shape::Dot { x: ex_ * 0.375 * l * mv, y: ey_ * 0.375 * l * mv, r: 0.095 * l * pop * grow }
    } else {
        let s = l * (1.0 + 0.06 * pulse) * (1.0 - 0.12 * ex);
        Shape::Ring { s, span: (a1 - a0) * sweep, glow: 0.35 + 0.65 * pulse + 0.25 * breathe }
    };

    for py in 0..n {
        for px in 0..n {
            let x = px as f32 + 0.5 - c;
            let y = py as f32 + 0.5 - c;
            let (col, dist, glow_amt, glow_len) = match shape {
                Shape::Dot { x: dx, y: dy, r } => {
                    if r <= 0.0 {
                        ([0.0; 3], f32::MAX, 0.0, 1.0)
                    } else {
                        let d = ((x - dx).powi(2) + (y - dy).powi(2)).sqrt() - r;
                        let hl = ((x - dx + 0.4 * r).powi(2) + (y - dy + 0.4 * r).powi(2)).sqrt() / (1.4 * r);
                        (mix([90.0, 210.0, 255.0], [37.0, 99.0, 235.0], hl.min(1.0)), d, 0.45, r * 0.9)
                    }
                }
                Shape::Ring { s, span, glow } => {
                    let d = arc_distance(x, y, 0.375 * s, a0, span) - 0.095 * s;
                    let g = ((x + s / 2.0) + (y + s / 2.0)) / (2.0 * s);
                    (mix([56.0, 200.0, 255.0], [29.0, 78.0, 216.0], ((g - 0.15) / 0.7).clamp(0.0, 1.0)), d, 0.5 * glow, s * 0.07)
                }
            };
            let a = (0.5 - dist).clamp(0.0, 1.0) * fade;
            let ga = if dist > 0.0 { glow_amt * (-dist / glow_len).exp() * fade } else { 0.0 };
            let gc = [59.0, 130.0, 246.0];
            let out_a = a + ga * (1.0 - a);
            let i = (py * n + px) * 4;
            // premultiplied BGRA
            for (k, ch) in [2usize, 1, 0].into_iter().enumerate() {
                let v = col[ch] * a + gc[ch] * ga * (1.0 - a);
                buf[i + k] = v.round().clamp(0.0, 255.0) as u8;
            }
            buf[i + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// Developer aid: OO_SPLASH_FRAMES=folder writes the whole animation as PNGs at 30 frames a
/// second (drawing, a short hold, then the fade out) and exits. Used for the README's GIF.
pub fn write_frames(dir: &str) {
    let n = 400usize;
    let mut buf = vec![0u8; n * n * 4];
    let _ = std::fs::create_dir_all(dir);
    let fps = 30.0;
    let hold = 2.6;
    let mut frames: Vec<(f32, f32)> = (0..(hold * fps) as usize).map(|i| (i as f32 / fps, 0.0)).collect();
    frames.extend((0..=(EXIT * fps) as usize).map(|i| (hold + i as f32 / fps, i as f32 / (EXIT * fps))));
    for (k, (t, e)) in frames.into_iter().enumerate() {
        render(&mut buf, n, 230.0, t, e);
        // back to straight RGBA for the PNG
        let mut rgba = vec![0u8; n * n * 4];
        for i in 0..n * n {
            let a = buf[i * 4 + 3] as f32 / 255.0;
            for k in 0..3 {
                rgba[i * 4 + k] = if a > 0.0 { (buf[i * 4 + 2 - k] as f32 / a).min(255.0) as u8 } else { 0 };
            }
            rgba[i * 4 + 3] = buf[i * 4 + 3];
        }
        let _ = image::save_buffer(format!("{dir}/{k:03}.png"), &rgba, n as u32, n as u32, image::ExtendedColorType::Rgba8);
    }
}

/// The ring runs clockwise from a0 to a1 (degrees, 0 = east, y down), leaving a gap at the
/// upper right whose rounded ends reach -22° and -62°, like the icon.
fn ring_angles() -> (f32, f32) {
    let ext = (0.095f32 / 0.375).asin().to_degrees();
    (-22.0 + ext, 298.0 - ext)
}

/// Distance from (x, y) to an arc of radius `r` from `from` degrees, `span` degrees clockwise.
fn arc_distance(x: f32, y: f32, r: f32, from: f32, span: f32) -> f32 {
    let ang = y.atan2(x).to_degrees();
    if (ang - from).rem_euclid(360.0) <= span {
        return ((x * x + y * y).sqrt() - r).abs();
    }
    let end = |deg: f32| {
        let (dx, dy) = dir(deg);
        ((x - dx * r).powi(2) + (y - dy * r).powi(2)).sqrt()
    };
    end(from).min(end(from + span))
}

fn dir(deg: f32) -> (f32, f32) {
    let a = deg.to_radians();
    (a.cos(), a.sin())
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn seg(t: f32, a: f32, b: f32) -> f32 {
    ((t - a) / (b - a)).clamp(0.0, 1.0)
}

pub fn ease_in_out(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x < 0.5 { 4.0 * x * x * x } else { 1.0 - (-2.0 * x + 2.0).powi(3) / 2.0 }
}

fn ease_out_back(x: f32) -> f32 {
    let (c1, c3) = (1.70158, 2.70158);
    1.0 + c3 * (x - 1.0).powi(3) + c1 * (x - 1.0).powi(2)
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{POINT, RECT, SIZE};
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn run(shared: &Shared) {
        unsafe {
            // sharp on high-DPI screens (the app's window asks for the same)
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let scale = GetDpiForSystem() as f32 / 96.0;
            let l = LOGO * scale;
            let n = (l * 1.7).ceil() as i32;

            let hinst = GetModuleHandleW(null());
            let class = wide("OpenOptimizerSplash");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: hinst,
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassExW(&wc);
            // centered on the work area of the main screen
            let mut area: RECT = std::mem::zeroed();
            SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut area as *mut RECT as *mut _, 0);
            let x = (area.left + area.right) / 2 - n / 2;
            let y = (area.top + area.bottom) / 2 - n / 2;
            let title = wide("Open Optimizer");
            // layered (per-pixel alpha), on top, no taskbar button, never takes focus or clicks
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                x,
                y,
                n,
                n,
                null_mut(),
                null_mut(),
                hinst,
                null(),
            );
            if hwnd.is_null() {
                return;
            }
            let screen = GetDC(null_mut());
            let mem = CreateCompatibleDC(screen);
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: n,
                biHeight: -n, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits: *mut core::ffi::c_void = null_mut();
            let dib = CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if dib.is_null() || bits.is_null() {
                DestroyWindow(hwnd);
                return;
            }
            let old = SelectObject(mem, dib as _);
            let buf = std::slice::from_raw_parts_mut(bits as *mut u8, (n * n * 4) as usize);
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let (pos, size, src) = (POINT { x, y }, SIZE { cx: n, cy: n }, POINT { x: 0, y: 0 });

            let start = Instant::now();
            let mut exit_at: Option<Instant> = None;
            let mut shown = false;
            loop {
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let t = start.elapsed().as_secs_f32();
                if t >= DRAWN {
                    shared.drawn.store(true, Ordering::SeqCst);
                }
                // the app is on screen (or never came: give up after a while)
                if exit_at.is_none() && t >= DRAWN && (shared.app_shown.load(Ordering::SeqCst) || t > 20.0) {
                    exit_at = Some(Instant::now());
                }
                let exit = exit_at.map_or(0.0, |e| e.elapsed().as_secs_f32() / EXIT);
                if exit >= 1.0 {
                    break;
                }
                render(buf, n as usize, l, t, exit);
                GdiFlush();
                UpdateLayeredWindow(hwnd, screen, &pos, &size, mem, &src, 0, &blend, ULW_ALPHA);
                if !shown {
                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    shown = true;
                }
                std::thread::sleep(Duration::from_millis(6));
            }
            SelectObject(mem, old);
            DeleteObject(dib as _);
            DeleteDC(mem);
            ReleaseDC(null_mut(), screen);
            DestroyWindow(hwnd);
        }
    }
}
