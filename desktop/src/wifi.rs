// Your other computers on the same Wi-Fi, without Tailscale (peers.rs has the Tailscale way).
//
// Finding: each swper announces itself over mDNS as `_swper._tcp` (like printers and AirPlay do)
// with a few plain facts: a random device id, the computer's name, whether it has a graphics card
// worth handing work to, and whether it's busy. No model names, no addresses typed by anyone.
//
// Pairing, once: the person says yes on the Mac; the helper shows a 6-digit code on its screen; the
// person types it on the Mac. SPAKE2 (a password-authenticated key exchange) turns the code into a
// shared key: someone listening on the Wi-Fi can't guess the code from what they saw, and a wrong
// guess costs them a whole new pairing, which the helper's owner would see. Both sides confirm the
// key, then keep a 32-byte pair secret in the system keychain.
//
// Every later connection: a Noise handshake (Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s) keyed with the
// pair secret, so each side proves it holds the secret, each session gets fresh keys, and all
// traffic on the Wi-Fi is encrypted. Inside it, the same two model doors as over Tailscale.
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

pub const PORT: u16 = 47824;
const SERVICE: &str = "_swper._tcp.local.";
const NOISE: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";
const MAX_FRAME: usize = 65535;
const CODE_LIFETIME: Duration = Duration::from_secs(120);

// ---------- who this computer is ----------

/// A random id for this computer, made once. Not tied to the hardware.
pub fn device_id() -> String {
    static ID: Mutex<Option<String>> = Mutex::new(None);
    let mut g = ID.lock().unwrap();
    if let Some(id) = g.as_ref() { return id.clone(); }
    let path = crate::paths::data_dir().join("device-id");
    let id = std::fs::read_to_string(&path).ok().map(|s| s.trim().to_string()).filter(|s| s.len() == 32)
        .unwrap_or_else(|| { let id = crate::server::new_key()[..32].to_string(); let _ = crate::paths::write_private(&path, &id); id });
    *g = Some(id.clone());
    id
}

/// The name people know this computer by: "Sam's MacBook Air", "BIGRIG".
pub fn computer_name() -> String {
    #[cfg(target_os = "macos")]
    if let Ok(o) = std::process::Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output() {
        let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if !s.is_empty() { return s; }
    }
    if let Ok(n) = std::env::var("COMPUTERNAME") { return n; }
    std::fs::read_to_string("/etc/hostname").map(|s| s.trim().to_string()).ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "Another computer".into())
}

/// Plain Wi-Fi only: home and office address ranges, never the internet.
pub fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_link_local(),
        IpAddr::V6(v) => (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80,
    }
}

// ---------- paired computers ----------
// The secret lives in the keychain (Keychain, Credential Manager, Secret Service); a list of ids
// and names lives in swper's data folder so swper knows whom it has paired with.

fn list_path() -> std::path::PathBuf { crate::paths::data_dir().join("paired.json") }
fn testing() -> bool { std::env::var_os("SWPER_TEST_DATA_DIR").is_some() }

pub fn paired() -> HashMap<String, String> {
    std::fs::read(list_path()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), v["name"].as_str().unwrap_or("").to_string())).collect()))
        .unwrap_or_default()
}

fn save_pair(id: &str, name: &str, secret: &[u8; 32]) -> Result<(), String> {
    static SAVING: Mutex<()> = Mutex::new(());
    let _one_at_a_time = SAVING.lock().unwrap();
    let hex: String = secret.iter().map(|b| format!("{b:02x}")).collect();
    let mut all: Value = std::fs::read(list_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({}));
    if testing() { all[id] = json!({"name": name, "secret": hex}); }
    else {
        keyring::Entry::new("org.swper.peers", id).and_then(|e| e.set_password(&hex)).map_err(|e| e.to_string())?;
        all[id] = json!({"name": name});
    }
    crate::paths::write_private(&list_path(), &all.to_string()).map_err(|e| e.to_string())
}

