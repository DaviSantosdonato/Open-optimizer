//! Live network numbers for the Rede page, all measured off the UI thread:
//! - how fast data is coming in and going out right now (the network cards' byte counters);
//! - a speed test on demand (ping, then download and upload) against a server the user picks
//!   (Cloudflare, the nearest Ookla server, Vultr, LibreSpeed, Hetzner, OVH);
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

/// How a server is measured.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Cloudflare, with Vultr São Paulo for the download if Cloudflare is busy
    Auto,
    Cloudflare,
    /// the nearest server of Ookla's (Speedtest) network, chosen when the test starts
    Ookla,
    /// a LibreSpeed backend: download from garbage.php, upload to empty.php
    Libre(&'static str),
    /// a public test file: download here, upload to Cloudflare (these servers take no uploads)
    File(&'static str),
}

/// A place the speed test can run against.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Server {
    pub id: &'static str,
    pub name: &'static str,
    pub place: &'static str,
    /// hue of its badge
    pub hue: f32,
    pub kind: Kind,
}

impl Server {
    /// Download and upload both measured on this server (not only the download).
    pub fn full(&self) -> bool {
        !matches!(self.kind, Kind::File(_))
    }
    /// The first letter, for its badge.
    pub fn initial(&self) -> String {
        if self.kind == Kind::Auto { "A".into() } else { self.name.chars().next().unwrap_or('?').to_string() }
    }
}

pub const SERVERS: &[Server] = &[
    Server { id: "auto", name: "Automático", place: "Cloudflare, com reserva em São Paulo", hue: 217.0, kind: Kind::Auto },
    Server { id: "ookla", name: "Ookla (Speedtest)", place: "O servidor mais perto de você", hue: 268.0, kind: Kind::Ookla },
    Server { id: "cloudflare", name: "Cloudflare", place: "A central mais perto de você", hue: 28.0, kind: Kind::Cloudflare },
    Server { id: "vultr-sp", name: "Vultr", place: "São Paulo, Brasil", hue: 222.0, kind: Kind::File("https://sao-br-ping.vultr.com/vultr.com.1000MB.bin") },
    Server { id: "vultr-scl", name: "Vultr", place: "Santiago, Chile", hue: 222.0, kind: Kind::File("https://scl-cl-ping.vultr.com/vultr.com.1000MB.bin") },
    Server { id: "vultr-mia", name: "Vultr", place: "Miami, EUA", hue: 222.0, kind: Kind::File("https://fl-us-ping.vultr.com/vultr.com.1000MB.bin") },
    Server { id: "librespeed-nyc", name: "LibreSpeed", place: "Nova York, EUA", hue: 152.0, kind: Kind::Libre("https://nyc.speedtest.clouvider.net/backend") },
    Server { id: "librespeed-fra", name: "LibreSpeed", place: "Frankfurt, Alemanha", hue: 152.0, kind: Kind::Libre("https://fra.speedtest.clouvider.net/backend") },
    Server { id: "hetzner-ash", name: "Hetzner", place: "Ashburn, EUA", hue: 356.0, kind: Kind::File("https://ash-speed.hetzner.com/1GB.bin") },
    Server { id: "ovh", name: "OVH", place: "Roubaix, França", hue: 236.0, kind: Kind::File("https://proof.ovh.net/files/1Gb.dat") },
];

/// The server saved as `id` (the automatic one when it is empty or unknown).
pub fn server(id: &str) -> Server {
    SERVERS.iter().copied().find(|s| s.id == id).unwrap_or(SERVERS[0])
}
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

    pub fn start_test(&self, server: Server) {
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
                let r = run_test(&shared, &ctx, server);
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
    run_streams_n(args, STREAMS)
}

