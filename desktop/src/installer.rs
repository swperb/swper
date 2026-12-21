// Getting the model onto this computer, checked against its pinned size and SHA-256
// (desktop/models.json). A port of ModelInstaller in app/main.swift.
//
// Where it comes from, in order: SWPER_MODEL (for tinkerers); already installed in the models
// folder; a ".model" folder next to the app or, on a Mac, on swper's disk image; otherwise a
// download from the pinned https address, resumed after a lost connection.
//
// Fast start: if the build pins a small "quick" model and it is at hand, swper answers with it
// while the full model copies or downloads in the background ("upgrade"); the page switches
// between turns (switchModel), and the small one is deleted once the full one has taken over.
// A model marked "big" in models.json is always downloaded behind the 9B that would fit without
// it ("step"): the 4B answers first, then the 9B, then the big one, so nobody waits for it.
use crate::paths;
use crate::proc::no_window;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Expected { pub file: String, pub bytes: u64, pub sha256: String, pub url: Option<String> }

fn parse(v: &Value) -> Option<Expected> {
    Some(Expected {
        file: v.get("file")?.as_str()?.to_string(),
        bytes: v.get("bytes")?.as_u64()?,
        sha256: v.get("sha256")?.as_str()?.to_lowercase(),
        url: v.get("url").and_then(|u| u.as_str()).filter(|u| u.starts_with("https://")).map(String::from),
    })
}

/// Which listed model this computer should run: the first (best) one it meets the needs of.
/// mac_gb is the least memory on an Apple Silicon Mac; on a PC, vram_gb the least graphics
/// memory of a real GPU (none counts as no GPU), else the first cpu model whose ram_gb fits.
/// The list ends with one that fits anything, so every computer gets a model.
pub fn pick(models: &[Value], mac: bool, memory_gb: u64, vram_gb: u64) -> Option<usize> {
    let need = |m: &Value, k: &str| m.get(k).and_then(|v| v.as_u64());
    models.iter().position(|m| if mac { need(m, "mac_gb").is_some_and(|g| memory_gb >= g) }
        else { vram_gb > 0 && need(m, "vram_gb").is_some_and(|g| g > 0 && vram_gb >= g) })
        .or_else(|| (!mac).then(|| models.iter().position(|m| m.get("cpu").and_then(|c| c.as_bool()) == Some(true)
            && memory_gb >= need(m, "ram_gb").unwrap_or(0))).flatten())
}

/// On a computer whose best model is a big one: the model it would get without the big ones,
/// which answers while the big one downloads. None otherwise.
pub fn step_for(models: &[Value], mac: bool, memory_gb: u64, vram_gb: u64) -> Option<usize> {
    let big = |m: &Value| m.get("big").and_then(|b| b.as_bool()) == Some(true);
    let best = pick(models, mac, memory_gb, vram_gb)?;
    if !big(&models[best]) { return None; }
    let small: Vec<usize> = (0..models.len()).filter(|&i| !big(&models[i])).collect();
    let list: Vec<Value> = small.iter().map(|&i| models[i].clone()).collect();
    pick(&list, mac, memory_gb, vram_gb).map(|i| small[i])
}

#[derive(Default)]
struct State { quick_first: bool, phase: String, message: String, detail: String, progress: f64, up_phase: String, up_message: String, up_progress: f64, full: Option<PathBuf> }

pub struct Installer {
    pub expected: Option<Expected>,
    /// The model that fits this computer best (installer::pick), even when another is kept.
    pub best: Option<String>,
    pub quick: Option<Expected>,
    /// The 9B that answers while a big model downloads (step_for), or None.
    pub step: Option<Expected>,
    pub dir: PathBuf,
    state: Mutex<State>,
}

fn installed_in(dir: &Path, e: &Expected) -> Option<PathBuf> {
    let dest = dir.join(&e.file);
    let marker = std::fs::read_to_string(marker_of(&dest)).unwrap_or_default();
    (size(&dest) == Some(e.bytes) && marker.trim() == e.sha256).then_some(dest)
}

enum Download { Done(PathBuf), Retry, Failed }

