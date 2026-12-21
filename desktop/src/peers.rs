// Your other computers: one swper, many machines. A Mac finds the person's own stronger computer
// (BIGRIG, a desktop with a big graphics card) and offers to hand a big task to it; nobody types an
// address, a key or a password. See "Your other computers" in CONTRIBUTING.md.
//
// How the machines find and trust each other, today: the person's own Tailscale. Tailscale has
// already signed both machines in as the same person, over an encrypted network, so it is the
// pairing: a computer answers only machines that Tailscale says belong to its own owner, and only
// on its Tailscale address, never on the open internet or the plain Wi-Fi.
//
// What crosses: only the model's work. The asking computer sends the conversation and gets the
// model's answer back. Files, commands, mail and calendar stay on the computer that owns them;
// the helper never runs a tool.
//
// Three parts, all in the host (the page still talks only to 127.0.0.1):
//   share  : a swper that has a model listens on <its Tailscale IP>:47823 and passes
//            /v1/chat/completions to its own model server, for its owner's other machines.
//   look   : every 30 s, a swper asks each of its owner's online machines "/swper/hello" and
//            keeps the strongest one that is stronger than itself and not busy.
//   relay  : 127.0.0.1:<random>, with its own key, forwards the page's model calls to that one.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

pub const PORT: u16 = 47823;
const MAX_BODY: usize = 64 << 20;   // a long conversation, as JSON

// ---------- Tailscale ----------

/// The Tailscale command-line tool, where its installers put it.
fn cli() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("SWPER_TAILSCALE") { return Some(PathBuf::from(p)); }
    let mut c: Vec<PathBuf> = vec![];
    if cfg!(target_os = "macos") { c.push("/Applications/Tailscale.app/Contents/MacOS/Tailscale".into()); c.push("/opt/homebrew/bin/tailscale".into()); c.push("/usr/local/bin/tailscale".into()); }
    if cfg!(windows) { c.push(r"C:\Program Files\Tailscale\tailscale.exe".into()); }
    if cfg!(target_os = "linux") { c.push("/usr/bin/tailscale".into()); c.push("/usr/sbin/tailscale".into()); }
    c.into_iter().find(|p| p.exists())
}

/// A machine on the person's tailnet.
#[derive(Clone, Debug)]
pub struct Machine { pub name: String, pub ips: Vec<IpAddr>, pub online: bool, pub user: i64, pub dns: String, pub os: String }

#[derive(Clone, Debug, Default)]
pub struct Tailnet { pub me: Option<Machine>, pub peers: Vec<Machine> }