fn secret_for(id: &str) -> Option<[u8; 32]> {
    let hex = if testing() {
        let all: Value = serde_json::from_slice(&std::fs::read(list_path()).ok()?).ok()?;
        all[id]["secret"].as_str()?.to_string()
    } else {
        if !paired().contains_key(id) { return None; }
        keyring::Entry::new("org.swper.peers", id).ok()?.get_password().ok()?
    };
    let bytes: Vec<u8> = (0..hex.len()).step_by(2).filter_map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()).collect();
    bytes.try_into().ok()
}

/// Forgets every paired computer on this one.
pub fn forget_all() {
    for id in paired().keys() { if !testing() { if let Ok(e) = keyring::Entry::new("org.swper.peers", id) { let _ = e.delete_credential(); } } }
    let _ = std::fs::remove_file(list_path());
}

// ---------- framing and the encrypted channel ----------

fn send_frame(s: &mut impl Write, b: &[u8]) -> std::io::Result<()> {
    if b.len() > MAX_FRAME { return Err(std::io::Error::other("frame too big")); }
    s.write_all(&(b.len() as u16).to_be_bytes())?;
    s.write_all(b)?;
    s.flush()
}
fn read_frame(s: &mut impl Read) -> std::io::Result<Vec<u8>> {
    let mut n = [0u8; 2];
    s.read_exact(&mut n)?;
    let mut b = vec![0u8; u16::from_be_bytes(n) as usize];
    s.read_exact(&mut b)?;
    Ok(b)
}

/// An encrypted, authenticated byte stream over TCP. An empty frame marks the end of a reply.
pub struct Noise { tcp: TcpStream, t: snow::TransportState, buf: Vec<u8>, pos: usize, done: bool }

impl Noise {
    /// The asking side: proves it holds the pair secret for (its id, the helper).
    pub fn connect(addr: SocketAddr, secret: &[u8; 32]) -> std::io::Result<Noise> {
        let mut tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(4))?;
        tcp.set_read_timeout(Some(Duration::from_secs(600)))?;
        tcp.set_nodelay(true)?;
        tcp.write_all(b"S")?;
        send_frame(&mut tcp, device_id().as_bytes())?;
        let mut hs = snow::Builder::new(NOISE.parse().unwrap()).psk(0, secret).build_initiator().map_err(std::io::Error::other)?;
        let mut m = vec![0u8; 1024];
        let n = hs.write_message(&[], &mut m).map_err(std::io::Error::other)?;
        send_frame(&mut tcp, &m[..n])?;
        let r = read_frame(&mut tcp)?;
        hs.read_message(&r, &mut m).map_err(|_| std::io::Error::other("the other computer doesn't know this one any more"))?;
        Ok(Noise { tcp, t: hs.into_transport_mode().map_err(std::io::Error::other)?, buf: vec![], pos: 0, done: false })
    }
    /// The helping side, after reading the caller's id: fails unless the caller holds the secret.
    fn accept(mut tcp: TcpStream, secret: &[u8; 32]) -> std::io::Result<Noise> {
        let mut hs = snow::Builder::new(NOISE.parse().unwrap()).psk(0, secret).build_responder().map_err(std::io::Error::other)?;
        let mut m = vec![0u8; 1024];
        let r = read_frame(&mut tcp)?;
        hs.read_message(&r, &mut m).map_err(std::io::Error::other)?;
        let n = hs.write_message(&[], &mut m).map_err(std::io::Error::other)?;
        send_frame(&mut tcp, &m[..n])?;
        tcp.set_read_timeout(Some(Duration::from_secs(600)))?;
        tcp.set_nodelay(true)?;
        Ok(Noise { tcp, t: hs.into_transport_mode().map_err(std::io::Error::other)?, buf: vec![], pos: 0, done: false })
    }
    /// Ends the reply: the reader sees end of stream.
    pub fn finish(&mut self) { let mut c = [0u8; 64]; if let Ok(n) = self.t.write_message(&[], &mut c) { let _ = send_frame(&mut self.tcp, &c[..n]); } }
}