impl Installer {
    pub fn new() -> Installer {
        let v: Value = serde_json::from_str(include_str!("../models.json")).unwrap_or(Value::Null);
        // SWPER_MODELS_DIR tests a true first launch without touching the real folder.
        let dir = std::env::var_os("SWPER_MODELS_DIR").map(PathBuf::from).unwrap_or_else(|| paths::data_dir().join("models"));
        let list: Vec<Value> = v.get("models").and_then(|m| m.as_array()).cloned().unwrap_or_default();
        let hw = crate::server::Hardware::detect();
        let options: Vec<Expected> = list.iter().filter_map(parse).collect();
        // A listed model already on this computer is kept, so nobody downloads another 6-10 GB
        // only because a better fit exists; otherwise the best one this computer can run.
        let mac = cfg!(target_os = "macos");
        let best = pick(&list, mac, hw.memory_gb, hw.vram_gb).and_then(|i| parse(&list[i]));
        let step = step_for(&list, mac, hw.memory_gb, hw.vram_gb).and_then(|i| parse(&list[i]));
        let quick = v.get("quick").and_then(parse);
        // The quick model (and the step before a big one) on disk only stands in, unless it is
        // itself the best fit here.
        let stand_in = |e: &Expected| [quick.as_ref(), step.as_ref()].into_iter().flatten().any(|q| q.file == e.file)
            && best.as_ref().map_or(true, |b| b.file != e.file);
        let mut expected = options.iter().find(|e| installed_in(&dir, e).is_some() && !stand_in(e)).cloned().or_else(|| best.clone());
        let best = best.map(|b| b.file);
        // Where the quick model is the model, there is nothing to answer ahead of.
        let quick = quick.filter(|q| expected.as_ref().map_or(true, |e| e.file != q.file));
        // SWPER_MODEL_URL: another https copy of the same pinned file (a mirror, or a test server).
        if let (Some(e), Ok(u)) = (expected.as_mut(), std::env::var("SWPER_MODEL_URL")) {
            if u.starts_with("https://") || (u.starts_with("http://127.0.0.1") && std::env::var("SWPER_TEST_DOWNLOAD").is_ok()) { e.url = Some(u); }
        }
        // The step only matters while the big model is the one to get.
        let step = step.filter(|_| expected.as_ref().map(|e| &e.file) == best.as_ref());
        Installer { expected, best, quick, step, dir, state: Mutex::new(State { phase: "checking".into(), ..Default::default() }) }
    }

    pub fn set(&self, phase: &str, message: &str, progress: f64, background: bool) {
        let mut s = self.state.lock().unwrap();
        if background { s.up_phase = phase.into(); s.up_message = message.into(); s.up_progress = progress; }
        else { s.phase = phase.into(); s.message = message.into(); s.progress = progress; }
    }
    /// A start-up failure: what the person reads, in plain words, and the technical detail that
    /// goes in a report.
    pub fn fail(&self, plain: &str, detail: &str) {
        self.set("failed", plain, 0.0, false);
        self.state.lock().unwrap().detail = detail.to_string();
    }
    pub fn snapshot(&self) -> Value {
        let s = self.state.lock().unwrap();
        json!({"phase": s.phase, "message": s.message, "detail": s.detail, "progress": s.progress, "quickFirst": s.quick_first,
               "upgrade": {"phase": s.up_phase, "message": s.up_message, "progress": s.up_progress}})
    }
    /// A better model is in place: the page switches to it between turns (switchModel).
    pub fn offer(&self, p: PathBuf) {
        let mut s = self.state.lock().unwrap();
        s.full = Some(p); s.up_phase = "ready".into(); s.up_message.clear(); s.up_progress = 1.0;
    }
    /// The model to switch to now, once. A later one may be on its way behind it.
    pub fn take_offer(&self) -> Option<PathBuf> {
        let mut s = self.state.lock().unwrap();
        let p = s.full.take();
        if p.is_some() && s.up_phase == "ready" { s.up_phase.clear(); }
        p
    }
    /// Whether `p` is the model this computer keeps (not one standing in for it).
    pub fn is_final(&self, p: &Path) -> bool {
        self.expected.as_ref().map_or(true, |e| p.file_name().is_some_and(|n| n.to_string_lossy() == e.file))
    }