impl Tailnet {
    /// From `tailscale status --json`.
    pub fn parse(v: &Value) -> Tailnet {
        let m = |p: &Value| Machine {
            name: p["HostName"].as_str().unwrap_or("").to_string(),
            ips: p["TailscaleIPs"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()?.parse().ok()).collect()).unwrap_or_default(),
            online: p["Online"].as_bool().unwrap_or(false),
            user: p["UserID"].as_i64().unwrap_or(-1),
            dns: p["DNSName"].as_str().unwrap_or("").trim_end_matches('.').to_ascii_lowercase(),
            os: p["OS"].as_str().unwrap_or("").to_string(),
        };
        let me = v.get("Self").filter(|s| s.is_object()).map(m);
        let peers = v["Peer"].as_object().map(|o| o.values().map(m).collect()).unwrap_or_default();
        Tailnet { me, peers }
    }
    /// The person's own machines, online, other than this one. A machine someone else shared
    /// into the tailnet has another owner and is left out.
    pub fn own_peers(&self) -> Vec<&Machine> {
        let Some(me) = &self.me else { return vec![] };
        self.peers.iter().filter(|p| p.online && p.user == me.user && p.user >= 0).collect()
    }
    /// The owner's own device at this address (a computer, or their phone). A device someone else
    /// shared into the tailnet has another owner: None.
    pub fn own_device(&self, ip: IpAddr) -> Option<&Machine> {
        let me = self.me.as_ref()?;
        self.peers.iter().find(|p| p.user == me.user && p.user >= 0 && p.ips.contains(&ip))
    }
    /// What this machine is called on the tailnet: its MagicDNS names and its addresses (for the
    /// phone remote's Host check, remote.rs).
    pub fn my_names(&self) -> Vec<String> {
        let Some(me) = &self.me else { return vec![] };
        let mut n: Vec<String> = me.ips.iter().map(|i| i.to_string()).collect();
        if !me.dns.is_empty() { n.push(me.dns.clone()); n.push(me.dns.split('.').next().unwrap_or("").to_string()); }
        if !me.name.is_empty() { n.push(me.name.to_ascii_lowercase()); }
        n.retain(|x| !x.is_empty());
        n
    }
    /// The address the owner's phone opens for the remote: the MagicDNS name, else the address.
    pub fn remote_url(&self) -> Option<String> {
        let me = self.me.as_ref()?;
        let host = if !me.dns.is_empty() { me.dns.clone() } else { self.my_v4()?.to_string() };
        Some(format!("http://{host}:{PORT}/remote"))
    }
    pub fn my_v4(&self) -> Option<IpAddr> { self.me.as_ref()?.ips.iter().copied().find(|i| i.is_ipv4()) }
}

fn run_quiet(exe: &PathBuf, args: &[&str], timeout: Duration) -> Option<String> {
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; cmd.creation_flags(0x0800_0000); }
    let mut child = cmd.spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || { let mut s = String::new(); let _ = out.read_to_string(&mut s); s });
    let until = Instant::now() + timeout;
    loop {
        if let Ok(Some(_)) = child.try_wait() { break; }
        if Instant::now() > until { let _ = child.kill(); let _ = child.wait(); return None; }
        std::thread::sleep(Duration::from_millis(30));
    }
    reader.join().ok()
}

static NET: Mutex<Option<(Instant, Tailnet)>> = Mutex::new(None);

/// The tailnet, read at most every 20 s. Empty when Tailscale isn't installed or is off.
pub fn tailnet() -> Tailnet {
    if let Some((t, n)) = NET.lock().unwrap().as_ref() { if t.elapsed() < Duration::from_secs(20) { return n.clone(); } }
    let n = cli().and_then(|c| run_quiet(&c, &["status", "--json"], Duration::from_secs(4)))
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(|v| v["BackendState"].as_str() == Some("Running"))
        .map(|v| Tailnet::parse(&v)).unwrap_or_default();
    *NET.lock().unwrap() = Some((Instant::now(), n.clone()));
    n
}

// ---------- how strong a machine is ----------

/// Billions of weights in a model file name ("Qwen_Qwen3.5-35B-A3B-Q4..." -> 35), 0 if unknown.
pub fn model_size(file: &str) -> f64 {
    let re = regex::Regex::new(r"(?i)-(\d+(?:\.\d+)?)B(?:-|\.|$)").unwrap();
    re.captures(file).and_then(|c| c[1].parse().ok()).unwrap_or(0.0)
}

/// A peer is worth handing to when it runs a bigger model, or the same size at least twice as
/// fast, or with at least twice the context (a big repo fits). Busy (someone is playing a game on
/// it, or it's still setting up) never counts.
pub fn stronger(mine: &Value, theirs: &Value) -> Option<&'static str> {
    if theirs["ready"].as_bool() != Some(true) || theirs["busy"].as_bool() == Some(true) { return None; }
    let (a, b) = (model_size(mine["model"].as_str().unwrap_or("")), model_size(theirs["model"].as_str().unwrap_or("")));
    if b > a + 0.5 { return Some("bigger"); }
    if b + 0.5 < a { return None; }
    let speed = |v: &Value| v["writePerSecond"].as_f64().unwrap_or(0.0);
    if speed(mine) > 0.0 && speed(theirs) >= 2.0 * speed(mine) { return Some("faster"); }
    let ctx = |v: &Value| v["context"].as_u64().unwrap_or(0);
    if ctx(mine) > 0 && ctx(theirs) >= 2 * ctx(mine) { return Some("roomier"); }
    None
}

