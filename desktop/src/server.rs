// The model server: llama.cpp's llama-server on 127.0.0.1, a fresh port and key each start.
// Same rules as ModelServer in app/main.swift.
//
// One model per computer: a swper that starts a server lists it in shared/ (address, key file,
// model). Another swper on the same computer (a test build, a second copy) that wants the same
// model uses that server instead of loading the model again; its requests take turns with the
// owner's. If the owner quits, the sharer starts its own server at the same address and key,
// so its page doesn't notice. SWPER_NO_SHARE=1 always starts a server of its own.
use crate::paths;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub struct Hardware {
    pub memory_gb: u64,
    pub vram_gb: u64,          // graphics memory of a dedicated GPU; 0 on a Mac or when there's none
    pub context: u32,          // tokens; 0 when this computer can't run swper
    pub problem: Option<String>,
}

fn memory_bytes() -> u64 {
    #[cfg(target_os = "macos")]
    {
        let out = Command::new("/usr/sbin/sysctl").args(["-n", "hw.memsize"]).output();
        return out.ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok()).unwrap_or(0);
    }
    #[cfg(target_os = "linux")]
    {
        let s = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
        return s.lines().find(|l| l.starts_with("MemTotal:"))
            .and_then(|l| l.split_whitespace().nth(1)).and_then(|k| k.parse::<u64>().ok()).map(|k| k * 1024).unwrap_or(0);
    }
    #[cfg(windows)]
    {
        let out = Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", "(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory"]).output();
        return out.ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok()).unwrap_or(0);
    }
    #[allow(unreachable_code)]
    0
}

/// A dedicated NVIDIA GPU's memory in GB (the largest one), read with nvidia-smi; 0 if none.
/// Other GPUs report 0 and get the model for PCs without a big enough GPU.
fn vram_gb() -> u64 {
    if cfg!(target_os = "macos") { return 0; }
    let mut cmd = Command::new("nvidia-smi");
    cmd.args(["--query-gpu=memory.total", "--format=csv,noheader,nounits"]).stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; cmd.creation_flags(0x0800_0000); }
    let Ok(out) = cmd.output() else { return 0 };
    let mib = String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.trim().parse::<u64>().ok()).max().unwrap_or(0);
    ((mib as f64) / 1024.0).round() as u64
}

/// Tokens of context for this machine. On a Mac the model and its context share memory; on a
/// PC with a GPU both live in graphics memory. Qwen3.5-9B's context costs about 1 GB per 32K.
/// Below 16 GB the model is the 4B or 2B (models.json), with less context to leave room for
/// the system: the 4B measured about 4.3 GB in use with 16K (2026-12-20).
pub fn context_for(mac: bool, memory_gb: u64, vram_gb: u64) -> u32 {
    if mac || vram_gb < 8 {
        if memory_gb >= 48 { 262_144 } else if memory_gb >= 24 { 131_072 } else if memory_gb >= 16 { 32_768 }
        else if memory_gb >= 12 { 16_384 } else { 8_192 }
    } else if vram_gb >= 16 { 131_072 } else if vram_gb >= 12 { 65_536 } else { 32_768 }
}

impl Hardware {
    pub fn detect() -> Hardware {
        let mut gb = ((memory_bytes() as f64) / 1_073_741_824.0).round() as u64;
        if let Some(f) = std::env::var("SWPER_TEST_MEMORY_GB").ok().and_then(|v| v.parse().ok()) { gb = f; }
        if cfg!(target_os = "macos") && cfg!(not(target_arch = "aarch64")) {
            return Hardware { memory_gb: gb, vram_gb: 0, context: 0, problem: Some("swper doesn't work on this Mac yet: it needs a Mac with an Apple chip (most Macs from 2021 on). We're working on it.".into()) };
        }
        // No memory floor: a smaller computer gets a smaller model (installer::pick).
        let mut vram = vram_gb();
        if let Some(f) = std::env::var("SWPER_TEST_VRAM_GB").ok().and_then(|v| v.parse().ok()) { vram = f; }
        let mut ctx = context_for(cfg!(target_os = "macos"), gb, vram);
        if let Some(o) = std::env::var("SWPER_CTX").ok().and_then(|v| v.parse::<u32>().ok()) { if o >= 2048 { ctx = o; } }
        Hardware { memory_gb: gb, vram_gb: vram, context: ctx, problem: None }
    }
}

