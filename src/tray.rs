//! The icon in the notification area (next to the clock). While the app runs it sits there:
//! a click opens the window, the right-button menu has "Abrir" and "Sair". Closing the window
//! only hides it to the tray, and when Windows starts the app at logon it goes straight there.
//!
//! The icon lives on a thread of its own with a hidden window that receives its clicks. That
//! window also lets a second copy of the app find the one already running and bring it up.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use eframe::egui;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLASS: &str = "OpenOptimizerTray";
const WM_TRAY: u32 = WM_APP + 1;
/// Sent by a second copy of the app: show the window.
const WM_SHOW_APP: u32 = WM_APP + 2;
const ID_OPEN: usize = 1;
const ID_QUIT: usize = 2;
const TIMER_RETRY: usize = 1;

static MAIN: AtomicIsize = AtomicIsize::new(0);
static TRAY: AtomicIsize = AtomicIsize::new(0);
static CTX: OnceLock<egui::Context> = OnceLock::new();
static QUITTING: AtomicBool = AtomicBool::new(false);
static ADDED: AtomicBool = AtomicBool::new(false);
static HINTED: AtomicBool = AtomicBool::new(false);
static TASKBAR_CREATED: AtomicIsize = AtomicIsize::new(0);

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy(dst: &mut [u16], s: &str) {
    let n = dst.len() - 1;
    for (d, c) in dst.iter_mut().zip(s.encode_utf16().take(n)) {
        *d = c;
    }
}

/// If the app is already running, bring its window up and return true (this copy should exit).
pub fn signal_running_instance() -> bool {
    let class = w(CLASS);
    unsafe {
        let h = FindWindowW(class.as_ptr(), std::ptr::null());
        if h.is_null() {
            return false;
        }
        AllowSetForegroundWindow(ASFW_ANY);
        PostMessageW(h, WM_SHOW_APP, 0, 0);
    }
    true
}

/// Put the icon in the tray for the window `main`.
pub fn start(ctx: egui::Context, main: isize) {
    MAIN.store(main, Ordering::SeqCst);
    let _ = CTX.set(ctx);
    let _ = std::thread::Builder::new().name("tray".into()).spawn(run);
}

pub fn active() -> bool {
    TRAY.load(Ordering::SeqCst) != 0
}

/// "Sair" was chosen: the next close request really closes.
pub fn quitting() -> bool {
    QUITTING.load(Ordering::SeqCst)
}

fn main_hwnd() -> HWND {
    MAIN.load(Ordering::SeqCst) as HWND
}

/// Hide the main window to the tray (the first time, a balloon says where it went).
pub fn hide_main() {
    unsafe {
        ShowWindow(main_hwnd(), SW_HIDE);
    }
    if !HINTED.swap(true, Ordering::SeqCst) {
        notify_info("Open Optimizer continua aberto", "Ele fica aqui na bandeja. Clique no ícone para abrir, ou com o botão direito para sair.");
    }
}

/// Bring the main window up and to the front.
pub fn show_main() {
    let h = main_hwnd();
    unsafe {
        set_cloak(h, false);
        if IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        } else {
            ShowWindow(h, SW_SHOW);
        }
        SetForegroundWindow(h);
    }
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}

/// Make the window invisible without hiding it (no flash while eframe shows it the first time).
pub fn set_cloak(h: HWND, on: bool) {
    let v: i32 = on as i32;
    unsafe {
        DwmSetWindowAttribute(h, DWMWA_CLOAK as u32, &v as *const i32 as *const _, 4);
    }
}

pub fn cloak_main(on: bool) {
    set_cloak(main_hwnd(), on);
}

/// Take the icon out of the tray (when the app ends).
pub fn remove() {
    let h = TRAY.load(Ordering::SeqCst) as HWND;
    if h.is_null() {
        return;
    }
    let mut nid = base(h);
    nid.uFlags = 0;
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }
    ADDED.store(false, Ordering::SeqCst);
}