    /// What answers before the model this computer keeps is in place: the step (9B) if it's here
    /// already, else the small model, else (no small one to be had) the step, got first. Then the
    /// models to get behind it, best last.
    pub fn stand_in(&self) -> Option<(PathBuf, Vec<Expected>)> {
        let e = self.expected.clone()?;
        if let Some(p) = self.step.as_ref().and_then(|s| self.installed(s)) { return Some((p, vec![e])); }
        if let Some(p) = self.prepare_quick() { return Some((p, self.step.iter().cloned().chain([e]).collect())); }
        let s = self.step.clone()?;
        Some((self.prepare_one(&s, false)?, vec![e]))
    }

    /// A model that can be used now, without copying, or None.
    pub fn ready_model(&self) -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("SWPER_MODEL") { return Some(PathBuf::from(p)); }
        self.installed(self.expected.as_ref()?)
    }

    pub fn installed(&self, e: &Expected) -> Option<PathBuf> { installed_in(&self.dir, e) }

    /// A copy of the model already on this computer or a drive plugged into it, so a slow or
    /// missing internet connection isn't needed: a ".model" folder next to the app, or (Mac) on
    /// a mounted read-only volume, which is how swper's disk image carries it; or the model file
    /// itself in Downloads or at the top of a USB stick or other drive (copied there from any
    /// computer with a good connection). Only a file of exactly the pinned size is taken, and the
    /// copy is refused unless its SHA-256 matches too.
    pub fn find_source(&self, e: &Expected) -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        let mut places: Vec<PathBuf> = exe.ancestors().skip(1).take(4).map(|p| p.join(".model")).collect();
        places.extend(read_only_volumes().into_iter().map(|p| p.join(".model")));
        let home = crate::paths::home();
        places.push(home.join("Downloads"));
        for d in drives() { places.push(d.join(".model")); places.push(d.join("swper")); places.push(d); }
        first_of_size(places, e)
    }

    /// The small model, ready to use (copying it first if needed), or None.
    pub fn prepare_quick(&self) -> Option<PathBuf> {
        let q = self.quick.clone()?;
        if let Some(p) = self.installed(&q) { return Some(p); }
        if let Some(src) = self.find_source(&q) { return self.copy(&src, &q, false); }
        // A download with no model at hand: fetch the small one first (a third of the size), so
        // the first answer comes minutes sooner, then the full one behind it.
        let url = q.url.clone()?;
        if self.step.as_ref().or(self.expected.as_ref()).and_then(|e| self.find_source(e)).is_some() { return None; }
        self.state.lock().unwrap().quick_first = true;
        let r = loop {
            match self.download(&url, &q, false) {
                Download::Done(p) => break Some(p),
                Download::Failed => break None,   // prepare() tries the full model instead
                Download::Retry => std::thread::sleep(Duration::from_secs(5)),
            }
        };
        self.state.lock().unwrap().quick_first = false;
        r
    }

    /// Blocks until the full model is ready. Returns its path, or None after set("failed", ...).
    pub fn prepare(&self, background: bool) -> Option<PathBuf> {
        if let Some(p) = self.ready_model() { return Some(p); }
        let Some(e) = self.expected.clone() else {
            if background { self.set("failed", "swper couldn't find its AI model.", 0.0, true); }
            else { self.fail("swper couldn't find its AI model. Downloading swper again should fix this.", &format!("No model is pinned in this build. A .gguf model can go in {} or SWPER_MODEL.", self.dir.display())); }
            return None;
        };
        self.prepare_one(&e, background)
    }

    /// Blocks until `e` is installed (copying or downloading it). Its path, or None after set("failed", ...).
    pub fn prepare_one(&self, e: &Expected, background: bool) -> Option<PathBuf> {
        if let Some(p) = self.installed(e) { return Some(p); }
        let e = e.clone();
        loop {
            if let Some(src) = self.find_source(&e) {
                if let Some(p) = self.copy(&src, &e, background) { return Some(p); }
                if src.exists() { return None; }   // a real failure; a vanished disk image is waited for
                continue;
            }
            if let Some(url) = e.url.clone() {
                match self.download(&url, &e, background) {
                    Download::Done(p) => return Some(p),
                    Download::Failed => return None,
                    Download::Retry => { std::thread::sleep(Duration::from_secs(5)); continue; }
                }
            }
            self.set("waiting", if cfg!(target_os = "macos") {
                "swper needs one more file from its disk image. Double-click swper's disk image (the .dmg file, usually in Downloads) to open it again. swper will carry on by itself."
            } else { "swper can't find its model file and has no address to download it from. Put the file in Downloads or on a USB stick, and swper carries on by itself." }, 0.0, background);
            std::thread::sleep(Duration::from_secs(2));
        }
    }

    fn has_space(&self, e: &Expected, background: bool) -> bool {
        let need = e.bytes + 1_000_000_000;
        if free_bytes(&self.dir).map(|f| f >= need).unwrap_or(true) { return true; }
        self.set("failed", &format!("This computer is almost out of space. Free about {} GB (emptying the Trash or Recycle Bin often does it), then open swper again.",
            (need as f64 / 1e9).ceil()), 0.0, background);
        false
    }

    /// Moves a checked file into place, with its marker, after removing older models.
    fn install(&self, part: &Path, e: &Expected) -> std::io::Result<PathBuf> {
        let dest = self.dir.join(&e.file);
        self.remove_others(&[part.file_name().unwrap().to_string_lossy().to_string()], false);
        let _ = std::fs::remove_file(&dest);
        std::fs::rename(part, &dest)?;
        std::fs::write(marker_of(&dest), &e.sha256)?;
        Ok(dest)
    }

    /// Copies a model, hashing as it goes.
    pub fn copy(&self, source: &Path, e: &Expected, background: bool) -> Option<PathBuf> {
        let part = self.dir.join(format!(".{}.partial", e.file));
        let r = (|| -> Result<Option<PathBuf>, String> {
            std::fs::create_dir_all(&self.dir).map_err(|x| x.to_string())?;
            if !self.has_space(e, background) { return Ok(None); }
            let mut input = std::fs::File::open(source).map_err(|x| x.to_string())?;
            let mut output = std::fs::File::create(&part).map_err(|x| x.to_string())?;
            let (mut hash, mut done, mut buf) = (Sha256::new(), 0u64, vec![0u8; 8 << 20]);
            self.set("copying", "", 0.0, background);
            loop {
                let n = input.read(&mut buf).map_err(|x| x.to_string())?;
                if n == 0 { break; }
                hash.update(&buf[..n]);
                output.write_all(&buf[..n]).map_err(|x| x.to_string())?;
                done += n as u64;
                self.set("copying", "", done as f64 / e.bytes as f64, background);
            }
            output.sync_all().ok();
            if done != e.bytes || hex(&hash.finalize()) != e.sha256 {
                let _ = std::fs::remove_file(&part);
                self.set("failed", "swper's download is damaged. Please download swper again.", 0.0, background);
                return Ok(None);
            }
            Ok(Some(self.install(&part, e).map_err(|x| x.to_string())?))
        })();
        match r {
            Ok(p) => p,
            Err(msg) => {
                let _ = std::fs::remove_file(&part);
                if source.exists() { self.set("failed", &format!("swper could not copy its model: {msg}"), 0.0, background); }
                None
            }
        }
    }

    /// Downloads the model, hashing as it goes; resumes a partial download when the server allows.
    fn download(&self, url: &str, e: &Expected, background: bool) -> Download {
        if std::fs::create_dir_all(&self.dir).is_err() {
            self.set("failed", "swper could not make its models folder.", 0.0, background);
            return Download::Failed;
        }
        if !self.has_space(e, background) { return Download::Failed; }
        let part = self.dir.join(format!(".{}.download", e.file));
        match download_hashed(url, &part, |n| self.set("downloading", "", n as f64 / e.bytes as f64, background)) {
            Ok((sha, bytes)) => {
                if bytes != e.bytes || sha != e.sha256 {
                    let _ = std::fs::remove_file(&part);
                    self.set("failed", "Part of the download arrived damaged, so swper threw it away. Open swper again to try once more.", 0.0, background);
                    return Download::Failed;
                }
                match self.install(&part, e) {
                    Ok(p) => Download::Done(p),
                    Err(x) => { self.set("failed", &format!("swper could not save its model: {x}"), 0.0, background); Download::Failed }
                }
            }
            Err(msg) => {
                let _ = msg;
                self.set("waiting", &format!("swper needs the internet once to finish getting ready. It carries on by itself when this computer is back online, \
                    or when it finds its model file, {}, in Downloads or on a USB stick plugged into this computer.", e.file), 0.0, background);
                Download::Retry
            }
        }
    }

    /// Deletes everything in the models folder but the current models, their markers and `extra`.
    /// Only swper puts files there.
    pub fn remove_others(&self, extra: &[String], quick_too: bool) {
        let mut keep: Vec<String> = extra.to_vec();
        let stand_ins = if quick_too { [None, None] } else { [self.quick.as_ref(), self.step.as_ref()] };
        for e in [self.expected.as_ref()].into_iter().chain(stand_ins).flatten() {
            keep.extend([e.file.clone(), format!("{}.sha256", e.file), format!(".{}.partial", e.file), format!(".{}.download", e.file)]);
        }
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return };
        for f in rd.flatten() {
            if !keep.contains(&f.file_name().to_string_lossy().to_string()) {
                let p = f.path();
                let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
            }
        }
    }

    /// Once the model this computer keeps answers, the ones that stood in for it aren't needed,
    /// except the small one on a PC with a graphics card (keep): when another program holds much
    /// of the card, swper answers with it instead.
    pub fn remove_quick(&self, keep: bool) {
        if self.expected.as_ref().and_then(|e| self.installed(e)).is_none() { return }
        let small: Vec<String> = if keep { self.quick.iter().flat_map(|q| [q.file.clone(), format!("{}.sha256", q.file)]).collect() } else { vec![] };
        self.remove_others(&small, true);
    }
    /// The small model, if it's on disk and checked.
    pub fn quick_installed(&self) -> Option<PathBuf> { self.quick.as_ref().and_then(|q| self.installed(q)) }
}