pub struct ModelServer {
    pub port: u16,
    pub key: String,
    pub hardware: Hardware,
    pub context: u32,
    /// Let llama.cpp fit the model to the GPU's memory, the rest on the CPU (indexer::Plan::fit);
    /// otherwise the whole model goes on the GPU.
    pub fit: bool,
    pub model: Option<PathBuf>,
    pub log: PathBuf,
    child: Option<Child>,
    /// Using another swper's server (not ours to stop).
    pub shared: Option<Shared>,
}

/// Another swper's running server, from shared/.
#[derive(Clone, Debug, PartialEq)]
pub struct Shared { pub pid: u32, pub owner: u32, pub port: u16, pub key_file: PathBuf, pub model: String, pub context: u32 }

pub fn new_key() -> String {
    let mut b = [0u8; 24];
    getrandom::getrandom(&mut b).expect("random");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map(|a| a.port()).unwrap_or(0)
}

fn servers_dir() -> PathBuf { paths::data_dir().join("servers") }
fn shared_dir() -> PathBuf { paths::data_dir().join("shared") }

/// Is this process still running?
fn alive(pid: u32) -> bool {
    #[cfg(unix)]
    { Command::new("kill").args(["-0", &pid.to_string()]).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false) }
    #[cfg(windows)]
    { !image_of(pid).is_empty() }
}
fn is_llama_server(pid: u32) -> bool {
    #[cfg(unix)]
    {
        let out = Command::new("ps").args(["-o", "comm=", "-p", &pid.to_string()]).output();
        out.map(|o| String::from_utf8_lossy(&o.stdout).trim().ends_with("llama-server")).unwrap_or(false)
    }
    #[cfg(windows)]
    { image_of(pid).eq_ignore_ascii_case("llama-server.exe") }
}

impl Shared {
    fn parse(v: &serde_json::Value) -> Option<Shared> {
        Some(Shared { pid: v["pid"].as_u64()? as u32, owner: v["owner"].as_u64()? as u32, port: v["port"].as_u64()? as u16,
                      key_file: PathBuf::from(v["keyFile"].as_str()?), model: v["model"].as_str()?.to_string(), context: v["context"].as_u64()? as u32 })
    }
    fn json(&self) -> serde_json::Value {
        serde_json::json!({"pid": self.pid, "owner": self.owner, "port": self.port, "keyFile": self.key_file.to_string_lossy(), "model": self.model, "context": self.context})
    }
}

/// A running server of another swper with this model file, ready to answer. Stale entries are removed.
pub fn find_shared(model: &std::path::Path) -> Option<Shared> {
    if std::env::var("SWPER_NO_SHARE").is_ok_and(|v| v == "1") { return None; }
    let want = model.file_name()?.to_string_lossy().to_string();
    let me = std::process::id();
    for e in std::fs::read_dir(shared_dir()).ok()?.flatten() {
        let Some(sh) = std::fs::read_to_string(e.path()).ok().and_then(|t| serde_json::from_str(&t).ok()).and_then(|v| Shared::parse(&v)) else { let _ = std::fs::remove_file(e.path()); continue };
        if !is_llama_server(sh.pid) { let _ = std::fs::remove_file(e.path()); continue; }
        if sh.owner == me || sh.model != want || !sh.key_file.is_file() { continue; }
        if wait_port_healthy(sh.port, Duration::from_secs(2)) { return Some(sh); }
    }
    None
}

/// llama-server: SWPER_LLAMA_SERVER, or inside the package: next to the program (Windows),
/// Contents/Resources/llama (Mac), or lib/swper/llama beside bin/ (Linux .deb and AppImage).
fn server_exe() -> PathBuf {
    if let Ok(p) = std::env::var("SWPER_LLAMA_SERVER") { return PathBuf::from(p); }
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let name = if cfg!(windows) { "llama-server.exe" } else { "llama-server" };
    for c in [dir.join("llama").join(name), dir.join("../Resources/llama").join(name), dir.join("../lib/swper/llama").join(name), dir.join(name)] {
        if c.exists() { return c; }
    }
    dir.join("llama").join(name)
}

impl ModelServer {
    pub fn new() -> ModelServer {
        let log = paths::log_dir().join("model-server.log");
        ModelServer { port: free_port(), key: new_key(), hardware: Hardware::detect(), context: 0, fit: false, model: None, log, child: None, shared: None }
    }

    /// The key file of the server in use: ours, or the owner's when shared.
    pub fn key_file(&self) -> PathBuf {
        match &self.shared { Some(sh) => sh.key_file.clone(), None => self.own_key_file() }
    }
    fn own_key_file(&self) -> PathBuf { std::env::temp_dir().join(format!("swper-{}-{}.key", std::process::id(), self.port)) }