impl Read for Noise {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.pos >= self.buf.len() {
            if self.done { return Ok(0); }
            let c = match read_frame(&mut self.tcp) { Ok(c) => c, Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => { self.done = true; return Ok(0); } Err(e) => return Err(e) };
            let mut p = vec![0u8; c.len()];
            let n = self.t.read_message(&c, &mut p).map_err(|_| std::io::Error::other("a message on the Wi-Fi was tampered with"))?;
            if n == 0 { self.done = true; return Ok(0); }
            p.truncate(n); self.buf = p; self.pos = 0;
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}
impl Write for Noise {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if b.is_empty() { return Ok(0); }
        let take = b.len().min(MAX_FRAME - 16);
        let mut c = vec![0u8; take + 16];
        let n = self.t.write_message(&b[..take], &mut c).map_err(std::io::Error::other)?;
        send_frame(&mut self.tcp, &c[..n])?;
        Ok(take)
    }
    fn flush(&mut self) -> std::io::Result<()> { self.tcp.flush() }
}

// ---------- pairing ----------

fn kdf(k: &[u8], info: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    hkdf::Hkdf::<sha2::Sha256>::new(Some(b"swper pairing v1"), k).expand(info, &mut out).expect("32 bytes");
    out
}
fn spake(code: &str, a: &str, b: &str, first: bool) -> (spake2::Spake2<spake2::Ed25519Group>, Vec<u8>) {
    use spake2::{Ed25519Group, Identity, Password, Spake2};
    let (pw, ia, ib) = (Password::new(code.as_bytes()), Identity::new(a.as_bytes()), Identity::new(b.as_bytes()));
    if first { Spake2::<Ed25519Group>::start_a(&pw, &ia, &ib) } else { Spake2::<Ed25519Group>::start_b(&pw, &ia, &ib) }
}

/// The pairing in progress on the asking side, between "Connect" and the typed code.
struct Pending { tcp: TcpStream, id: String, name: String, msg_b: Vec<u8> }
static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

/// The asking side, step 1: ask the helper to show a code. Returns its name.
pub fn pair_start(id: &str) -> Result<String, String> {
    let seen = SEEN.lock().unwrap().as_ref().and_then(|m| m.get(id)).cloned().ok_or("That computer isn't on the Wi-Fi any more.")?;
    let mut tcp = TcpStream::connect_timeout(&seen.addr, Duration::from_secs(4)).map_err(|_| format!("Couldn't reach {}.", seen.name))?;
    tcp.set_read_timeout(Some(CODE_LIFETIME + Duration::from_secs(10))).ok();
    tcp.write_all(b"P").map_err(|e| e.to_string())?;
    send_frame(&mut tcp, json!({"id": device_id(), "name": computer_name()}).to_string().as_bytes()).map_err(|e| e.to_string())?;
    let r: Value = read_frame(&mut tcp).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    if r["ok"].as_bool() != Some(true) {
        return Err(r["why"].as_str().map(String::from).unwrap_or_else(|| format!("{} isn't taking new computers right now.", seen.name)));
    }
    // The computer that answered must be the one swper saw on the Wi-Fi.
    if r["id"].as_str() != Some(id) { return Err(format!("Couldn't reach {}.", seen.name)); }
    let msg_b = read_frame(&mut tcp).map_err(|_| format!("{} stopped answering.", seen.name))?;
    let name = r["name"].as_str().unwrap_or(&seen.name).to_string();
    *PENDING.lock().unwrap() = Some(Pending { tcp, id: id.to_string(), name: name.clone(), msg_b });
    Ok(name)
}

/// The asking side, step 2: the code the person typed. Ok(name) when both sides agree.
pub fn pair_finish(code: &str) -> Result<String, String> {
    let Some(mut p) = PENDING.lock().unwrap().take() else { return Err("Start again: the pairing timed out.".into()) };
    let code: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
    if code.len() != 6 { return Err("Not paired.".into()); }   // "Keep it here": just hang up
    let (s, msg_a) = spake(&code, &device_id(), &p.id, true);
    send_frame(&mut p.tcp, &msg_a).map_err(|_| format!("{} stopped answering.", p.name))?;
    let k = s.finish(&p.msg_b).map_err(|_| "That didn't work. Try again.".to_string())?;
    send_frame(&mut p.tcp, &kdf(&k, b"confirm a")).map_err(|e| e.to_string())?;
    let theirs = read_frame(&mut p.tcp).unwrap_or_default();
    if theirs != kdf(&k, b"confirm b") { return Err(format!("That code didn't match the one on {}.", p.name)); }
    save_pair(&p.id, &p.name, &kdf(&k, b"pair secret"))?;
    Ok(p.name)
}

