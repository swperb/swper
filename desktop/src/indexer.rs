// The machine indexer: swper sets itself up for the computer it lands on, the way an operating
// system configures itself for new hardware, so nobody picks a model or a setting.
//
// 1. Profile: processor, memory, GPU and its memory (Machine::detect).
// 2. Plan: which pinned model, how much context, how the model is split between GPU and CPU,
//    each with a reason a person can read (plan()). The model choice itself is installer::pick.
// 3. Measure: once the model is loaded, a short timed prompt gives the real reading and writing
//    speed on this machine (measure()).
// 4. Adapt: if the model server can't start with the planned context, the context is halved
//    until it starts, and what worked is remembered (next_context(), Record).
// 5. Re-index when the hardware, the model or swper's version changes (the fingerprint).
// Everything stays on this computer, in machine.json in swper's data folder.

use crate::paths;
use serde_json::{json, Value};
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Machine {
    pub os: String,
    pub arch: String,
    pub cpu: String,
    pub threads: u32,
    pub memory_gb: u64,
    pub gpu: String,
    pub vram_gb: u64,
    /// Graphics memory free when swper started (GB); not part of the fingerprint, since it changes.
    pub vram_free_gb: Option<f64>,
}

fn run(prog: &str, args: &[&str]) -> String {
    let mut cmd = Command::new(prog);
    cmd.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; cmd.creation_flags(0x0800_0000); }
    cmd.output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

impl Machine {
    /// memory_gb and vram_gb come from server::Hardware, which reads them once.
    pub fn detect(memory_gb: u64, vram_gb: u64, vram_free_gb: Option<f64>) -> Machine {
        let cpu = if cfg!(target_os = "macos") { run("/usr/sbin/sysctl", &["-n", "machdep.cpu.brand_string"]) }
            else if cfg!(windows) { run("powershell", &["-NoProfile", "-NonInteractive", "-Command", "(Get-CimInstance Win32_Processor | Select-Object -First 1).Name"]) }
            else { std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default().lines()
                .find(|l| l.starts_with("model name")).and_then(|l| l.split(':').nth(1)).unwrap_or("").trim().to_string() };
        let gpu = if cfg!(target_os = "macos") { cpu.clone() }   // Apple Silicon: the GPU is on the chip
            else { run("nvidia-smi", &["--query-gpu=name", "--format=csv,noheader"]).lines().next().unwrap_or("").trim().to_string() };
        Machine {
            os: std::env::consts::OS.into(), arch: std::env::consts::ARCH.into(), cpu,
            threads: std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(0),
            memory_gb, gpu, vram_gb, vram_free_gb,
        }
    }

    /// Changes when the hardware does; then swper indexes the machine again.
    pub fn fingerprint(&self) -> String {
        format!("{}|{}|{}|{}|{}|{}|{}", self.os, self.arch, self.cpu, self.memory_gb, self.gpu, self.vram_gb, env!("CARGO_PKG_VERSION"))
    }

    pub fn mac(&self) -> bool { self.os == "macos" }

    pub fn to_json(&self) -> Value {
        json!({"os": self.os, "arch": self.arch, "cpu": self.cpu, "threads": self.threads, "memoryGB": self.memory_gb, "gpu": self.gpu, "vramGB": self.vram_gb})
    }
}

/// How the model server runs on this machine.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub context: u32,
    /// true: let llama.cpp fit the model to the GPU's memory (--fit), putting what doesn't fit on
    /// the CPU. false: the whole model on the GPU (Macs, and PCs whose GPU holds all of it).
    pub fit: bool,
    /// Other programs hold a good part of the GPU's memory: a speed measured now isn't typical.
    pub busy: bool,
    pub reasons: Vec<String>,
}

fn gb(bytes: u64) -> f64 { (bytes as f64 / 1e9 * 10.0).round() / 10.0 }
pub fn short(file: &str) -> String { file.trim_end_matches(".gguf").replace("Qwen_", "").replace('-', " ") }