fn marker_of(p: &Path) -> PathBuf { PathBuf::from(format!("{}.sha256", p.display())) }
fn size(p: &Path) -> Option<u64> { std::fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| m.len()) }
pub fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }

/// Streams url into file, appending to what an earlier try left when the server honors Range.
/// Returns the SHA-256 (hex) and size of the whole file.
pub fn download_hashed(url: &str, file: &Path, progress: impl Fn(u64)) -> Result<(String, u64), String> {
    let mut f = std::fs::OpenOptions::new().create(true).read(true).append(false).write(true).open(file).map_err(|x| x.to_string())?;
    // Re-hash what is already there, then carry on after it.
    let (mut hash, mut done, mut buf) = (Sha256::new(), 0u64, vec![0u8; 8 << 20]);
    loop { let n = f.read(&mut buf).map_err(|x| x.to_string())?; if n == 0 { break; } hash.update(&buf[..n]); done += n as u64; }
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_body(None).timeout_global(None).build().into();
    let mut req = agent.get(url);
    if done > 0 { req = req.header("Range", &format!("bytes={done}-")); }
    let mut resp = req.call().map_err(|x| x.to_string())?;
    let status = resp.status().as_u16();
    if status == 200 && done > 0 {
        // The server sent the whole file again: start over.
        f.set_len(0).map_err(|x| x.to_string())?;
        hash = Sha256::new(); done = 0;
    } else if status != 200 && status != 206 {
        return Err(format!("the download server answered {status}"));
    }
    f.seek(std::io::SeekFrom::Start(done)).map_err(|x| x.to_string())?;
    let mut body = resp.body_mut().as_reader();
    loop {
        let n = body.read(&mut buf).map_err(|x| x.to_string())?;
        if n == 0 { break; }
        f.write_all(&buf[..n]).map_err(|x| x.to_string())?;
        hash.update(&buf[..n]); done += n as u64; progress(done);
    }
    f.sync_all().ok();
    Ok((hex(&hash.finalize()), done))
}