/// The helping side: what the page shows, and the person's "Don't allow".
static DECLINED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn decline() { DECLINED.store(true, std::sync::atomic::Ordering::Relaxed); }
/// Wrong codes in the last hour: after 5, no new pairings for an hour.
static MISSES: Mutex<Vec<Instant>> = Mutex::new(vec![]);
static PAIRING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn tell_page(app: &AppHandle, f: &str, v: Value) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.eval(&format!("window.{f} && window.{f}({v})"));
        if f == "swperPairCode" { let _ = w.show(); let _ = w.unminimize(); let _ = w.set_focus(); }
    }
}

fn six_digits() -> String {
    let mut b = [0u8; 4];
    getrandom::getrandom(&mut b).expect("random");
    format!("{:06}", u32::from_le_bytes(b) % 1_000_000)
}

fn serve_pairing(tell: impl Fn(&str, Value), mut tcp: TcpStream) {
    use std::sync::atomic::Ordering;
    let refuse = |tcp: &mut TcpStream, why: &str| { let _ = send_frame(tcp, json!({"ok": false, "why": why}).to_string().as_bytes()); };
    let Ok(hello) = read_frame(&mut tcp) else { return };
    let v: Value = serde_json::from_slice(&hello).unwrap_or(Value::Null);
    let (their_id, their_name) = (v["id"].as_str().unwrap_or("").to_string(), v["name"].as_str().unwrap_or("Another computer").chars().take(60).collect::<String>());
    if their_id.len() != 32 { return; }
    if !crate::peers::sharing_on() { return refuse(&mut tcp, "That computer has sharing turned off."); }
    { let mut m = MISSES.lock().unwrap(); m.retain(|t| t.elapsed() < Duration::from_secs(3600)); if m.len() >= 5 { return refuse(&mut tcp, "Too many wrong codes. Try again in an hour."); } }
    if PAIRING.swap(true, Ordering::SeqCst) { return refuse(&mut tcp, "That computer is pairing with another one. Try again in a minute."); }
    DECLINED.store(false, Ordering::Relaxed);
    let code = six_digits();
    let (s, msg_b) = spake(&code, &their_id, &device_id(), false);
    let ok = (|| -> Result<bool, ()> {
        send_frame(&mut tcp, json!({"ok": true, "id": device_id(), "name": computer_name()}).to_string().as_bytes()).map_err(|_| ())?;
        send_frame(&mut tcp, &msg_b).map_err(|_| ())?;
        tell("swperPairCode", json!({"name": their_name, "code": code}));
        // Wait for their code, or the person saying no, or two minutes.
        tcp.set_read_timeout(Some(Duration::from_millis(500))).map_err(|_| ())?;
        let until = Instant::now() + CODE_LIFETIME;
        let msg_a = loop {
            if DECLINED.load(Ordering::Relaxed) || Instant::now() > until { return Ok(false); }
            match read_frame(&mut tcp) { Ok(m) => break m, Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue, Err(_) => return Err(()) }
        };
        tcp.set_read_timeout(Some(Duration::from_secs(10))).map_err(|_| ())?;
        let k = s.finish(&msg_a).map_err(|_| ())?;
        let confirm = read_frame(&mut tcp).map_err(|_| ())?;
        if confirm != kdf(&k, b"confirm a") { MISSES.lock().unwrap().push(Instant::now()); return Ok(false); }
        send_frame(&mut tcp, &kdf(&k, b"confirm b")).map_err(|_| ())?;
        save_pair(&their_id, &their_name, &kdf(&k, b"pair secret")).map_err(|_| ())?;
        Ok(true)
    })().unwrap_or(false);
    PAIRING.store(false, Ordering::SeqCst);
    tell("swperPairDone", json!({"name": their_name, "ok": ok}));
}