/// The plan for running `model_file` (`model_bytes` big) with the context the hardware allows.
/// `best` is the model installer::pick chose for this machine; when another one is installed
/// already, it's kept, and the reasons say so.
pub fn plan(m: &Machine, model_file: &str, model_bytes: u64, best: Option<&str>, context: u32) -> Plan {
    let mut reasons = vec![];
    let name = short(model_file);
    if m.mac() {
        reasons.push(format!("{} GB of memory, shared by the processor and the GPU: {} ({} GB) fits with room to spare.", m.memory_gb, name, gb(model_bytes)));
    } else if m.vram_gb >= 8 {
        reasons.push(format!("{} with {} GB of graphics memory: {} ({} GB) runs on the GPU.", if m.gpu.is_empty() { "A GPU".into() } else { m.gpu.clone() }, m.vram_gb, name, gb(model_bytes)));
    } else {
        reasons.push(format!("No GPU with 8 GB or more of graphics memory, so {} ({} GB) runs mostly on the processor ({} threads). It works, but slowly.", name, gb(model_bytes), m.threads));
    }
    if let Some(b) = best.filter(|b| *b != model_file) {
        reasons.push(format!("{} would fit this machine better; swper keeps the model it already has rather than download another. Delete it in the models folder to switch.", short(b)));
    }
    reasons.push(format!("{}K tokens of context: about {} GB of memory on top of the model.", context / 1024, ((context as f64 / 32_768.0 * 0.75).round() as u64).max(1)));
    // On a PC, the GPU's memory has to hold the model and its context; when it can't, llama.cpp
    // splits the model between GPU and CPU instead of failing.
    // What the GPU needs: the model, about 0.75 GB per 32K of context (measured: Q8_0 with 128K
    // took 12.8 GB on a 16 GB card), and some room. It's compared with what's free now: a game or
    // another AI app may hold part of it, and a model that doesn't fit spills into shared memory,
    // many times slower, without saying so. The desktop itself holds 1-2 GB, which is normal.
    let need = model_bytes as f64 / 1e9 + context as f64 / 32_768.0 * 0.75 + 0.5;
    let total = m.vram_gb as f64;
    let free = m.vram_free_gb.unwrap_or(total - 1.0).min(total);
    let fit = !m.mac() && free < need;
    let in_use = total - free;
    let busy = fit && m.vram_gb > 0 && in_use >= 2.5 && total - 1.0 >= need;   // would fit once they close
    if busy {
        reasons.push(format!("Other programs are using {:.0} GB of the graphics memory right now, so part of the model runs on the processor and swper is slower. Close them and reopen swper for full speed.", in_use));
    } else if fit && m.vram_gb > 0 {
        reasons.push(format!("The GPU holds part of the model ({:.0} GB needed, {:.0} GB free); the rest runs on the processor.", need, free));
    }
    Plan { context, fit, busy, reasons }
}

/// The context to try after the model server failed to start with `failed`: half of it, never
/// under 8K. None when there's nothing smaller to try.
pub fn next_context(failed: u32) -> Option<u32> {
    let half = failed / 2;
    (half >= 8_192).then_some(half)
}

/// Reading and writing speed, from a short timed prompt to the running model server.
pub fn measure(port: u16, key: &str) -> Option<(f64, f64)> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(120))).http_status_as_error(false).build().into();
    let run = |prompt: String, n: u32| -> Option<(f64, f64)> {
        let body = json!({"prompt": prompt, "n_predict": n, "cache_prompt": false, "temperature": 0});
        let mut r = agent.post(&format!("http://127.0.0.1:{port}/completion")).header("Authorization", &format!("Bearer {key}"))
            .header("Content-Type", "application/json").send(body.to_string()).ok()?;
        let v: Value = serde_json::from_slice(&r.body_mut().with_config().limit(1 << 20).read_to_vec().ok()?).ok()?;
        let t = v.get("timings")?;
        Some((t.get("prompt_per_second")?.as_f64()?, t.get("predicted_per_second")?.as_f64()?))
    };
    // The first request after loading is slow (the GPU sets itself up), and its speed is no guide
    // to everyday use: warm up first, then keep the better of two runs.
    run("Hello.".into(), 8)?;
    let text = "A household keeps notes on bills, school forms, repairs and recipes. ".repeat(40);
    let ask = |i: u32| format!("{text}\nIn one sentence (note {i}), what are these notes about?");
    let (a, b) = (run(ask(1), 48)?, run(ask(2), 48).unwrap_or((0.0, 0.0)));
    Some((a.0.max(b.0), a.1.max(b.1)))
}