/// Free bytes on the disk that holds dir (Unix: df). None when it can't tell.
fn free_bytes(dir: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        let mut d = dir.to_path_buf();
        while !d.exists() { if !d.pop() { return None; } }
        let out = no_window(&mut std::process::Command::new("df")).args(["-k", &d.to_string_lossy()]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        return text.lines().nth(1)?.split_whitespace().nth(3)?.parse::<u64>().ok().map(|k| k * 1024);
    }
    #[allow(unreachable_code)]
    { let _ = dir; None }
}

/// The first place holding the model file at exactly its pinned size.
fn first_of_size(places: Vec<PathBuf>, e: &Expected) -> Option<PathBuf> {
    places.into_iter().map(|p| p.join(&e.file)).find(|f| size(f) == Some(e.bytes))
}

/// Drives plugged into this computer (USB sticks, external disks): /Volumes on a Mac, the drive
/// letters other than C: on Windows, /media and /run/media on Linux.
fn drives() -> Vec<PathBuf> {
    let list = |d: &Path| std::fs::read_dir(d).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>()).unwrap_or_default();
    if cfg!(target_os = "macos") { return list(Path::new("/Volumes")); }
    if cfg!(windows) { return (b'D'..=b'Z').map(|c| PathBuf::from(format!("{}:\\", c as char))).filter(|p| p.exists()).collect(); }
    let user = std::env::var("USER").unwrap_or_default();
    let mut out = Vec::new();
    for base in ["/media".to_string(), format!("/media/{user}"), format!("/run/media/{user}")] { out.extend(list(Path::new(&base))); }
    out
}