// ---------- the state the page sees ----------

/// How to reach a helper: its Tailscale address, or a paired computer on the Wi-Fi (wifi.rs).
#[derive(Clone, PartialEq, Debug)]
pub enum Via { Tailscale, Wifi(String) }

#[derive(Clone)]
pub struct Helper { pub name: String, pub addr: SocketAddr, pub hello: Value, pub why: &'static str, pub via: Via }

pub struct Peers {
    pub helper: Mutex<Option<Helper>>,
    relay: Mutex<Option<(u16, String)>>,   // 127.0.0.1 port and key
    pub serving: Mutex<Option<SocketAddr>>,
    /// Calls this machine is answering for another one right now (shown as "helping").
    pub answering: std::sync::atomic::AtomicUsize,
}

static MY_SIZE: Mutex<f64> = Mutex::new(0.0);
pub static PEERS: Peers = Peers { helper: Mutex::new(None), relay: Mutex::new(None), serving: Mutex::new(None), answering: std::sync::atomic::AtomicUsize::new(0) };

fn sharing_file() -> PathBuf { crate::paths::data_dir().join("sharing.json") }
/// "Let my other computers use this one": on unless the person turned it off.
pub fn sharing_on() -> bool {
    std::fs::read(sharing_file()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v["on"].as_bool()).unwrap_or(true)
}
pub fn set_sharing(on: bool) { let _ = crate::paths::write_private(&sharing_file(), &json!({"on": on}).to_string()); }

/// For the page: the helper (with the relay's address and key), what this machine shares, and
/// whether Tailscale is there at all.
pub fn status() -> Value {
    let helper = PEERS.helper.lock().unwrap().clone();
    let relay = PEERS.relay.lock().unwrap().clone();
    let net = tailnet();
    json!({
        "tailscale": net.me.is_some(),
        "helper": match (helper, relay) {
            (Some(h), Some((port, key))) => json!({"name": h.name, "port": port, "key": key, "why": h.why,
                "context": h.hello["context"], "model": h.hello["model"], "via": if h.via == Via::Tailscale { "tailscale" } else { "wifi" }}),
            _ => Value::Null,
        },
        // Stronger-looking computers on the Wi-Fi that aren't paired yet: swper offers to pair once.
        "nearby": if PEERS.helper.lock().unwrap().is_some() { json!([]) } else { json!(crate::wifi::nearby_unpaired(*MY_SIZE.lock().unwrap())) },
        "paired": crate::wifi::paired().len(),
        "sharing": sharing_on(),
        "serving": PEERS.serving.lock().unwrap().is_some(),
        "helping": PEERS.answering.load(std::sync::atomic::Ordering::Relaxed),
        // The phone remote (remote.rs): the page the owner's phone opens, while the listener is up.
        "remote": if PEERS.serving.lock().unwrap().is_some() { json!(net.remote_url()) } else { Value::Null },
    })
}

// ---------- small HTTP, just enough ----------

struct Request { method: String, path: String, headers: Vec<(String, String)>, body: Vec<u8> }
impl Request {
    fn header(&self, name: &str) -> Option<&str> { self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()) }
}

fn read_request<R: Read>(r: &mut BufReader<R>) -> Option<Request> {
    let mut line = String::new();
    r.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next()?.to_string(), parts.next()?.to_string());
    let mut headers = vec![];
    let mut total = 0;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).ok()? == 0 { return None; }
        total += h.len();
        if total > 64 << 10 { return None; }
        let h = h.trim_end();
        if h.is_empty() { break; }
        if let Some((k, v)) = h.split_once(':') { headers.push((k.trim().to_string(), v.trim().to_string())); }
    }
    let len: usize = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.parse().ok()).unwrap_or(0);
    if len > MAX_BODY { return None; }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).ok()?;
    Some(Request { method, path, headers, body })
}