/// What swper learned about this machine, kept in machine.json.
#[derive(Clone, Debug, Default)]
pub struct Record(pub Value);

impl Record {
    fn path() -> std::path::PathBuf { paths::data_dir().join("machine.json") }
    pub fn load() -> Record { Record(std::fs::read(Self::path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null)) }
    pub fn save(&self) { let _ = std::fs::create_dir_all(paths::data_dir()); let _ = std::fs::write(Self::path(), serde_json::to_vec_pretty(&self.0).unwrap_or_default()); }

    /// The context that worked last time on this machine with this model, if swper had to make it
    /// smaller than planned.
    pub fn context_that_worked(&self, m: &Machine, model_file: &str) -> Option<u32> {
        let v = &self.0;
        (v.get("fingerprint").and_then(|f| f.as_str()) == Some(&m.fingerprint()) && v.get("model").and_then(|f| f.as_str()) == Some(model_file))
            .then(|| v.get("context").and_then(|c| c.as_u64()).map(|c| c as u32)).flatten()
    }

    pub fn new(m: &Machine, model_file: &str, plan: &Plan) -> Record {
        Record(json!({"fingerprint": m.fingerprint(), "machine": m.to_json(), "model": model_file,
                      "context": plan.context, "fit": plan.fit, "gpuBusy": plan.busy, "reasons": plan.reasons, "measured": null}))
    }
    /// busy: measured while other programs held much of the GPU's memory, so it's measured again
    /// on a later start.
    pub fn set_measured(&mut self, prompt_tps: f64, gen_tps: f64, busy: bool) {
        let speed = gen_tps.round();
        let note = if gen_tps < 5.0 { format!("Writes about {speed} tokens a second here: expect long answers to take a while.") }
            else { format!("Reads about {} and writes about {speed} tokens a second here.", prompt_tps.round()) };
        if let Some(r) = self.0.get_mut("reasons").and_then(|r| r.as_array_mut()) { r.push(Value::String(note)); }
        self.0["measured"] = json!({"warm": true, "busy": busy, "promptPerSecond": (prompt_tps * 10.0).round() / 10.0, "writePerSecond": (gen_tps * 10.0).round() / 10.0});
    }
    /// A speed measured before, shown while other programs hold the graphics card: it's what
    /// this machine does once the card is free, not now.
    pub fn set_measured_when_free(&mut self, prompt_tps: f64, gen_tps: f64) {
        self.set_measured(prompt_tps, gen_tps, false);
        if let Some(last) = self.0.get_mut("reasons").and_then(|r| r.as_array_mut()).and_then(|r| r.last_mut()) {
            *last = Value::String(format!("When the graphics card is free, it reads about {} and writes about {} tokens a second here.", prompt_tps.round(), gen_tps.round()));
        }
    }
    pub fn note(&mut self, why: String) {
        if let Some(r) = self.0.get_mut("reasons").and_then(|r| r.as_array_mut()) { r.push(Value::String(why)); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc(vram: u64) -> Machine { Machine { os: "windows".into(), arch: "x86_64".into(), cpu: "CPU".into(), threads: 16, memory_gb: 32, gpu: if vram > 0 { "GPU".into() } else { String::new() }, vram_gb: vram, vram_free_gb: None } }

    #[test]
    fn the_plan_fits_the_machine_and_says_why() {
        let mac = Machine { os: "macos".into(), arch: "aarch64".into(), cpu: "Apple M".into(), threads: 12, memory_gb: 24, gpu: "Apple M".into(), vram_gb: 0, vram_free_gb: None };
        let p = plan(&mac, "Qwen_Qwen3.5-9B-Q6_K.gguf", 7_958_818_848, Some("Qwen_Qwen3.5-9B-Q6_K.gguf"), 131_072);
        assert!(!p.fit && p.reasons.len() == 2 && p.reasons[0].contains("24 GB"));
        // A 20 GB card holds the 8-bit model and 128K of context whole.
        assert!(!plan(&pc(20), "Qwen_Qwen3.5-9B-Q8_0.gguf", 9_804_541_984, None, 131_072).fit);
        // An 8 GB card can't hold 6.2 GB plus 32K plus room: llama.cpp splits it.
        let p = plan(&pc(8), "Qwen_Qwen3.5-9B-Q4_K_M.gguf", 6_169_341_984, None, 32_768);
        assert!(p.fit && p.reasons.iter().any(|r| r.contains("holds part")));
        // No GPU: on the processor, and it says it's slow.
        let p = plan(&pc(0), "Qwen_Qwen3.5-9B-Q4_K_M.gguf", 6_169_341_984, None, 32_768);
        assert!(p.fit && p.reasons[0].contains("slowly"));
        // An installed model that isn't the best fit is kept, and it says so.
        let p = plan(&pc(16), "Qwen_Qwen3.5-9B-Q6_K.gguf", 7_958_818_848, Some("Qwen_Qwen3.5-9B-Q8_0.gguf"), 131_072);
        assert!(p.reasons.iter().any(|r| r.contains("keeps the model it already has")));
    }

    #[test]
    fn a_busy_gpu_is_planned_for_what_is_free() {
        let q8 = ("Qwen_Qwen3.5-9B-Q8_0.gguf", 9_804_541_984u64);
        let with_free = |free: f64| Machine { vram_free_gb: Some(free), ..pc(16) };
        // Nearly all free: the model and 128K of context go on the GPU whole, at full speed.
        // Idle, as measured on a 16 GB card: the desktop holds about 2 GB.
        let p = plan(&with_free(13.95), q8.0, q8.1, None, 131_072);
        assert!(!p.fit && !p.busy, "{:?}", p.reasons);
        // Another model holds 8 GB: swper fits around it and says why, instead of spilling
        // into shared memory, which is many times slower.
        let p = plan(&with_free(6.0), q8.0, q8.1, None, 131_072);
        assert!(p.fit && p.busy);
        assert!(p.reasons.iter().any(|r| r.contains("Other programs are using 10 GB")), "{:?}", p.reasons);
        // A 12 GB card, idle, holds Q6_K with 64K whole.
        let p = plan(&Machine { vram_free_gb: Some(10.3), ..pc(12) }, "Qwen_Qwen3.5-9B-Q6_K.gguf", 7_958_818_848, None, 65_536);
        assert!(!p.fit && !p.busy, "{:?}", p.reasons);
        // A measurement on a busy GPU is kept as provisional.
        let mut r = Record::new(&with_free(6.0), q8.0, &plan(&with_free(6.0), q8.0, q8.1, None, 131_072));
        r.set_measured(30.0, 2.5, true);
        assert_eq!(r.0["measured"]["busy"], true);
        // A speed from a free card, shown while it's busy, says so.
        let mut r = Record::new(&with_free(6.0), q8.0, &plan(&with_free(6.0), q8.0, q8.1, None, 131_072));
        r.set_measured_when_free(4083.6, 85.9);
        let last = r.0["reasons"].as_array().unwrap().last().unwrap().as_str().unwrap().to_string();
        assert!(last.starts_with("When the graphics card is free") && last.contains("86 tokens"), "{last}");
        assert_eq!(r.0["measured"]["busy"], false);
    }

    #[test]
    fn a_failed_start_retries_with_less_context_and_remembers() {
        assert_eq!(next_context(131_072), Some(65_536));
        assert_eq!(next_context(16_384), Some(8_192));
        assert_eq!(next_context(8_192), None);
        let m = pc(8);
        let mut p = plan(&m, "m.gguf", 6_000_000_000, None, 32_768);
        p.context = 16_384;
        let mut r = Record::new(&m, "m.gguf", &p);
        assert_eq!(r.context_that_worked(&m, "m.gguf"), Some(16_384));
        assert_eq!(r.context_that_worked(&m, "other.gguf"), None);
        assert_eq!(r.context_that_worked(&pc(12), "m.gguf"), None);   // new hardware: index again
        r.set_measured(400.0, 3.2, false);
        assert!(r.0["reasons"].as_array().unwrap().last().unwrap().as_str().unwrap().contains("take a while"));
    }
}