fn serve_session(app: &AppHandle, mut tcp: TcpStream) {
    let Ok(id) = read_frame(&mut tcp) else { return };
    let Some(secret) = secret_for(&String::from_utf8_lossy(&id)) else { return };   // not paired: say nothing
    if !crate::peers::sharing_on() { return; }
    let Ok(mut n) = Noise::accept(tcp, &secret) else { return };
    crate::peers::serve_request(app, &mut n);
    n.finish();
}

/// Listens on the Wi-Fi for paired computers (and pairing requests), while sharing is on.
fn listen(app: AppHandle) {
    let Ok(l) = TcpListener::bind(("0.0.0.0", PORT)) else { return };
    for s in l.incoming().flatten() {
        let Ok(from) = s.peer_addr() else { continue };
        if !private(from.ip()) { continue; }
        let a = app.clone();
        std::thread::spawn(move || {
            let mut s = s;
            let _ = s.set_read_timeout(Some(Duration::from_secs(15)));
            let mut op = [0u8; 1];
            if s.read_exact(&mut op).is_err() { return; }
            match op[0] { b'P' => serve_pairing(|f, v| tell_page(&a, f, v), s), b'S' => serve_session(&a, s), _ => {} }
        });
    }
}

// ---------- finding each other ----------

#[derive(Clone, Debug)]
pub struct Seen { pub id: String, pub name: String, pub addr: SocketAddr, pub txt: HashMap<String, String> }
static SEEN: Mutex<Option<HashMap<String, Seen>>> = Mutex::new(None);

pub fn seen() -> Vec<Seen> { SEEN.lock().unwrap().as_ref().map(|m| m.values().cloned().collect()).unwrap_or_default() }

/// What this computer announces. tier "compute" when it has a model worth handing work to.
fn txt(app: &AppHandle) -> Vec<(String, String)> {
    let h = crate::peers::hello(app);
    let size = crate::peers::model_size(h["model"].as_str().unwrap_or(""));
    let vram = { let host = app.state::<crate::Host>(); let sv = host.server.lock().unwrap(); sv.hardware.vram_gb };
    vec![("id".into(), device_id()), ("name".into(), computer_name()),
         ("tier".into(), if vram >= 12 || size > 9.5 { "compute" } else { "edge" }.into()),
         ("vram_gb".into(), vram.to_string()), ("size".into(), format!("{size}")),
         ("status".into(), if h["busy"].as_bool() == Some(true) || h["ready"].as_bool() != Some(true) { "busy" } else { "idle" }.into()),
         ("v".into(), "1".into())]
}

fn mdns(app: AppHandle) {
    let Ok(d) = mdns_sd::ServiceDaemon::new() else { return };
    // Announce, and again when something changes (busy, ready, sharing).
    let d2 = d.clone(); let a2 = app.clone();
    std::thread::spawn(move || {
        let host = format!("swper-{}.local.", &device_id()[..12]);
        let mut last: Option<Vec<(String, String)>> = None;
        loop {
            let on = crate::peers::sharing_on();
            let t = txt(&a2);
            let fullname = format!("{}.{SERVICE}", device_id());
            if !on { if last.take().is_some() { let _ = d2.unregister(&fullname); } }
            else if last.as_ref() != Some(&t) {
                if let Ok(info) = mdns_sd::ServiceInfo::new(SERVICE, &device_id(), &host, (), PORT, t.clone().into_iter().collect::<HashMap<_, _>>()) {
                    if d2.register(info.enable_addr_auto()).is_ok() { last = Some(t); }
                }
            }
            std::thread::sleep(Duration::from_secs(30));
        }
    });
    let Ok(rx) = d.browse(SERVICE) else { return };
    let mut names: HashMap<String, String> = HashMap::new();   // mDNS fullname -> device id
    while let Ok(ev) = rx.recv() {
        match ev {
            mdns_sd::ServiceEvent::ServiceResolved(info) => {
                let txt: HashMap<String, String> = info.get_properties().iter().map(|p| (p.key().to_string(), p.val_str().to_string())).collect();
                let Some(id) = txt.get("id").cloned() else { continue };
                if id == device_id() { continue; }
                let Some(ip) = info.get_addresses().iter().map(|a| a.to_ip_addr()).filter(|i| private(*i)).min_by_key(|i| !i.is_ipv4()) else { continue };
                names.insert(info.get_fullname().to_string(), id.clone());
                let s = Seen { id: id.clone(), name: txt.get("name").cloned().unwrap_or_default(), addr: SocketAddr::new(ip, info.get_port()), txt };
                SEEN.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, s);
            }
            mdns_sd::ServiceEvent::ServiceRemoved(_, fullname) => {
                if let Some(id) = names.remove(&fullname) { if let Some(m) = SEEN.lock().unwrap().as_mut() { m.remove(&id); } }
            }
            _ => {}
        }
    }
}