const CORS: &str = "Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: Content-Type, Authorization\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\n";

/// A reply from the phone remote: its own headers, never CORS (remote.rs).
fn reply_remote<W: Write>(s: &mut W, a: &crate::remote::Answer) {
    let _ = write!(s, "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n", a.status, a.ctype, a.body.len(), crate::remote::HEADERS);
    let _ = s.write_all(&a.body);
}

fn reply<W: Write>(s: &mut W, status: &str, ctype: &str, body: &[u8]) {
    let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n{CORS}Connection: close\r\n\r\n", body.len());
    let _ = s.write_all(body);
}

/// Sends the request to addr and copies the answer back to the caller as it arrives (the model
/// streams). With cors, the answer's own CORS headers are replaced by the relay's, for the page.
fn forward<W: Write>(client: &mut W, addr: SocketAddr, req: &Request, bearer: &str, cors: bool) -> bool {
    let Ok(up) = TcpStream::connect_timeout(&addr, Duration::from_secs(4)) else { return false };
    let _ = up.set_read_timeout(Some(Duration::from_secs(600)));
    let _ = up.set_nodelay(true);
    forward_over(client, up, &addr.to_string(), req, bearer, cors)
}

/// The same, over any connection (a TCP socket, or wifi.rs's encrypted channel).
fn forward_over<W: Write, U: Read + Write>(client: &mut W, mut up: U, host: &str, req: &Request, bearer: &str, cors: bool) -> bool {
    let addr = host;
    let ctype = req.header("content-type").unwrap_or("application/json");
    let head = format!("{} {} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nAuthorization: Bearer {bearer}\r\nAccept: {}\r\nConnection: close\r\n\r\n",
        req.method, req.path, req.body.len(), req.header("accept").unwrap_or("*/*"));
    if up.write_all(head.as_bytes()).is_err() || up.write_all(&req.body).is_err() { return false; }
    let mut r = BufReader::new(up);
    let mut out = String::new();
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).unwrap_or(0) == 0 { return false; }
        let blank = h.trim_end().is_empty();
        if blank { if cors { out.push_str(CORS); } out.push_str("\r\n"); break; }
        if cors && h.to_ascii_lowercase().starts_with("access-control-") { continue; }
        out.push_str(&h);
    }
    if client.write_all(out.as_bytes()).is_err() { return true; }
    let mut buf = [0u8; 16 << 10];
    loop {
        match r.read(&mut buf) { Ok(0) | Err(_) => break, Ok(n) => { if client.write_all(&buf[..n]).is_err() { break; } let _ = client.flush(); } }
    }
    true
}

// ---------- share: this machine helps the owner's others ----------

/// What this machine offers, for /swper/hello. Only for the owner's machines.
pub fn hello(app: &AppHandle) -> Value {
    let host = app.state::<crate::Host>();
    let (running, model, context) = { let mut sv = host.server.lock().unwrap(); (sv.running(), sv.model.as_ref().and_then(|m| m.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), sv.context) };
    let quick = *host.quick.lock().unwrap();
    let machine = crate::indexer::Record::load().0;
    json!({
        "swper": env!("CARGO_PKG_VERSION"), "id": crate::wifi::device_id(),
        "name": tailnet().me.map(|m| m.name).unwrap_or_default(),
        "model": model, "context": context,
        "writePerSecond": machine["measured"]["writePerSecond"],
        "ready": running && !quick && sharing_on(),
        "busy": gpu_busy(),
    })
}

