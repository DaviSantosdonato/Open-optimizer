//! Live network numbers for the Rede page, all measured off the UI thread:
//! - how fast data is coming in and going out right now (the network cards' byte counters);
//! - a speed test on demand (ping, then download and upload against Cloudflare's speed servers);
//! - how long each DNS server in use (the provider's, the router's or a public one) takes to answer.

use std::collections::VecDeque;
use std::net::UdpSocket;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Samples of the live rates (one every half second: 30 seconds of history).
const HISTORY: usize = 60;
const SAMPLE: Duration = Duration::from_millis(500);
/// 25 MB per request (the server refuses much larger ones); each connection asks again until the phase ends.
const DOWN_URL: &str = "https://speed.cloudflare.com/__down?bytes=25000000";
/// Backup for the download when Cloudflare says "too many tests" (HTTP 429): Vultr's São Paulo
/// test file (1 GB, so each connection keeps a single request for the whole phase).
const DOWN_BACKUP_URL: &str = "https://sao-br-ping.vultr.com/vultr.com.1000MB.bin";
const UP_URL: &str = "https://speed.cloudflare.com/__up";
/// Parallel connections per phase (one connection rarely fills a fast line).
const STREAMS: usize = 4;
const PHASE_SECS: u64 = 8;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Phase {
    #[default]
    Idle,
    Ping,
    Download,
    Upload,
}

#[derive(Default, Clone)]
pub struct SpeedTest {
    pub phase: Phase,
    pub phase_started: Option<Instant>,
    pub ping_ms: Option<f32>,
    pub down_mbps: Option<f32>,
    pub up_mbps: Option<f32>,
    pub error: Option<String>,
    /// a part that could not be measured this time (shown softly, the rest of the result stands)
    pub note: Option<String>,
    /// who served the test, for the result line
    pub server: Option<String>,
    /// "14:32", when the last test finished
    pub when: Option<String>,
    samples: Vec<f32>,
}

impl SpeedTest {
    pub fn running(&self) -> bool {
        self.phase != Phase::Idle
    }
    /// 0..1 through the whole test, for its progress bar.
    pub fn progress(&self) -> f32 {
        let t = self.phase_started.map(|s| s.elapsed().as_secs_f32()).unwrap_or(0.0);
        let phase = (t / PHASE_SECS as f32).min(1.0);
        match self.phase {
            Phase::Idle => 1.0,
            Phase::Ping => 0.06 * (t / 2.0).min(1.0),
            Phase::Download => 0.06 + 0.47 * phase,
            Phase::Upload => 0.53 + 0.47 * phase,
        }
    }
}

#[derive(Clone)]
pub struct DnsProbe {
    pub server: String,
    pub last: Option<f32>,
    pub history: VecDeque<f32>,
    /// answers that never came, out of the recent tries
    pub misses: u32,
}

#[derive(Default)]
pub struct Shared {
    /// last time the Rede page was on screen: the meters rest while it is not (no CPU, no traffic)
    pub seen: Option<Instant>,
    /// Mbps, oldest first
    pub down: VecDeque<f32>,
    pub up: VecDeque<f32>,
    pub test: SpeedTest,
    pub dns: Vec<DnsProbe>,
}

pub struct NetMon {
    pub shared: Arc<Mutex<Shared>>,
    ctx: egui::Context,
}

/// Whether anyone is looking at the meters (the page was drawn in the last 3 s) or a test runs.
fn watched(shared: &Arc<Mutex<Shared>>) -> bool {
    let s = shared.lock().unwrap();
    s.test.running() || s.seen.is_some_and(|t| t.elapsed() < Duration::from_secs(3))
}

impl NetMon {
    /// Called by the page each time it is drawn.
    pub fn touch(&self) {
        self.shared.lock().unwrap().seen = Some(Instant::now());
    }