/// Asks a paired computer what it offers, over the encrypted channel.
pub fn hello_from(s: &Seen) -> Option<Value> {
    let secret = secret_for(&s.id)?;
    let mut n = Noise::connect(s.addr, &secret).ok()?;
    n.write_all(b"GET /swper/hello HTTP/1.1\r\nHost: swper\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").ok()?;
    let mut out = String::new();
    n.read_to_string(&mut out).ok()?;
    let body = out.split_once("\r\n\r\n")?.1;
    serde_json::from_str(body).ok()
}

/// An encrypted channel to a paired computer, for the relay.
pub fn open(id: &str, addr: SocketAddr) -> Option<Noise> { Noise::connect(addr, &secret_for(id)?).ok() }

pub fn is_paired(id: &str) -> bool { paired().contains_key(id) }

/// Computers on the Wi-Fi that look worth pairing with (tier compute, idle), not yet paired.
pub fn nearby_unpaired(my_size: f64) -> Vec<Value> {
    seen().into_iter().filter(|s| !is_paired(&s.id) && s.txt.get("status").map(String::as_str) == Some("idle")
        && (s.txt.get("tier").map(String::as_str) == Some("compute") || s.txt.get("size").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) > my_size + 0.5))
        .map(|s| json!({"id": s.id, "name": s.name})).collect()
}

