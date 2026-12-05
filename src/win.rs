//! Small Windows helpers: registry, PowerShell, processes, memory.

use std::os::windows::process::CommandExt;
use std::process::Command;

use serde::{Deserialize, Serialize};
use winreg::enums::*;
use winreg::{RegKey, RegValue};

use crate::catalog::{Hive, Val};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RegData {
    Dw(u32),
    Sz(String),
    Bin(Vec<u8>),
    /// Another type we keep byte for byte (vtype, bytes).
    Raw(u32, Vec<u8>),
}

impl RegData {
    pub fn from_val(v: &Val) -> Self {
        match v {
            Val::Dw(d) => RegData::Dw(*d),
            Val::Sz(s) => RegData::Sz((*s).to_string()),
            Val::Bin(b) => RegData::Bin(b.to_vec()),
        }
    }
}

fn root(h: Hive) -> RegKey {
    match h {
        Hive::Hkcu => RegKey::predef(HKEY_CURRENT_USER),
        Hive::Hklm => RegKey::predef(HKEY_LOCAL_MACHINE),
    }
}

fn utf16z(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 2 + 2);
    for u in s.encode_utf16().chain(std::iter::once(0)) {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

fn from_utf16(b: &[u8]) -> String {
    let v: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let end = v.iter().position(|&c| c == 0).unwrap_or(v.len());
    String::from_utf16_lossy(&v[..end])
}

fn regtype_num(t: &RegType) -> u32 {
    match t {
        REG_NONE => 0,
        REG_SZ => 1,
        REG_EXPAND_SZ => 2,
        REG_BINARY => 3,
        REG_DWORD => 4,
        REG_DWORD_BIG_ENDIAN => 5,
        REG_LINK => 6,
        REG_MULTI_SZ => 7,
        REG_QWORD => 11,
        _ => 0,
    }
}

fn regtype_from(n: u32) -> RegType {
    match n {
        1 => REG_SZ,
        2 => REG_EXPAND_SZ,
        3 => REG_BINARY,
        4 => REG_DWORD,
        7 => REG_MULTI_SZ,
        11 => REG_QWORD,
        _ => REG_NONE,
    }
}

pub fn key_exists(h: Hive, path: &str) -> bool {
    root(h).open_subkey_with_flags(path, KEY_READ).is_ok()
}

pub fn reg_read(h: Hive, path: &str, name: &str) -> Option<RegData> {
    let k = root(h).open_subkey_with_flags(path, KEY_READ).ok()?;
    let v = k.get_raw_value(name).ok()?;
    Some(match v.vtype {
        REG_DWORD if v.bytes.len() >= 4 => RegData::Dw(u32::from_le_bytes([v.bytes[0], v.bytes[1], v.bytes[2], v.bytes[3]])),
        REG_SZ => RegData::Sz(from_utf16(&v.bytes)),
        REG_BINARY => RegData::Bin(v.bytes.to_vec()),
        ref other => RegData::Raw(regtype_num(other), v.bytes.to_vec()),
    })
}

pub fn reg_write(h: Hive, path: &str, name: &str, data: &RegData) -> Result<(), String> {
    let (k, _) = root(h)
        .create_subkey_with_flags(path, KEY_ALL_ACCESS)
        .map_err(|e| friendly_io(&e))?;
    let rv = match data {
        RegData::Dw(d) => RegValue { bytes: d.to_le_bytes().to_vec().into(), vtype: REG_DWORD },
        RegData::Sz(s) => RegValue { bytes: utf16z(s).into(), vtype: REG_SZ },
        RegData::Bin(b) => RegValue { bytes: b.clone().into(), vtype: REG_BINARY },
        RegData::Raw(t, b) => RegValue { bytes: b.clone().into(), vtype: regtype_from(*t) },
    };
    k.set_raw_value(name, &rv).map_err(|e| friendly_io(&e))
}

pub fn reg_delete(h: Hive, path: &str, name: &str) -> Result<(), String> {
    match root(h).open_subkey_with_flags(path, KEY_ALL_ACCESS) {
        Ok(k) => match k.delete_value(name) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(friendly_io(&e)),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(friendly_io(&e)),
    }
}

pub fn key_create_default(h: Hive, path: &str) -> Result<(), String> {
    let (k, _) = root(h).create_subkey_with_flags(path, KEY_ALL_ACCESS).map_err(|e| friendly_io(&e))?;
    k.set_raw_value("", &RegValue { bytes: utf16z("").into(), vtype: REG_SZ }).map_err(|e| friendly_io(&e))
}

pub fn key_delete(h: Hive, path: &str) -> Result<(), String> {
    match root(h).delete_subkey_all(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(friendly_io(&e)),
    }
}

pub fn subkeys(h: Hive, path: &str) -> Vec<String> {
    root(h)
        .open_subkey_with_flags(path, KEY_READ)
        .map(|k| k.enum_keys().filter_map(|r| r.ok()).collect())
        .unwrap_or_default()
}

pub fn values(h: Hive, path: &str) -> Vec<(String, String)> {
    let Ok(k) = root(h).open_subkey_with_flags(path, KEY_READ) else { return vec![] };
    k.enum_values()
        .filter_map(|r| r.ok())
        .map(|(n, v)| {
            let s = match v.vtype {
                REG_SZ | REG_EXPAND_SZ => from_utf16(&v.bytes),
                _ => String::new(),
            };
            (n, s)
        })
        .collect()
}

pub fn reg_string(h: Hive, path: &str, name: &str) -> Option<String> {
    match reg_read(h, path, name)? {
        RegData::Sz(s) => Some(s),
        RegData::Raw(2, b) => Some(from_utf16(&b)),
        RegData::Dw(d) => Some(d.to_string()),
        _ => None,
    }
}

fn friendly_io(e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::PermissionDenied {
        "Acesso negado: rode o Open Optimizer como administrador.".into()
    } else {
        e.to_string()
    }
}

/// True when the process runs as administrator: its token is elevated (or, if that can't be
/// read, it can write to HKLM).
pub fn is_admin() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut tok: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) != 0 {
            let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
            let mut len = 0u32;
            let size = std::mem::size_of::<TOKEN_ELEVATION>() as u32;
            let ok = GetTokenInformation(tok, TokenElevation, &mut e as *mut TOKEN_ELEVATION as *mut _, size, &mut len) != 0;
            CloseHandle(tok);
            if ok {
                return e.TokenIsElevated != 0;
            }
        }
    }
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SOFTWARE", KEY_WRITE)
        .is_ok()
}