/// `run_streams` with `n` connections.
fn run_streams_n(args: &[&str], n: usize) -> Result<bool, String> {
    let deadline = Instant::now() + Duration::from_secs(PHASE_SECS);
    if !std::path::Path::new(&curl()).exists() {
        return Err("o curl do Windows não foi encontrado (precisa do Windows 10 1803 ou mais novo)".into());
    }
    let ok = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let handles: Vec<_> = (0..n)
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

/// Round trip to `host:port`, in ms: the time to open a connection (best of three). Measures what
/// ping measures, also on servers that don't answer ping.
fn tcp_ping(host: &str, port: u16) -> Option<f32> {
    use std::net::{TcpStream, ToSocketAddrs};
    let addr = (host, port).to_socket_addrs().ok()?.next()?;
    (0..3)
        .filter_map(|_| {
            let t = Instant::now();
            TcpStream::connect_timeout(&addr, Duration::from_millis(1500)).ok()?;
            Some(t.elapsed().as_secs_f32() * 1000.0)
        })
        .fold(None, |a: Option<f32>, b| Some(a.map_or(b, |a| a.min(b))))
}

fn host_of(url: &str) -> (String, u16) {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let hostport = rest.split('/').next().unwrap_or(rest);
    match hostport.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse().unwrap_or(443)),
        None => (hostport.to_string(), 443),
    }
}

/// The nearest Ookla servers (their public list, nearest first), and the one that answers fastest
/// among the first five: (host:port, "Sponsor, City", ping).
fn ookla_pick() -> Result<(String, String, Option<f32>), String> {
    let out = Command::new(curl())
        .args(["-s", "-f", "--max-time", "8", "https://www.speedtest.net/api/js/servers?engine=js&limit=8&https_functional=true"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|_| "o curl do Windows não foi encontrado (precisa do Windows 10 1803 ou mais novo)".to_string())?;
    let list: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| "a lista de servidores da Ookla não respondeu".to_string())?;
    let mut best: Option<(String, String, Option<f32>)> = None;
    for sv in list.as_array().map(|a| a.as_slice()).unwrap_or(&[]).iter().take(5) {
        let Some(host) = sv["host"].as_str() else { continue };
        let (h, port) = host_of(&format!("https://{host}"));
        let ping = tcp_ping(&h, port);
        let label = format!("{}, {}", sv["sponsor"].as_str().unwrap_or("?"), sv["name"].as_str().unwrap_or("?"));
        let better = match &best {
            None => true,
            Some((_, _, b)) => ping.is_some() && (b.is_none() || ping < *b),
        };
        if better {
            best = Some((host.to_string(), label, ping));
        }
    }
    best.ok_or_else(|| "a lista de servidores da Ookla veio vazia".into())
}

/// Where each part of the test goes.
struct Plan {
    down: String,
    /// tried when `down` refuses (the automatic choice only)
    down_backup: Option<String>,
    up: String,
    /// bytes per upload request (some servers refuse big ones)
    up_size: usize,
    ping: Option<f32>,
    /// the result line: "com …"
    label: String,
}

fn plan(server: Server) -> Result<Plan, String> {
    let cf_ping = || {
        let (h, p) = host_of(DOWN_URL);
        tcp_ping(&h, p)
    };
    Ok(match server.kind {
        Kind::Auto => Plan { down: DOWN_URL.into(), down_backup: Some(DOWN_BACKUP_URL.into()), up: UP_URL.into(), up_size: 16 << 20, ping: cf_ping(), label: "com os servidores da Cloudflare".into() },
        Kind::Cloudflare => Plan { down: DOWN_URL.into(), down_backup: None, up: UP_URL.into(), up_size: 16 << 20, ping: cf_ping(), label: "com os servidores da Cloudflare".into() },
        Kind::Ookla => {
            let (host, who, ping) = ookla_pick()?;
            Plan {
                down: format!("https://{host}/download?size=25000000"),
                down_backup: None,
                up: format!("https://{host}/upload"),
                up_size: 16 << 20,
                ping,
                label: format!("com a Ookla, no servidor {who}"),
            }
        }
        Kind::Libre(base) => {
            let (h, p) = host_of(base);
            Plan {
                down: format!("{base}/garbage.php?ckSize=100"),
                down_backup: None,
                up: format!("{base}/empty.php"),
                // LibreSpeed's servers refuse uploads over a few MB (HTTP 413)
                up_size: 4_000_000,
                ping: tcp_ping(&h, p),
                label: format!("com a LibreSpeed, em {}", server.place),
            }
        }
        Kind::File(url) => {
            let (h, p) = host_of(url);
            Plan {
                down: url.into(),
                down_backup: None,
                up: UP_URL.into(),
                up_size: 16 << 20,
                ping: tcp_ping(&h, p),
                label: format!("com a {} ({}) no download e a Cloudflare no upload", server.name, server.place),
            }
        }
    })
}