fn quit() {
    QUITTING.store(true, Ordering::SeqCst);
    remove();
    unsafe {
        PostMessageW(main_hwnd(), WM_CLOSE, 0, 0);
    }
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
    // if the window is hidden and eframe doesn't get to close it, end anyway
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(4));
        std::process::exit(0);
    });
}

fn base(h: HWND) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = h;
    nid.uID = 1;
    nid
}

fn notify_info(title: &str, text: &str) {
    let h = TRAY.load(Ordering::SeqCst) as HWND;
    if h.is_null() || !ADDED.load(Ordering::SeqCst) {
        return;
    }
    let mut nid = base(h);
    nid.uFlags = NIF_INFO;
    copy(&mut nid.szInfoTitle, title);
    copy(&mut nid.szInfo, text);
    nid.dwInfoFlags = NIIF_INFO;
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn add_icon(h: HWND) -> bool {
    let mut nid = base(h);
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let cx = GetSystemMetrics(SM_CXSMICON);
        let cy = GetSystemMetrics(SM_CYSMICON);
        // resource 1 = assets/icon.ico, embedded by build.rs
        let mut icon = LoadImageW(inst, 1 as _, IMAGE_ICON, cx, cy, LR_DEFAULTCOLOR) as HICON;
        if icon.is_null() {
            icon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
        }
        nid.hIcon = icon;
    }
    copy(&mut nid.szTip, "Open Optimizer");
    let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) } != 0;
    ADDED.store(ok, Ordering::SeqCst);
    ok
}

fn menu(h: HWND) {
    unsafe {
        let m = CreatePopupMenu();
        if m.is_null() {
            return;
        }
        let open = w("Abrir Open Optimizer");
        let quit_txt = w("Sair");
        AppendMenuW(m, MF_STRING, ID_OPEN, open.as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(m, MF_STRING, ID_QUIT, quit_txt.as_ptr());
        SetMenuDefaultItem(m, ID_OPEN as u32, 0);
        let mut p = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p);
        // the menu closes when clicking elsewhere only if its owner is in front
        SetForegroundWindow(h);
        let cmd = TrackPopupMenu(m, TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY, p.x, p.y, 0, h, std::ptr::null());
        PostMessageW(h, WM_NULL, 0, 0);
        DestroyMenu(m);
        match cmd as usize {
            ID_OPEN => show_main(),
            ID_QUIT => quit(),
            _ => {}
        }
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let tb = TASKBAR_CREATED.load(Ordering::SeqCst) as u32;
    if msg == WM_TRAY {
        match lp as u32 {
            WM_LBUTTONUP | WM_LBUTTONDBLCLK => show_main(),
            WM_RBUTTONUP | WM_CONTEXTMENU => menu(h),
            _ => {}
        }
        return 0;
    }
    if msg == WM_SHOW_APP {
        show_main();
        return 0;
    }
    if tb != 0 && msg == tb {
        // Explorer restarted: the tray is new and empty
        if !quitting() {
            add_icon(h);
        }
        return 0;
    }
    if msg == WM_TIMER && wp == TIMER_RETRY {
        // at logon the taskbar may not be ready yet
        if quitting() || add_icon(h) {
            unsafe { KillTimer(h, TIMER_RETRY) };
        }
        return 0;
    }
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}

fn run() {
    let class = w(CLASS);
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&wc);
        let h = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), class.as_ptr(), WS_POPUP, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null());
        if h.is_null() {
            return;
        }
        let tb_name = w("TaskbarCreated");
        let tb = RegisterWindowMessageW(tb_name.as_ptr());
        TASKBAR_CREATED.store(tb as isize, Ordering::SeqCst);
        // the app usually runs as administrator: let Explorer and a normal copy of the app reach it
        ChangeWindowMessageFilterEx(h, tb, MSGFLT_ALLOW, std::ptr::null_mut());
        ChangeWindowMessageFilterEx(h, WM_SHOW_APP, MSGFLT_ALLOW, std::ptr::null_mut());
        TRAY.store(h as isize, Ordering::SeqCst);
        if !add_icon(h) {
            SetTimer(h, TIMER_RETRY, 1000, None);
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