/// Someone is using this machine's graphics card hard for something else (a game, a render):
/// then it doesn't offer to help, and the asking machine keeps the work. NVIDIA only; read with
/// nvidia-smi, minus this machine's own answering.
fn gpu_busy() -> bool {
    if PEERS.answering.load(std::sync::atomic::Ordering::Relaxed) > 0 { return false; }
    if cfg!(target_os = "macos") { return false; }
    let exe = PathBuf::from(if cfg!(windows) { "nvidia-smi.exe" } else { "nvidia-smi" });
    run_quiet(&exe, &["--query-gpu=utilization.gpu", "--format=csv,noheader,nounits"], Duration::from_secs(3))
        .and_then(|s| s.lines().filter_map(|l| l.trim().parse::<u32>().ok()).max())
        .is_some_and(|u| u >= 60)
}

fn serve_one(app: &AppHandle, mut s: TcpStream, from: IpAddr) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
    let net = tailnet();
    let Some(device) = net.own_device(from).cloned() else { reply(&mut s, "403 Forbidden", "text/plain", b"not one of this owner's devices"); return };
    let Some(req) = read_request(&mut BufReader::new(&mut s)) else { return };
    // The owner's phone (remote.rs). Only here, over Tailscale: never over the Wi-Fi channel.
    if req.path == "/remote" || req.path.starts_with("/remote/") || req.path.starts_with("/remote?") {
        let from = crate::remote::device_label(&device.os, &device.name);
        let header = |k: &str| req.header(k).map(|v| v.to_string());
        let a = crate::remote::route(&crate::remote::MAILBOX, &req.method, &req.path, &header, &req.body, &net.my_names(), &from);
        let acted = req.method == "POST" && a.status.starts_with("200");
        reply_remote(&mut s, &a);
        if acted { crate::remote::nudge(app); }
        return;
    }
    answer(app, &mut s, req);
}

/// One request from a computer already known to be the owner's (Tailscale) or paired (Wi-Fi).
pub fn serve_request<S: Read + Write>(app: &AppHandle, s: &mut S) {
    let Some(req) = read_request(&mut BufReader::new(&mut *s)) else { return };
    answer(app, s, req);
}

fn answer<S: Read + Write>(app: &AppHandle, s: &mut S, req: Request) {
    let s = &mut *s;
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/swper/hello") => reply(s, "200 OK", "application/json", hello(app).to_string().as_bytes()),
        ("POST", "/v1/chat/completions") | ("GET", "/health") => {
            if !sharing_on() { reply(s, "503 Service Unavailable", "text/plain", b"sharing is off"); return; }
            let (port, key) = { let sv = app.state::<crate::Host>(); let sv = sv.server.lock().unwrap(); (sv.port, sv.key.clone()) };
            use std::sync::atomic::Ordering;
            PEERS.answering.fetch_add(1, Ordering::Relaxed);
            if !forward(s, SocketAddr::from(([127, 0, 0, 1], port)), &req, &key, false) {
                reply(s, "502 Bad Gateway", "text/plain", b"the model server isn't answering");
            }
            PEERS.answering.fetch_sub(1, Ordering::Relaxed);
        }
        _ => reply(s, "404 Not Found", "text/plain", b"no"),
    }
}

/// Listens on this machine's Tailscale address, for the owner's own devices: their other
/// computers (the model's doors, only while sharing is on) and their phone (remote.rs). Comes and
/// goes with Tailscale: checked every 30 s.
pub fn share(app: AppHandle) {
    loop {
        let net = tailnet();
        if let Some(ip) = net.my_v4() {
            if let Ok(l) = TcpListener::bind(SocketAddr::new(ip, PORT)) {
                *PEERS.serving.lock().unwrap() = Some(SocketAddr::new(ip, PORT));
                let _ = l.set_nonblocking(true);
                // Serve until the address goes away or sharing is turned off.
                let mut checked = Instant::now();
                loop {
                    match l.accept() {
                        Ok((s, from)) => { let _ = s.set_nonblocking(false); let a = app.clone(); std::thread::spawn(move || serve_one(&a, s, from.ip())); }
                        Err(_) => std::thread::sleep(Duration::from_millis(50)),
                    }
                    if checked.elapsed() > Duration::from_secs(30) {
                        checked = Instant::now();
                        if tailnet().my_v4() != Some(ip) { break; }
                    }
                }
                *PEERS.serving.lock().unwrap() = None;
            }
        }
        std::thread::sleep(Duration::from_secs(30));
    }
}