    pub fn start(ctx: &egui::Context) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        // the byte counters, every half second
        {
            let shared = shared.clone();
            let ctx = ctx.clone();
            std::thread::Builder::new()
                .name("net-rates".into())
                .spawn(move || {
                    let mut prev = totals();
                    let mut t_prev = Instant::now();
                    loop {
                        std::thread::sleep(SAMPLE);
                        if !watched(&shared) {
                            prev = None;
                            continue;
                        }
                        let now = totals();
                        let dt = t_prev.elapsed().as_secs_f64().max(0.05);
                        t_prev = Instant::now();
                        if let (Some((i0, o0)), Some((i1, o1))) = (prev, now) {
                            let down = (i1.saturating_sub(i0)) as f64 * 8.0 / dt / 1e6;
                            let up = (o1.saturating_sub(o0)) as f64 * 8.0 / dt / 1e6;
                            let mut s = shared.lock().unwrap();
                            push(&mut s.down, down as f32, HISTORY);
                            push(&mut s.up, up as f32, HISTORY);
                            let sample = match s.test.phase {
                                Phase::Download => Some(down as f32),
                                Phase::Upload => Some(up as f32),
                                _ => None,
                            };
                            if let Some(v) = sample {
                                s.test.samples.push(v);
                            }
                        }
                        prev = now;
                        ctx.request_repaint();
                    }
                })
                .expect("thread");
        }
        // the DNS servers in use, every two seconds
        {
            let shared = shared.clone();
            let ctx = ctx.clone();
            std::thread::Builder::new()
                .name("net-dns".into())
                .spawn(move || loop {
                    if !watched(&shared) {
                        std::thread::sleep(SAMPLE);
                        continue;
                    }
                    let servers: Vec<String> = shared.lock().unwrap().dns.iter().map(|d| d.server.clone()).collect();
                    for srv in servers {
                        let ms = dns_query_ms(&srv);
                        let mut s = shared.lock().unwrap();
                        if let Some(d) = s.dns.iter_mut().find(|d| d.server == srv) {
                            d.last = ms;
                            match ms {
                                Some(v) => {
                                    push(&mut d.history, v, 40);
                                    d.misses = d.misses.saturating_sub(1);
                                }
                                None => d.misses = (d.misses + 1).min(5),
                            }
                        }
                    }
                    ctx.request_repaint();
                    std::thread::sleep(Duration::from_secs(2));
                })
                .expect("thread");
        }
        NetMon { shared, ctx: ctx.clone() }
    }

    /// Which DNS servers to watch (the ones the connection uses).
    pub fn set_dns(&self, servers: &[String]) {
        let mut s = self.shared.lock().unwrap();
        if s.dns.iter().map(|d| &d.server).eq(servers.iter()) {
            return;
        }
        s.dns = servers.iter().map(|srv| DnsProbe { server: srv.clone(), last: None, history: VecDeque::new(), misses: 0 }).collect();
    }

    pub fn start_test(&self) {
        {
            let mut s = self.shared.lock().unwrap();
            if s.test.running() {
                return;
            }
            s.test = SpeedTest { phase: Phase::Ping, phase_started: Some(Instant::now()), ..Default::default() };
        }
        let shared = self.shared.clone();
        let ctx = self.ctx.clone();
        std::thread::Builder::new()
            .name("speed-test".into())
            .spawn(move || {
                let r = run_test(&shared, &ctx);
                let mut s = shared.lock().unwrap();
                if let Err(e) = r {
                    s.test.error = Some(e);
                }
                s.test.phase = Phase::Idle;
                s.test.phase_started = None;
                s.test.when = Some(clock());
                ctx.request_repaint();
            })
            .expect("thread");
    }
}

fn push(q: &mut VecDeque<f32>, v: f32, cap: usize) {
    q.push_back(v);
    while q.len() > cap {
        q.pop_front();
    }
}

/// Bytes received and sent so far by the physical network cards (not loopback, not the virtual
/// adapters, which would count the same traffic twice).
fn totals() -> Option<(u64, u64)> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, IF_TYPE_SOFTWARE_LOOPBACK, MIB_IF_TABLE2};
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table) != 0 || table.is_null() {
            return None;
        }
        let n = (*table).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), n);
        let (mut i, mut o) = (0u64, 0u64);
        for r in rows {
            // the network card itself: hardware, not one of the filter layers Windows stacks on top
            // of it (they repeat the same traffic), with something plugged in / associated
            let f = r.InterfaceAndOperStatusFlags._bitfield;
            let card = f & 0b001 != 0 && f & 0b010 == 0 && f & 0b100 != 0;
            if card && r.OperStatus == IfOperStatusUp && r.Type != IF_TYPE_SOFTWARE_LOOPBACK {
                i += r.InOctets;
                o += r.OutOctets;
            }
        }
        FreeMibTable(table as *const _);
        Some((i, o))
    }
}