    /// Uses another swper's server for this model instead of starting one. True if there was one.
    pub fn share(&mut self, model: &std::path::Path) -> bool {
        let Some(sh) = find_shared(model) else { return false };
        let Ok(key) = std::fs::read_to_string(&sh.key_file) else { return false };
        self.stop();
        self.port = sh.port;
        self.key = key.trim().to_string();
        self.context = sh.context;
        self.model = Some(model.to_path_buf());
        eprintln!("swper: using the model server another swper started (pid {}, port {})", sh.pid, sh.port);
        self.shared = Some(sh);
        true
    }

    /// ctx 0 means the hardware's pick; keep_address (a restart) keeps the port and key.
    pub fn start(&mut self, model: PathBuf, ctx: u32, keep_address: bool) -> Result<(), String> {
        if let Some(p) = &self.hardware.problem { return Err(p.clone()); }
        if !keep_address { self.port = free_port(); self.key = new_key(); }
        self.context = if ctx > 0 { ctx.min(self.hardware.context) } else { self.hardware.context };
        let exe = server_exe();
        if !exe.exists() { return Err(format!("The model server isn't where swper expects it ({}). Set SWPER_LLAMA_SERVER.", exe.display())); }
        self.shared = None;
        paths::write_private(&self.own_key_file(), &self.key).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(self.log.parent().unwrap()).ok();
        let log = std::fs::OpenOptions::new().create(true).append(true).open(&self.log).map_err(|e| e.to_string())?;
        use std::io::Write;
        let _ = writeln!(&log, "\n== starting {}, context {}", model.file_name().unwrap_or_default().to_string_lossy(), self.context);
        stop_orphans();
        let mut cmd = Command::new(&exe);
        // Linux: llama.cpp's own libraries sit beside llama-server in the package.
        #[cfg(target_os = "linux")]
        if let Some(d) = exe.parent() {
            let old = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
            cmd.env("LD_LIBRARY_PATH", if old.is_empty() { d.to_string_lossy().to_string() } else { format!("{}:{old}", d.display()) });
        }
        let child = cmd
            .args(["-m", &model.to_string_lossy(), "--host", "127.0.0.1", "--port", &self.port.to_string(),
                   "--api-key-file", &self.own_key_file().to_string_lossy(), "--no-webui", "--offline", "--jinja",
                   "-c", &self.context.to_string(), "-np", "1", "-fa", "on",
                   "--reasoning-budget", "2048",
                   "--reasoning-budget-message", "Okay, I have thought enough. Time to answer clearly.",
                   "--sleep-idle-seconds", "300"])
            .args(if self.fit { ["-fit", "on", "-fitc", "8192"] } else { ["-ngl", "99", "-fit", "off"] })
            .stdin(Stdio::null())
            .stdout(log.try_clone().map_err(|e| e.to_string())?)
            .stderr(log)
            .spawn().map_err(|e| format!("Could not start the model server: {e}"))?;
        let _ = std::fs::create_dir_all(servers_dir());
        let _ = std::fs::write(servers_dir().join(child.id().to_string()), std::process::id().to_string());
        // Listed for other swper copies on this computer to share (see the top of this file).
        let entry = Shared { pid: child.id(), owner: std::process::id(), port: self.port, key_file: self.own_key_file(),
                             model: model.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), context: self.context };
        let _ = paths::write_private(&shared_dir().join(format!("{}.json", child.id())), &entry.json().to_string());
        self.child = Some(child);
        self.model = Some(model);
        Ok(())
    }

    pub fn running(&mut self) -> bool {
        if let Some(sh) = &self.shared { return is_llama_server(sh.pid); }
        matches!(self.child.as_mut().map(|c| c.try_wait()), Some(Ok(None)))
    }

    pub fn stop(&mut self) {
        // A shared server is the owner's: just stop using it.
        if self.shared.take().is_some() { return; }
        let _ = std::fs::remove_file(self.own_key_file());
        if let Some(mut c) = self.child.take() {
            let _ = std::fs::remove_file(servers_dir().join(c.id().to_string()));
            let _ = std::fs::remove_file(shared_dir().join(format!("{}.json", c.id())));
            terminate(c.id());
            let until = Instant::now() + Duration::from_secs(5);
            while Instant::now() < until { if let Ok(Some(_)) = c.try_wait() { return; } std::thread::sleep(Duration::from_millis(50)); }
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// After a failure: the same model, port and key, fresh process. When shared: if the owner is
    /// still there it restarts its own server, so wait for that; if it quit, start one here at the
    /// same address and key, so the page carries on.
    pub fn restart(&mut self) -> Result<(), String> {
        let model = self.model.clone().ok_or("No model is loaded.")?;
        let ctx = self.context;
        if let Some(sh) = self.shared.clone() {
            if alive(sh.owner) && wait_port_healthy(sh.port, Duration::from_secs(60)) { return Ok(()); }
            self.shared = None;
            return self.start(model, ctx, true);
        }
        self.stop();
        self.start(model, ctx, true)
    }

    /// Waits until /health answers 200 (the model is loaded), the process ends, or the timeout.
    pub fn wait_healthy(&mut self, timeout: Duration) -> bool {
        let until = Instant::now() + timeout;
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(3))).http_status_as_error(false).build().into();
        let url = format!("http://127.0.0.1:{}/health", self.port);
        while Instant::now() < until && self.running() {
            if agent.get(&url).call().map(|r| r.status().as_u16() == 200).unwrap_or(false) { return true; }
            std::thread::sleep(Duration::from_millis(200));
        }
        false
    }
}