// ---------- look: find the helper ----------

fn ask_hello(addr: SocketAddr) -> Option<Value> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(3))).http_status_as_error(false).build().into();
    let mut r = agent.get(&format!("http://{addr}/swper/hello")).call().ok()?;
    if r.status().as_u16() != 200 { return None; }
    serde_json::from_str(&r.body_mut().read_to_string().ok()?).ok()
}

/// Every 30 s: which of the owner's machines is stronger than this one right now. A helper that
/// stops answering, gets busy or turns sharing off is dropped at the next look.
pub fn look(app: AppHandle) {
    loop { look_pass(&app); std::thread::sleep(Duration::from_secs(30)); }
}

/// One look: also right after pairing, so the new helper is offered at once.
pub fn look_pass(app: &AppHandle) {
    let mine = {
        let host = app.state::<crate::Host>();
        let mut sv = host.server.lock().unwrap();
        json!({"model": sv.model.as_ref().and_then(|m| m.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
               "context": sv.context, "running": sv.running(),
               "writePerSecond": crate::indexer::Record::load().0["measured"]["writePerSecond"]})
    };
    *MY_SIZE.lock().unwrap() = model_size(mine["model"].as_str().unwrap_or(""));
    let net = tailnet();
    let mut best: Option<Helper> = None;
    let mut on_tailnet = std::collections::HashSet::new();
    for p in net.own_peers() {
        if matches!(p.os.to_ascii_lowercase().as_str(), "ios" | "android") { continue; }   // a phone is a remote, not a helper
        let Some(ip) = p.ips.iter().copied().find(|i| i.is_ipv4()) else { continue };
        let addr = SocketAddr::new(ip, PORT);
        let Some(h) = ask_hello(addr) else { continue };
        if let Some(id) = h["id"].as_str() { on_tailnet.insert(id.to_string()); }
        let Some(why) = stronger(&mine, &h) else { continue };
        let better = best.as_ref().map_or(true, |b| model_size(h["model"].as_str().unwrap_or("")) > model_size(b.hello["model"].as_str().unwrap_or(""))
            || h["writePerSecond"].as_f64().unwrap_or(0.0) > b.hello["writePerSecond"].as_f64().unwrap_or(0.0));
        if better { best = Some(Helper { name: if p.name.is_empty() { h["name"].as_str().unwrap_or("").to_string() } else { p.name.clone() }, addr, hello: h, why, via: Via::Tailscale }); }
    }
    // Paired computers on the Wi-Fi, when Tailscale doesn't already reach them.
    for s in crate::wifi::seen() {
        if on_tailnet.contains(&s.id) || !crate::wifi::is_paired(&s.id) || best.is_some() { continue; }
        let Some(h) = crate::wifi::hello_from(&s) else { continue };
        let Some(why) = stronger(&mine, &h) else { continue };
        best = Some(Helper { name: s.name.clone(), addr: s.addr, hello: h, why, via: Via::Wifi(s.id.clone()) });
    }
    if best.is_some() { ensure_relay(); }
    *PEERS.helper.lock().unwrap() = best;
}

// ---------- relay: the page's door to the helper ----------

fn ensure_relay() {
    let mut r = PEERS.relay.lock().unwrap();
    if r.is_some() { return; }
    let Ok(l) = TcpListener::bind("127.0.0.1:0") else { return };
    let Ok(port) = l.local_addr().map(|a| a.port()) else { return };
    let key = crate::server::new_key();
    *r = Some((port, key.clone()));
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let key = key.clone();
            std::thread::spawn(move || relay_one(s, &key));
        }
    });
}