/// Time for `server` to answer a DNS question (www.google.com, A record), in ms.
pub fn dns_query_ms(server: &str) -> Option<f32> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.set_read_timeout(Some(Duration::from_millis(1500))).ok()?;
    let id = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.subsec_nanos() & 0xffff) as u16;
    let mut q = vec![(id >> 8) as u8, id as u8, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in "www.google.com".split('.') {
        q.push(label.len() as u8);
        q.extend_from_slice(label.as_bytes());
    }
    q.extend_from_slice(&[0, 0, 1, 0, 1]);
    let t = Instant::now();
    sock.send_to(&q, (server, 53)).ok()?;
    let mut buf = [0u8; 512];
    loop {
        let (n, _) = sock.recv_from(&mut buf).ok()?;
        if n >= 4 && buf[0] == q[0] && buf[1] == q[1] && buf[2] & 0x80 != 0 {
            return Some(t.elapsed().as_secs_f32() * 1000.0);
        }
        if t.elapsed() > Duration::from_millis(1500) {
            return None;
        }
    }
}

fn curl() -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    format!(r"{root}\System32\curl.exe")
}

fn spawn_curl(args: &[&str]) -> Result<Child, String> {
    Command::new(curl())
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|_| "o curl do Windows não foi encontrado (precisa do Windows 10 1803 ou mais novo)".to_string())
}

/// Run `STREAMS` connections side by side for the length of a phase; each one starts a new
/// request as soon as its last one ends. True when at least one request went through.
fn run_streams(args: &[&str]) -> Result<bool, String> {
    let deadline = Instant::now() + Duration::from_secs(PHASE_SECS);
    if !std::path::Path::new(&curl()).exists() {
        return Err("o curl do Windows não foi encontrado (precisa do Windows 10 1803 ou mais novo)".into());
    }
    let ok = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let handles: Vec<_> = (0..STREAMS)
        .map(|_| {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            let ok = ok.clone();
            std::thread::spawn(move || {
                let mut refused = 0;
                loop {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left < Duration::from_millis(700) {
                        break;
                    }
                    let full = with_time(&args, left.as_secs().max(1));
                    let refs: Vec<&str> = full.iter().map(|a| a.as_str()).collect();
                    let Ok(mut c) = spawn_curl(&refs) else { break };
                    let hard_stop = deadline + Duration::from_secs(2);
                    loop {
                        match c.try_wait() {
                            Ok(Some(st)) => {
                                if st.success() || st.code() == Some(28) {
                                    ok.store(true, std::sync::atomic::Ordering::Relaxed);
                                    refused = 0;
                                } else {
                                    refused += 1;
                                }
                                break;
                            }
                            Ok(None) if Instant::now() > hard_stop => {
                                let _ = c.kill();
                                let _ = c.wait();
                                break;
                            }
                            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                            Err(_) => break,
                        }
                    }
                    if refused >= 2 {
                        // the server says no: stop asking instead of hammering it
                        break;
                    }
                    if refused > 0 {
                        std::thread::sleep(Duration::from_millis(400));
                    }
                }
            })
        })
        .collect();
    for h in handles {
        let _ = h.join();
    }
    Ok(ok.load(std::sync::atomic::Ordering::Relaxed))
}

fn with_time(args: &[String], secs: u64) -> Vec<String> {
    let mut v = vec!["--max-time".to_string(), secs.to_string()];
    v.extend(args.iter().map(|a| a.to_string()));
    v
}

/// The sustained speed of a phase: its samples after the first second and a half (connections
/// still ramping up), averaged over the better half, so a dip from other traffic doesn't sink it.
fn sustained(samples: &[f32]) -> Option<f32> {
    let mut v: Vec<f32> = samples.iter().skip(3).copied().filter(|x| *x > 0.05).collect();
    if v.is_empty() {
        v = samples.iter().copied().filter(|x| *x > 0.05).collect();
    }
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| b.partial_cmp(a).unwrap());
    let top = &v[..v.len().div_ceil(2)];
    Some(top.iter().sum::<f32>() / top.len() as f32)
}