fn run_test(shared: &Arc<Mutex<Shared>>, ctx: &egui::Context, server: Server) -> Result<(), String> {
    // where to measure (for Ookla: the nearest of its servers) and the ping to it
    let mut plan = plan(server)?;
    {
        let mut s = shared.lock().unwrap();
        s.test.ping_ms = plan.ping;
        s.test.server = Some(plan.label.clone());
    }

    // download
    set_phase(shared, ctx, Phase::Download);
    // -f: an HTTP error (the server refusing, e.g. too many tests in a row) is a failure, not a
    // "download" of a few bytes that would show up as a very slow line
    let mut ok = run_streams(&["-s", "-f", "-o", "NUL", &plan.down])?;
    if !ok {
        if let Some(backup) = plan.down_backup.take() {
            // Cloudflare refused (it limits how much one connection downloads in a short time):
            // measure again on the backup server, from the start of the phase
            set_phase(shared, ctx, Phase::Download);
            ok = run_streams(&["-s", "-f", "-o", "NUL", &backup])?;
            if ok {
                plan.label = "com a Vultr (São Paulo) no download e a Cloudflare no upload".into();
                shared.lock().unwrap().test.server = Some(plan.label.clone());
            }
        }
    }
    let down_ok = {
        let mut s = shared.lock().unwrap();
        s.test.down_mbps = if ok { sustained(&s.test.samples) } else { None };
        ok
    };

    // upload: a file of random bytes (so nothing on the way can compress it), sent by each connection
    let file = std::env::temp_dir().join(format!("oo-speedtest-{}.bin", std::process::id()));
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15 ^ Instant::now().elapsed().as_nanos() as u64;
    let mut bytes = vec![0u8; plan.up_size];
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
    // small pieces (LibreSpeed) spend more of their time starting up: more of them side by side
    let n = if plan.up_size < (8 << 20) { STREAMS * 2 } else { STREAMS };
    let sent = run_streams_n(&["-s", "-f", "-o", "NUL", "-X", "POST", "-H", "Content-Type: application/octet-stream", "-T", &path, &plan.up], n);
    let _ = std::fs::remove_file(&file);
    let up_ok = sent?;
    let mut s = shared.lock().unwrap();
    s.test.up_mbps = if up_ok { sustained(&s.test.samples) } else { None };
    let other = if server.kind == Kind::Auto { "" } else { " Tente outro servidor ou o Automático." };
    match (down_ok, up_ok) {
        (true, true) => Ok(()),
        (false, false) => Err(format!("o servidor de teste não respondeu. Confira a conexão.{other}")),
        (true, false) => {
            s.test.note = Some(format!("O upload ficou de fora desta vez: o servidor recusou o envio (às vezes ele pede uma pausa depois de vários testes seguidos).{other}"));
            Ok(())
        }
        (false, true) => {
            s.test.note = Some(format!("O download ficou de fora desta vez: o servidor recusou ou não respondeu a tempo (alguns pedem uma pausa depois de vários testes seguidos).{other}"));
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