fn relay_one(mut s: TcpStream, key: &str) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
    let Ok(clone) = s.try_clone() else { return };
    let mut r = BufReader::new(clone);
    let Some(req) = read_request(&mut r) else { return };
    if req.method == "OPTIONS" { reply(&mut s, "204 No Content", "text/plain", b""); return; }
    if req.header("authorization") != Some(&format!("Bearer {key}")) { reply(&mut s, "401 Unauthorized", "text/plain", b"wrong key"); return; }
    let Some(h) = PEERS.helper.lock().unwrap().clone() else { reply(&mut s, "503 Service Unavailable", "text/plain", b"no helper"); return };
    // Only the model's two doors; the helper has nothing else for us.
    if !matches!((req.method.as_str(), req.path.as_str()), ("POST", "/v1/chat/completions") | ("GET", "/health")) {
        reply(&mut s, "404 Not Found", "text/plain", b"no"); return;
    }
    let sent = match &h.via {
        Via::Tailscale => forward(&mut s, h.addr, &req, "", true),
        Via::Wifi(id) => crate::wifi::open(id, h.addr).is_some_and(|n| forward_over(&mut s, n, "swper", &req, "", true)),
    };
    if !sent {
        reply(&mut s, "502 Bad Gateway", "text/plain", format!("{} isn't answering", h.name).as_bytes());
    }
}