/// Marks the copy started by relaunch_elevated_and_wait, so it never relaunches itself again.
pub const ELEVATED_ARG: &str = "--elevated";

pub fn decode_output(b: &[u8]) -> String {
    match String::from_utf8(b.to_vec()) {
        Ok(s) => s,
        Err(_) => b.iter().map(|&c| c as char).collect(),
    }
}

/// Run a PowerShell script hidden and return stdout, or the error text.
pub fn ps(script: &str) -> Result<String, String> {
    let full = format!(
        "$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; try {{ [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false }} catch {{}}\n{script}"
    );
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &full])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("PowerShell não abriu: {e}"))?;
    let so = decode_output(&out.stdout);
    if out.status.success() {
        Ok(so)
    } else {
        let se = decode_output(&out.stderr);
        let first = |t: &str| t.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string);
        let last = |t: &str| t.lines().map(str::trim).rev().find(|l| !l.is_empty()).map(str::to_string);
        let mut msg = first(&se)
            .or_else(|| last(&so))
            .unwrap_or_else(|| format!("o comando terminou com código {}", out.status.code().unwrap_or(-1)));
        // PowerShell prefixes errors with the failing statement; keep the human part
        if let Some(i) = msg.find(" : ") {
            if i < 60 {
                msg = msg[i + 3..].to_string();
            }
        }
        if msg.to_lowercase().contains("acesso negado") || msg.to_lowercase().contains("access is denied") || msg.contains("0x80070005") {
            msg = "Acesso negado: rode o Open Optimizer como administrador.".into();
        }
        Err(msg)
    }
}

pub fn cmd(exe: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(exe)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    let so = decode_output(&out.stdout);
    if out.status.success() { Ok(so) } else { Err(format!("{}{}", so, decode_output(&out.stderr))) }
}

pub fn open_path(p: &str) {
    let _ = Command::new("explorer.exe").arg(p).creation_flags(CREATE_NO_WINDOW).spawn();
}

pub fn open_url(u: &str) {
    let _ = Command::new("rundll32.exe").args(["url.dll,FileProtocolHandler", u]).spawn();
}