fn set_phase(shared: &Arc<Mutex<Shared>>, ctx: &egui::Context, phase: Phase) {
    let mut s = shared.lock().unwrap();
    s.test.phase = phase;
    s.test.phase_started = Some(Instant::now());
    s.test.samples.clear();
    ctx.request_repaint();
}

fn run_test(shared: &Arc<Mutex<Shared>>, ctx: &egui::Context) -> Result<(), String> {
    // ping: best of three
    let ping = (0..3).filter_map(|_| crate::app::ping_once("speed.cloudflare.com")).fold(None, |a: Option<f32>, b| Some(a.map_or(b, |a| a.min(b))));
    shared.lock().unwrap().test.ping_ms = ping;

    // download
    set_phase(shared, ctx, Phase::Download);
    // -f: an HTTP error (the server refusing, e.g. too many tests in a row) is a failure, not a
    // "download" of a few bytes that would show up as a very slow line
    let mut ok = run_streams(&["-s", "-f", "-o", "NUL", DOWN_URL])?;
    let mut down_server = "Cloudflare";
    if !ok {
        // Cloudflare refused (it limits how much one connection downloads in a short time):
        // measure again on the backup server, from the start of the phase
        set_phase(shared, ctx, Phase::Download);
        ok = run_streams(&["-s", "-f", "-o", "NUL", DOWN_BACKUP_URL])?;
        down_server = "Vultr (São Paulo)";
    }
    let down_ok = {
        let mut s = shared.lock().unwrap();
        s.test.down_mbps = if ok { sustained(&s.test.samples) } else { None };
        ok
    };

    // upload: a file of random bytes (so nothing on the way can compress it), sent by each connection
    let file = std::env::temp_dir().join(format!("oo-speedtest-{}.bin", std::process::id()));
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15 ^ Instant::now().elapsed().as_nanos() as u64;
    let mut bytes = vec![0u8; 16 * 1024 * 1024];
    for chunk in bytes.chunks_mut(8) {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        chunk.copy_from_slice(&x.to_le_bytes()[..chunk.len()]);
    }
    std::fs::write(&file, &bytes).map_err(|e| format!("não deu para preparar o upload: {e}"))?;
    drop(bytes);
    set_phase(shared, ctx, Phase::Upload);
    let path = file.display().to_string();
    let sent = run_streams(&["-s", "-f", "-o", "NUL", "-X", "POST", "-H", "Content-Type: application/octet-stream", "-T", &path, UP_URL]);
    let _ = std::fs::remove_file(&file);
    let up_ok = sent?;
    let mut s = shared.lock().unwrap();
    s.test.up_mbps = if up_ok { sustained(&s.test.samples) } else { None };
    s.test.server = Some(if down_server == "Cloudflare" { "Cloudflare".into() } else { format!("{down_server} e Cloudflare") });
    match (down_ok, up_ok) {
        (true, true) => Ok(()),
        (false, false) => Err("os servidores de teste não responderam. Confira a conexão.".into()),
        (true, false) => {
            s.test.note = Some("O upload ficou de fora desta vez: o servidor pediu uma pausa depois de vários testes seguidos. Daqui a alguns minutos ele volta.".into());
            Ok(())
        }
        (false, true) => {
            s.test.note = Some("O download ficou de fora desta vez: os servidores de teste não responderam a tempo.".into());
            Ok(())
        }
    }
}

/// Local time as "HH:MM".
fn clock() -> String {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!("{:02}:{:02}", t.wHour, t.wMinute)
}

/// "48,2" below 100, "122" above (Brazilian decimal comma).
pub fn fmt_mbps(v: f32) -> String {
    if v >= 100.0 { format!("{v:.0}") } else if v >= 10.0 { format!("{v:.1}").replace('.', ",") } else { format!("{v:.2}").replace('.', ",") }
}

/// A round top for a gauge holding `v`: 10, 25, 50, 100, 200, 300, 500, 1000, 2000 Mbps.
pub fn nice_scale(v: f32) -> f32 {
    for s in [10.0, 25.0, 50.0, 100.0, 200.0, 300.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0] {
        if v <= s * 0.98 {
            return s;
        }
    }
    10000.0
}