/// Waits until a model server on this port answers /health (or the timeout).
pub fn wait_port_healthy(port: u16, timeout: Duration) -> bool {
    let until = Instant::now() + timeout;
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(3))).http_status_as_error(false).build().into();
    while Instant::now() < until {
        if agent.get(&format!("http://127.0.0.1:{port}/health")).call().map(|r| r.status().as_u16() == 200).unwrap_or(false) { return true; }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

/// A polite stop first (SIGTERM on Unix), so llama-server can free GPU memory cleanly.
fn terminate(pid: u32) {
    #[cfg(unix)]
    { let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).status(); }
    #[cfg(windows)]
    { let _ = Command::new("taskkill").args(["/PID", &pid.to_string()]).status(); }
}

/// A server left behind by a swper that was killed keeps ~8 GB. On Unix its parent becomes
/// pid 1; on Windows the swper recorded as its owner is gone. Stop those. Servers of other
/// swper copies that are still running stay.
pub fn stop_orphans() {
    let Ok(entries) = std::fs::read_dir(servers_dir()) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Ok(pid) = name.parse::<u32>() else { let _ = std::fs::remove_file(e.path()); continue };
        #[cfg(unix)]
        {
            let out = Command::new("ps").args(["-o", "ppid=,comm=", "-p", &pid.to_string()]).output();
            let s = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
            let mut parts = s.splitn(2, char::is_whitespace);
            let (ppid, comm) = (parts.next().unwrap_or(""), parts.next().unwrap_or("").trim());
            if comm.ends_with("llama-server") {
                if ppid != "1" { continue; }   // another swper copy's server, still in use
                terminate(pid);
                let until = Instant::now() + Duration::from_secs(5);
                while Instant::now() < until && Command::new("kill").args(["-0", &pid.to_string()]).status().map(|s| s.success()).unwrap_or(false) {
                    std::thread::sleep(Duration::from_millis(100));
                }
                let _ = Command::new("kill").args(["-KILL", &pid.to_string()]).status();
                eprintln!("swper: stopped a model server (pid {pid}) left running by a swper that quit unexpectedly");
            }
        }
        #[cfg(windows)]
        {
            let owner: u32 = std::fs::read_to_string(e.path()).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
            if image_of(pid).eq_ignore_ascii_case("llama-server.exe") {
                if owner != 0 && !image_of(owner).is_empty() { continue; }   // its swper is still running
                let _ = Command::new("taskkill").args(["/F", "/PID", &pid.to_string()])
                    .stdout(Stdio::null()).stderr(Stdio::null()).status();
                eprintln!("swper: stopped a model server (pid {pid}) left running by a swper that quit unexpectedly");
            }
        }
        let _ = std::fs::remove_file(e.path());
    }
}

/// The program name of a running process ("" if there is none), from tasklist.
#[cfg(windows)]
fn image_of(pid: u32) -> String {
    use std::os::windows::process::CommandExt;
    let out = Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .creation_flags(0x0800_0000)   // CREATE_NO_WINDOW: no console flashes up
        .stderr(Stdio::null()).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    // "llama-server.exe","1234",...  or an INFO line when nothing matches
    text.lines().next().filter(|l| l.starts_with('"')).and_then(|l| l.split('"').nth(1)).unwrap_or("").to_string()
}