pub fn relaunch_as_admin() {
    if let Ok(exe) = std::env::current_exe() {
        let script = format!("Start-Process -FilePath '{}' -Verb RunAs", exe.display().to_string().replace('\'', "''"));
        let _ = Command::new("powershell.exe")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

/// Start this program again elevated (UAC prompt) with the same arguments.
/// Returns true when the elevated copy was started (the person accepted).
pub fn relaunch_elevated_and_wait() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let args: Vec<String> = std::env::args().skip(1).chain(std::iter::once(ELEVATED_ARG.to_string())).map(|a| format!("'{}'", a.replace('\'', "''"))).collect();
    let arg_list = format!(" -ArgumentList {}", args.join(","));
    let script = format!(
        "try {{ Start-Process -FilePath '{}' -Verb RunAs{} -ErrorAction Stop; exit 0 }} catch {{ exit 1 }}",
        exe.display().to_string().replace('\'', "''"),
        arg_list
    );
    Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

// ---------------- cpu ----------------

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct FileTime {
    lo: u32,
    hi: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
}

fn ft(f: FileTime) -> u64 {
    ((f.hi as u64) << 32) | f.lo as u64
}

/// Total CPU use since the previous call, from the system's idle/kernel/user times.
pub fn cpu_percent() -> f32 {
    use std::sync::Mutex;
    static LAST: Mutex<Option<(u64, u64)>> = Mutex::new(None);
    let (mut i, mut k, mut u) = (FileTime::default(), FileTime::default(), FileTime::default());
    if unsafe { GetSystemTimes(&mut i, &mut k, &mut u) } == 0 {
        return 0.0;
    }
    let idle = ft(i);
    let total = ft(k) + ft(u); // kernel time includes idle time
    let mut last = LAST.lock().unwrap();
    let r = match *last {
        Some((li, lt)) if total > lt => {
            let dt = (total - lt) as f64;
            let di = idle.saturating_sub(li) as f64;
            ((1.0 - di / dt) * 100.0).clamp(0.0, 100.0) as f32
        }
        _ => 0.0,
    };
    *last = Some((idle, total));
    r
}

// ---------------- memory ----------------

#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
    fn CloseHandle(h: isize) -> i32;
    fn K32EmptyWorkingSet(h: isize) -> i32;
    fn TerminateProcess(h: isize, code: u32) -> i32;
}

/// Trim the working set of every process we may open. Returns how many were trimmed.
pub fn empty_working_sets(pids: &[u32]) -> usize {
    const PROCESS_SET_QUOTA: u32 = 0x0100;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    let mut n = 0;
    for &pid in pids {
        unsafe {
            let h = OpenProcess(PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h != 0 {
                if K32EmptyWorkingSet(h) != 0 {
                    n += 1;
                }
                CloseHandle(h);
            }
        }
    }
    n
}

pub fn kill(pid: u32) -> bool {
    const PROCESS_TERMINATE: u32 = 0x0001;
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if h == 0 {
            return false;
        }
        let ok = TerminateProcess(h, 1) != 0;
        CloseHandle(h);
        ok
    }
}

/// Purge the standby list (system file cache). Needs administrator rights.
pub fn purge_standby_list() -> Result<(), String> {
    // Done through PowerShell + inline C# so we don't need privilege plumbing here.
    let script = r#"
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices;
public static class OoMem {
  [StructLayout(LayoutKind.Sequential, Pack=1)] struct TP { public int Count; public long Luid; public int Attr; }
  [DllImport("advapi32.dll", SetLastError=true)] static extern bool OpenProcessToken(IntPtr h, int acc, out IntPtr t);
  [DllImport("advapi32.dll", SetLastError=true)] static extern bool LookupPrivilegeValue(string s, string n, out long l);
  [DllImport("advapi32.dll", SetLastError=true)] static extern bool AdjustTokenPrivileges(IntPtr t, bool d, ref TP n, int l, IntPtr p, IntPtr r);
  [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
  [DllImport("ntdll.dll")] static extern int NtSetSystemInformation(int c, ref int i, int l);
  public static int Purge() {
    IntPtr t; OpenProcessToken(GetCurrentProcess(), 0x28, out t);
    TP tp = new TP(); tp.Count = 1; tp.Attr = 2; LookupPrivilegeValue(null, "SeProfileSingleProcessPrivilege", out tp.Luid);
    AdjustTokenPrivileges(t, false, ref tp, 0, IntPtr.Zero, IntPtr.Zero);
    int cmd = 4; return NtSetSystemInformation(80, ref cmd, 4);
  }
}
'@
[OoMem]::Purge()
"#;
    let out = ps(script)?;
    if out.trim() == "0" { Ok(()) } else { Err(format!("código {}", out.trim())) }
}