/// Read-only volumes (Mac): a downloaded disk image always is one.
fn read_only_volumes() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let out = no_window(&mut std::process::Command::new("/sbin/mount")).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
        return out.lines().filter(|l| l.contains("read-only") && l.contains(" on /Volumes/"))
            .filter_map(|l| l.split(" on ").nth(1)?.split(" (").next().map(PathBuf::from)).collect();
    }
    #[allow(unreachable_code)]
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_brought_on_a_stick_is_found_by_its_exact_size() {
        let dir = std::env::temp_dir().join(format!("swper-src-{}", std::process::id()));
        let (a, b) = (dir.join("Downloads"), dir.join("USB"));
        std::fs::create_dir_all(&a).unwrap(); std::fs::create_dir_all(&b).unwrap();
        let e = Expected { file: "m.gguf".into(), bytes: 5, sha256: String::new(), url: None };
        assert_eq!(first_of_size(vec![a.clone(), b.clone()], &e), None);
        std::fs::write(a.join("m.gguf"), b"1234").unwrap();
        std::fs::write(b.join("m.gguf"), b"12345").unwrap();
        assert_eq!(first_of_size(vec![a.clone(), b.clone()], &e), Some(b.join("m.gguf")), "the wrong size is never taken");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_machine_gets_the_best_model_it_can_run() {
        let v: Value = serde_json::from_str(include_str!("../models.json")).unwrap();
        let list = v["models"].as_array().unwrap();
        let name = |i: Option<usize>| i.map(|i| list[i]["file"].as_str().unwrap().replace("Qwen_Qwen3.5-9B-", "").replace(".gguf", ""));
        // Macs: memory is shared, so the model follows the memory.
        assert_eq!(name(pick(list, true, 16, 0)).as_deref(), Some("Q6_K"));
        assert_eq!(name(pick(list, true, 24, 0)).as_deref(), Some("Q6_K"));
        assert_eq!(name(pick(list, true, 36, 0)).as_deref(), Some("Q8_0"));
        // Big machines: the 35B-A3B, behind the 9B that would fit without it.
        assert_eq!(name(pick(list, true, 48, 0)).as_deref(), Some("Q8_0"), "48 GB Macs keep the 9B");
        assert_eq!(name(pick(list, true, 64, 0)).as_deref(), Some("Qwen_Qwen3.5-35B-A3B-Q8_0"));
        assert_eq!(name(pick(list, true, 128, 0)).as_deref(), Some("Qwen_Qwen3.5-35B-A3B-Q8_0"));
        assert_eq!(name(step_for(list, true, 64, 0)).as_deref(), Some("Q8_0"));
        assert_eq!(name(pick(list, false, 64, 24)).as_deref(), Some("Qwen_Qwen3.5-35B-A3B-IQ4_XS"), "a 4090");
        assert_eq!(name(pick(list, false, 64, 32)).as_deref(), Some("Qwen_Qwen3.5-35B-A3B-Q5_K_M"), "a 5090");
        assert_eq!(name(pick(list, false, 128, 48)).as_deref(), Some("Qwen_Qwen3.5-35B-A3B-Q8_0"));
        assert_eq!(name(step_for(list, false, 64, 24)).as_deref(), Some("Q8_0"));
        assert_eq!(name(pick(list, false, 128, 0)).as_deref(), Some("Q4_K_M"), "no GPU: never a big one");
        for m in list.iter().filter(|m| m["big"] == true) { assert!(m["file"].as_str().unwrap().contains("35B-A3B")); }
        // PCs: the GPU's memory decides; without a big enough GPU, the CPU model.
        assert_eq!(name(pick(list, false, 32, 16)).as_deref(), Some("Q8_0"));
        assert_eq!(name(pick(list, false, 32, 12)).as_deref(), Some("Q6_K"));
        assert_eq!(name(pick(list, false, 16, 8)).as_deref(), Some("Q4_K_M"));
        assert!(name(pick(list, false, 16, 4)).unwrap().contains("4B"), "a 4 GB GPU holds the 4B, not the 9B");
        assert_eq!(name(pick(list, false, 64, 0)).as_deref(), Some("Q4_K_M"));
        // No floor: smaller machines get smaller models, and every machine gets one.
        let file = |i: Option<usize>| i.map(|i| list[i]["file"].as_str().unwrap().to_string()).unwrap();
        assert!(file(pick(list, true, 8, 0)).contains("4B"));
        assert!(file(pick(list, true, 15, 0)).contains("4B"));
        assert!(file(pick(list, true, 4, 0)).contains("2B"));
        assert!(file(pick(list, false, 8, 0)).contains("4B"));
        assert!(file(pick(list, false, 12, 0)).contains("4B"));
        assert!(file(pick(list, false, 4, 0)).contains("2B"));
        assert!(file(pick(list, false, 16, 6)).contains("4B"), "a 6 GB GPU holds the 4B");
        // Every pinned model is an https download with a full SHA-256.
        for m in list { let e = parse(m).unwrap(); assert!(e.url.is_some() && e.sha256.len() == 64 && e.bytes > 1 << 30); }
        // Context follows the same memory.
        assert_eq!(crate::server::context_for(true, 16, 0), 32_768);
        assert_eq!(crate::server::context_for(true, 8, 0), 8_192);
        assert_eq!(crate::server::context_for(false, 32, 16), 131_072);
        assert_eq!(crate::server::context_for(false, 64, 24), 65_536);
        assert_eq!(crate::server::context_for(false, 64, 32), 131_072);
        assert_eq!(crate::server::context_for(true, 64, 0), 131_072);
        assert_eq!(crate::server::context_for(true, 128, 0), 262_144);
        assert_eq!(crate::server::context_for(true, 48, 0), 262_144);
        assert_eq!(crate::server::context_for(false, 32, 8), 32_768);
    }

    #[test]
    fn a_big_model_comes_after_the_9b() {
        let list: Vec<Value> = serde_json::from_str(r#"[
            {"file": "big.gguf", "mac_gb": 64, "vram_gb": 24, "big": true},
            {"file": "9b.gguf", "mac_gb": 16, "vram_gb": 8},
            {"file": "4b.gguf", "mac_gb": 0, "vram_gb": 0, "cpu": true, "ram_gb": 0}]"#).unwrap();
        let f = |i: Option<usize>| i.map(|i| list[i]["file"].as_str().unwrap());
        assert_eq!(f(pick(&list, true, 64, 0)), Some("big.gguf"));
        assert_eq!(f(step_for(&list, true, 64, 0)), Some("9b.gguf"), "the 9B answers while the big one downloads");
        assert_eq!(f(step_for(&list, true, 32, 0)), None, "no big model, no step");
        assert_eq!(f(step_for(&list, false, 32, 24)), Some("9b.gguf"));
        assert_eq!(f(step_for(&list, false, 32, 16)), None);
        assert_eq!(f(step_for(&list, false, 64, 0)), None, "no GPU: the CPU model, never a big one");
    }

    fn fixture(name: &str, body: &[u8]) -> (Installer, Expected, PathBuf) {
        let root = std::env::temp_dir().join(format!("swper-install-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let e = Expected { file: "m.gguf".into(), bytes: body.len() as u64, sha256: hex(&Sha256::digest(body)), url: None };
        let src = root.join("source.gguf");
        std::fs::write(&src, body).unwrap();
        let mut i = Installer::new();
        i.dir = root.join("models");
        i.expected = Some(e.clone());
        i.quick = None;
        i.step = None;
        (i, e, src)
    }

    #[test]
    fn copies_checks_and_installs() {
        let (i, e, src) = fixture("ok", b"model bytes here");
        std::fs::create_dir_all(&i.dir).unwrap();
        std::fs::write(i.dir.join("old-model.gguf"), "old").unwrap();
        let p = i.copy(&src, &e, false).expect("installed");
        assert_eq!(std::fs::read(&p).unwrap(), b"model bytes here");
        assert_eq!(i.installed(&e), Some(p.clone()));
        assert!(!i.dir.join("old-model.gguf").exists(), "older models are removed");
        assert!(!i.dir.join(".m.gguf.partial").exists());
    }

    #[test]
    fn refuses_a_damaged_copy() {
        let (i, mut e, src) = fixture("bad", b"model bytes here");
        e.sha256 = "0".repeat(64);
        assert!(i.copy(&src, &e, false).is_none());
        assert_eq!(i.snapshot()["phase"], "failed");
        assert!(i.installed(&e).is_none());
        assert!(!i.dir.join("m.gguf").exists() && !i.dir.join(".m.gguf.partial").exists());
    }

    #[test]
    fn a_wrong_marker_is_not_installed() {
        let (i, e, src) = fixture("marker", b"abc");
        let p = i.copy(&src, &e, false).unwrap();
        std::fs::write(marker_of(&p), "nope").unwrap();
        assert!(i.installed(&e).is_none());
    }

    /// Downloads from a tiny local server that honors Range, after a first try was cut short.
    #[test]
    fn download_resumes_and_hashes() {
        let body: Vec<u8> = (0..200_000u32).map(|x| (x % 251) as u8).collect();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let served = body.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(1) {
                let mut s = stream.unwrap();
                let mut req = [0u8; 4096];
                let n = s.read(&mut req).unwrap();
                let head = String::from_utf8_lossy(&req[..n]).to_lowercase();
                let from: usize = head.lines().find(|l| l.starts_with("range: bytes="))
                    .and_then(|l| l["range: bytes=".len()..].trim_end_matches('-').trim().trim_end_matches('-').parse().ok()).unwrap_or(0);
                let rest = &served[from..];
                let status = if from > 0 { "206 Partial Content" } else { "200 OK" };
                let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", rest.len());
                let _ = s.write_all(rest);
            }
        });
        let file = std::env::temp_dir().join(format!("swper-dl-test-{}", std::process::id()));
        std::fs::write(&file, &body[..70_000]).unwrap();   // what an interrupted try left
        let (sha, bytes) = download_hashed(&format!("http://127.0.0.1:{port}/m.gguf"), &file, |_| {}).unwrap();
        assert_eq!(bytes, body.len() as u64);
        assert_eq!(sha, hex(&Sha256::digest(&body)));
        assert_eq!(std::fs::read(&file).unwrap(), body);
    }
}
