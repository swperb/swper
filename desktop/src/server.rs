// The model server: llama.cpp's llama-server on 127.0.0.1, a fresh port and key each start.
// Same rules as ModelServer in app/main.swift.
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

/// The largest NVIDIA GPU's memory as (total, free) in GiB, read with nvidia-smi; None if there's
/// no such GPU. Other GPUs report none and get the model for PCs without a big enough GPU.
fn nvidia_memory() -> Option<(f64, f64)> {
    if cfg!(target_os = "macos") { return None; }
    let mut cmd = Command::new("nvidia-smi");
    cmd.args(["--query-gpu=memory.total,memory.free", "--format=csv,noheader,nounits"]).stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; cmd.creation_flags(0x0800_0000); }
    let out = cmd.output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines()
        .filter_map(|l| { let mut f = l.split(',').map(|x| x.trim().parse::<f64>()); Some((f.next()?.ok()?, f.next()?.ok()?)) })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(t, f)| (t / 1024.0, f / 1024.0))
}

/// Graphics memory in whole GB, which picks the model: the card's size, not what's free now,
/// since what other programs hold changes.
fn vram_gb() -> u64 { nvidia_memory().map_or(0, |(t, _)| t.round() as u64) }

/// Graphics memory free right now, in GB, read at each start: a game or another AI app may hold
/// some of it. None when there's no NVIDIA GPU.
pub fn vram_free_gb() -> Option<f64> {
    if let Some(f) = std::env::var("SWPER_TEST_VRAM_FREE_GB").ok().and_then(|v| v.parse().ok()) { return Some(f); }
    nvidia_memory().map(|(_, f)| f)
}

/// Tokens of context for this machine. On a Mac the model and its context share memory; on a
/// PC with a GPU both live in graphics memory. Qwen3.5-9B's context costs about 1 GB per 32K.
/// Below 16 GB the model is the 4B or 2B (models.json), with less context to leave room for
/// the system: the 4B measured about 4.3 GB in use with 16K (2026-12-20). From 64 GB on a Mac,
/// and 24 GB on a GPU, the model is the 35B-A3B (about 0.7 GB per 32K): a 24 GB card holds its
/// 19.7 GB IQ4_XS with 64K, a 64 GB Mac its 37.8 GB Q8_0 with 128K.
pub fn context_for(mac: bool, memory_gb: u64, vram_gb: u64) -> u32 {
    if mac || vram_gb < 8 {
        if memory_gb >= 96 { 262_144 } else if mac && memory_gb >= 64 { 131_072 }
        else if memory_gb >= 48 { 262_144 } else if memory_gb >= 24 { 131_072 } else if memory_gb >= 16 { 32_768 }
        else if memory_gb >= 12 { 16_384 } else { 8_192 }
    } else if vram_gb >= 32 { 131_072 } else if vram_gb >= 24 { 65_536 } else if vram_gb >= 16 { 131_072 } else if vram_gb >= 12 { 65_536 } else { 32_768 }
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
}

pub fn new_key() -> String {
    let mut b = [0u8; 24];
    getrandom::getrandom(&mut b).expect("random");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map(|a| a.port()).unwrap_or(0)
}

fn servers_dir() -> PathBuf { paths::data_dir().join("servers") }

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
        ModelServer { port: free_port(), key: new_key(), hardware: Hardware::detect(), context: 0, fit: false, model: None, log, child: None }
    }

    pub fn key_file(&self) -> PathBuf { std::env::temp_dir().join(format!("swper-{}-{}.key", std::process::id(), self.port)) }

    /// ctx 0 means the hardware's pick; keep_address (a restart) keeps the port and key.
    pub fn start(&mut self, model: PathBuf, ctx: u32, keep_address: bool) -> Result<(), String> {
        if let Some(p) = &self.hardware.problem { return Err(p.clone()); }
        if !keep_address { self.port = free_port(); self.key = new_key(); }
        self.context = if ctx > 0 { ctx.min(self.hardware.context) } else { self.hardware.context };
        let exe = server_exe();
        if !exe.exists() { return Err(format!("The model server isn't where swper expects it ({}). Set SWPER_LLAMA_SERVER.", exe.display())); }
        paths::write_private(&self.key_file(), &self.key).map_err(|e| e.to_string())?;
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
                   "--api-key-file", &self.key_file().to_string_lossy(), "--no-webui", "--offline", "--jinja",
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
        self.child = Some(child);
        self.model = Some(model);
        Ok(())
    }

    pub fn running(&mut self) -> bool {
        matches!(self.child.as_mut().map(|c| c.try_wait()), Some(Ok(None)))
    }

    pub fn stop(&mut self) {
        let _ = std::fs::remove_file(self.key_file());
        if let Some(mut c) = self.child.take() {
            let _ = std::fs::remove_file(servers_dir().join(c.id().to_string()));
            terminate(c.id());
            let until = Instant::now() + Duration::from_secs(5);
            while Instant::now() < until { if let Ok(Some(_)) = c.try_wait() { return; } std::thread::sleep(Duration::from_millis(50)); }
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// After a GPU failure: the same model, port and key, fresh process.
    pub fn restart(&mut self) -> Result<(), String> {
        let model = self.model.clone().ok_or("No model is loaded.")?;
        let ctx = self.context;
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