pub fn start(app: &AppHandle) {
    let a = app.clone(); std::thread::spawn(move || listen(a));
    let b = app.clone(); std::thread::spawn(move || mdns(b));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_home_and_office_addresses() {
        for ok in ["192.168.1.20", "10.0.0.5", "172.16.3.4", "169.254.1.1", "fe80::1", "fd00::5"] { assert!(private(ok.parse().unwrap()), "{ok}"); }
        for no in ["8.8.8.8", "100.64.0.20", "2001:db8::1", "172.32.0.1"] { assert!(!private(no.parse().unwrap()), "{no}"); }
    }

    /// SPAKE2 with the same code gives both sides the same key; a wrong code gives different keys,
    /// so the confirmation fails.
    #[test]
    fn the_code_makes_the_key() {
        let (a_id, b_id) = ("a".repeat(32), "b".repeat(32));
        let (sa, ma) = spake("482913", &a_id, &b_id, true);
        let (sb, mb) = spake("482913", &a_id, &b_id, false);
        let (ka, kb) = (sa.finish(&mb).unwrap(), sb.finish(&ma).unwrap());
        assert_eq!(kdf(&ka, b"confirm a"), kdf(&kb, b"confirm a"));
        let (sa, ma) = spake("000000", &a_id, &b_id, true);
        let (sb, mb) = spake("482913", &a_id, &b_id, false);
        let (ka, kb) = (sa.finish(&mb).unwrap(), sb.finish(&ma).unwrap());
        assert_ne!(kdf(&ka, b"confirm a"), kdf(&kb, b"confirm a"), "a wrong code never confirms");
    }

    /// The encrypted channel: the right secret carries a streamed reply; the wrong one gets nothing.
    #[test]
    fn noise_carries_a_reply_and_refuses_strangers() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let secret = [7u8; 32];
        std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut s, _) = l.accept().unwrap();
                let mut op = [0u8; 1]; s.read_exact(&mut op).unwrap();
                let _id = read_frame(&mut s).unwrap();
                let Ok(mut n) = Noise::accept(s, &secret) else { continue };
                let mut req = [0u8; 5]; n.read_exact(&mut req).unwrap();
                assert_eq!(&req, b"hello");
                n.write_all(&vec![b'x'; 200_000]).unwrap();   // bigger than one frame
                n.finish();
            }
        });
        let mut c = Noise::connect(addr, &secret).unwrap();
        c.write_all(b"hello").unwrap();
        let mut got = vec![]; c.read_to_end(&mut got).unwrap();
        assert_eq!(got.len(), 200_000);
        assert!(Noise::connect(addr, &[8u8; 32]).is_err(), "a computer without the secret is refused");
    }

    /// The whole pairing over a real socket, as two computers would do it (here one process plays
    /// both): the right code pairs both sides; a wrong code pairs neither and counts as a miss.
    #[test]
    fn pairing_end_to_end_then_forget() {
        let dir = std::env::temp_dir().join(format!("swper-wifi-test-{}", std::process::id()));
        std::env::set_var("SWPER_TEST_DATA_DIR", &dir);
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<(String, Value)>();
        std::thread::spawn(move || for s in l.incoming().flatten() {
            let tx = tx.clone();
            std::thread::spawn(move || { let mut s = s; let mut op = [0u8; 1]; s.read_exact(&mut op).unwrap();
                serve_pairing(move |f, v| { tx.send((f.to_string(), v)).unwrap(); }, s); });
        });
        let helper = device_id();   // one process plays both computers
        SEEN.lock().unwrap().get_or_insert_with(HashMap::new).insert(helper.clone(), Seen { id: helper.clone(), name: "BIGRIG".into(), addr, txt: HashMap::new() });
        // Right code.
        assert!(pair_start(&helper).is_ok());
        let (f, v) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(f, "swperPairCode");
        let code = v["code"].as_str().unwrap().to_string();
        assert_eq!(code.len(), 6);
        let r = pair_finish(&format!("{} {}", &code[..3], &code[3..])); assert!(r.is_ok(), "{r:?}");
        let (f, v) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!((f.as_str(), v["ok"].as_bool()), ("swperPairDone", Some(true)));
        assert!(secret_for(&helper).is_some(), "the pair secret is kept");
        // Wrong code: refused on both sides.
        forget_all();
        assert!(pair_start(&helper).is_ok());
        let (_, v) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let wrong = if v["code"].as_str() == Some("000000") { "111111" } else { "000000" };
        assert!(pair_finish(wrong).is_err());
        let (_, v) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(v["ok"].as_bool(), Some(false));
        assert!(secret_for(&helper).is_none());
        assert_eq!(MISSES.lock().unwrap().len(), 1);
        // Remembered, then forgotten.
        save_pair(&helper, "BIGRIG", &[9u8; 32]).unwrap();
        assert_eq!(paired().get(&helper).map(String::as_str), Some("BIGRIG"));
        forget_all();
        assert_eq!(secret_for(&helper), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod live {
    /// Announces `_swper._tcp` for 8 s, to check with another tool (`dns-sd -B _swper._tcp`):
    ///   cargo test wifi::live -- --ignored
    #[test]
    #[ignore]
    fn announce_for_a_while() {
        let d = mdns_sd::ServiceDaemon::new().unwrap();
        let props: std::collections::HashMap<String, String> = [("id", "t".repeat(32)), ("name", "swper test".into()), ("tier", "compute".into()), ("status", "idle".into())].into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let info = mdns_sd::ServiceInfo::new(super::SERVICE, "swper-live-test", "swper-live-test.local.", (), super::PORT, props).unwrap().enable_addr_auto();
        d.register(info).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(8));
    }
}