pub fn start(app: &AppHandle) {
    let a = app.clone(); std::thread::spawn(move || share(a));
    let b = app.clone(); std::thread::spawn(move || look(b));
    crate::wifi::start(app);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_owners_own_machines() {
        let v = json!({"BackendState": "Running",
            "Self": {"HostName": "My-Mac", "DNSName": "my-mac.tail1234.ts.net.", "TailscaleIPs": ["100.64.0.10"], "Online": true, "UserID": 7},
            "Peer": {
                "a": {"HostName": "BIGRIG", "TailscaleIPs": ["100.64.0.20", "fd7a:115c:a1e0::1"], "Online": true, "UserID": 7},
                "b": {"HostName": "friends-pc", "TailscaleIPs": ["100.1.2.3"], "Online": true, "UserID": 9},
                "c": {"HostName": "old-box", "TailscaleIPs": ["100.4.5.6"], "Online": false, "UserID": 7},
                "d": {"HostName": "steves-iphone", "OS": "iOS", "TailscaleIPs": ["100.64.0.30"], "Online": true, "UserID": 7},
                "e": {"HostName": "friends-iphone", "OS": "iOS", "TailscaleIPs": ["100.9.9.9"], "Online": true, "UserID": 9}}});
        let n = Tailnet::parse(&v);
        let own: Vec<_> = n.own_peers().iter().map(|p| p.name.clone()).collect();
        let mut own = own; own.sort();
        assert_eq!(own, vec!["BIGRIG", "steves-iphone"]);
        let owns = |ip: &str| n.own_device(ip.parse().unwrap()).is_some();
        assert!(owns("100.64.0.20"));
        assert!(!owns("100.1.2.3"), "a machine someone shared in is not the owner's");
        assert!(!owns("192.168.1.20"), "the plain Wi-Fi is not the tailnet");
        assert!(!owns("100.64.0.10"), "not this machine itself");
        // The owner's phone reaches the remote; a phone someone shared in doesn't.
        let phone = n.own_device("100.64.0.30".parse().unwrap()).unwrap();
        assert_eq!(crate::remote::device_label(&phone.os, &phone.name), "iPhone");
        assert!(!owns("100.9.9.9"), "a phone someone else shared into the tailnet is refused");
        assert_eq!(n.remote_url().as_deref(), Some("http://my-mac.tail1234.ts.net:47823/remote"));
        let names = n.my_names();
        for h in ["my-mac:47823", "my-mac.tail1234.ts.net:47823", "100.64.0.10:47823"] { assert!(crate::remote::host_ok(Some(h), &names), "{h}"); }
        assert_eq!(n.my_v4(), Some("100.64.0.10".parse().unwrap()));
        assert!(Tailnet::parse(&json!({})).own_peers().is_empty());
    }
    #[test]
    fn the_relay_streams_the_answer_and_carries_the_key() {
        // A fake model server: checks the key, answers in two parts like a stream.
        let up = TcpListener::bind("127.0.0.1:0").unwrap();
        let up_addr = up.local_addr().unwrap();
        std::thread::spawn(move || {
            let (s, _) = up.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let req = read_request(&mut r).unwrap();
            let mut s = s;
            assert_eq!(req.header("authorization"), Some("Bearer local-key"));
            assert_eq!(req.body, b"{\"messages\":[]}");
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nAccess-Control-Allow-Origin: http://evil\r\n\r\ndata: one\n\n").unwrap();
            std::thread::sleep(Duration::from_millis(50));
            s.write_all(b"data: [DONE]\n\n").unwrap();
        });
        // The caller side.
        let front = TcpListener::bind("127.0.0.1:0").unwrap();
        let front_addr = front.local_addr().unwrap();
        std::thread::spawn(move || {
            let (s, _) = front.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let req = read_request(&mut r).unwrap();
            let mut s = s;
            assert!(forward(&mut s, up_addr, &req, "local-key", true));
        });
        let mut c = TcpStream::connect(front_addr).unwrap();
        c.write_all(b"POST /v1/chat/completions HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: 15\r\n\r\n{\"messages\":[]}").unwrap();
        let mut out = String::new();
        c.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 200 OK"), "{out}");
        assert!(out.contains("Access-Control-Allow-Origin: *") && !out.contains("evil"), "the relay's own CORS: {out}");
        assert!(out.ends_with("data: one\n\ndata: [DONE]\n\n"), "{out}");
    }
    #[test]
    fn hands_off_only_to_a_stronger_machine() {
        let mac = json!({"model": "Qwen_Qwen3.5-9B-Q6_K.gguf", "context": 131072, "writePerSecond": 30.0});
        let rig = |m: &str, s: f64, c: u64| json!({"model": m, "context": c, "writePerSecond": s, "ready": true, "busy": false});
        assert_eq!(stronger(&mac, &rig("Qwen_Qwen3.5-35B-A3B-IQ4_XS.gguf", 40.0, 65536)), Some("bigger"));
        assert_eq!(stronger(&mac, &rig("Qwen_Qwen3.5-9B-Q8_0.gguf", 110.0, 131072)), Some("faster"));
        assert_eq!(stronger(&mac, &rig("Qwen_Qwen3.5-9B-Q8_0.gguf", 35.0, 131072)), None);
        assert_eq!(stronger(&mac, &rig("Qwen_Qwen3.5-4B-IQ4_XS.gguf", 200.0, 262144)), None);
        let mut busy = rig("Qwen_Qwen3.5-35B-A3B-IQ4_XS.gguf", 40.0, 65536); busy["busy"] = json!(true);
        assert_eq!(stronger(&mac, &busy), None, "someone's playing a game on it");
        let mut setting_up = rig("Qwen_Qwen3.5-35B-A3B-IQ4_XS.gguf", 40.0, 65536); setting_up["ready"] = json!(false);
        assert_eq!(stronger(&mac, &setting_up), None);
        assert_eq!(model_size("Qwen_Qwen3.5-35B-A3B-Q8_0.gguf"), 35.0);
        assert_eq!(model_size("Qwen_Qwen3.5-9B-Q6_K.gguf"), 9.0);
    }
}
