// swper desktop host (Tauri 2). The page in web/ calls `call(op, args)`; here that is the
// `swper` command, answering the same ops as AppDelegate in app/main.swift. See PORTING.md for
// what is ported so far.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ambient;
mod calendar;
mod chats;
mod custom;
mod devweb;
mod docs;
mod gmail;
mod improve;
mod indexer;
mod installer;
mod jobs;
mod menu;
mod outlook;
mod paths;
mod peers;
mod report;
mod personal;
mod server;
mod tools;
mod updater;
mod remote;
mod wifi;

use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;

pub struct Host {
    server: Mutex<server::ModelServer>,
    root: Mutex<Option<PathBuf>>,      // the open project folder
    installer: installer::Installer,
    quick: Mutex<bool>,                // answering with the small model while the full one arrives
    job: Mutex<Option<jobs::Job>>,     // the overnight job, if one is running
    improve: Mutex<Option<improve::Run>>,   // "Improve swper", if running (improve.rs)
}

fn config_json(host: &Host) -> Value {
    let mut sv = host.server.lock().unwrap();
    let running = sv.running();
    json!({
        "port": sv.port, "key": sv.key, "running": running, "log": sv.log.to_string_lossy(),
        "memoryGB": sv.hardware.memory_gb, "context": sv.context,
        "model": sv.model.as_ref().and_then(|m| m.file_stem()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        "quick": *host.quick.lock().unwrap(),
        // Using the model server another swper on this computer started (server.rs).
        "sharedModel": sv.shared.is_some(),
        // Which size of model this computer keeps (installer::pick): the page words its hints by it.
        "tier": host.installer.expected.as_ref().map(|e| if e.file.contains("-2B") { "tiny" } else if e.file.contains("-4B") { "small" } else { "full" }).unwrap_or(""),
        "version": env!("CARGO_PKG_VERSION"), "os": std::env::consts::OS,
        "canReport": report::issues_url().is_some(), "dev": devweb::dir().is_some(), "edition": improve::edition(), "host": "tauri",
        // Customize swper (custom.rs): running the person's own copy, where it is, what release it came from.
        "custom": custom::on(), "customDir": custom::dir().canonicalize().unwrap_or_else(|_| custom::dir()).to_string_lossy(), "customBase": custom::base(),
        "machine": MACHINE.lock().unwrap().clone(),
    })
}

/// Start-up, after the window is up (the page shows the progress): the model, copying or
/// downloading it first if needed. Like applicationDidFinishLaunching in app/main.swift.
fn start_up(app: AppHandle) {
    let host = app.state::<Host>();
    let inst = &host.installer;
    // Not a failure: this computer can't run swper yet. The page says so calmly, with no report button.
    if let Some(p) = host.server.lock().unwrap().hardware.problem.clone() { inst.set("unsupported", &p, 0.0, false); return; }
    // First launch with a small model at hand: answer with it now, get the full one behind it
    // (where a big model fits: the 9B, then the big one, each switched to between turns).
    if inst.ready_model().is_none() {
        if let Some((first, next)) = inst.stand_in() {
            let small = inst.quick.as_ref().is_some_and(|q| first.file_name().is_some_and(|n| n.to_string_lossy() == q.file));
            let port = {
                let mut sv = host.server.lock().unwrap();
                // Little context is enough, and less memory keeps the computer responsive meanwhile.
                if let Err(e) = sv.start(first, if small { 32_768 } else { 0 }, false) { engine_failed(inst, &e); return; }
                sv.port
            };
            *host.quick.lock().unwrap() = true;
            inst.set("ready", "", 1.0, false);
            if !server::wait_port_healthy(port, std::time::Duration::from_secs(120)) {   // the first answer comes first
                // CUDA stopped while loading: the same stand-in model on the default build.
                let mut sv = host.server.lock().unwrap();
                if !sv.running() && sv.give_up_cuda() {
                    let (model, ctx) = (sv.model.clone().unwrap_or_default(), sv.context);
                    if let Err(e) = sv.start(model, ctx, true) { drop(sv); engine_failed(inst, &e); return; }
                    let port = sv.port;
                    drop(sv);
                    server::wait_port_healthy(port, std::time::Duration::from_secs(120));
                }
            }
            for e in next {
                let Some(path) = inst.prepare_one(&e, true) else { return };
                inst.offer(path);
                if let Some(w) = app.get_webview_window("main") { let _ = w.eval("window.swperUpgradeReady && window.swperUpgradeReady()"); }
            }
            return;
        }
    }
    let Some(model) = inst.prepare(false) else { return };
    inst.remove_quick(keeps_quick(&host));   // left over if swper quit before switching last time
    index_and_start(&app, &host, model);
}

/// The model server couldn't start: plain words for the person, the error itself for a report.
fn engine_failed(inst: &installer::Installer, e: &str) {
    let plain = if e.contains("isn't where swper expects") { "swper's AI engine is missing from this copy, so it can't start. Downloading swper again should fix this." }
        else { "swper's AI engine couldn't start. Opening swper again often helps; if it doesn't, report it and we'll fix it." };
    inst.fail(plain, e);
}

/// What the machine indexer found and decided (indexer.rs), for the page's Environment panel.
static MACHINE: Mutex<Value> = Mutex::new(Value::Null);

/// Starts the model server the way the machine indexer plans it: the context that worked last
/// time (or the hardware's), the GPU fitted or not; a context too big to start is halved until it
/// starts; the first time on this machine and model, a short timed prompt measures the speed.
/// A PC with a graphics card keeps the small model, to answer with while another program holds
/// much of the card (see index_and_start). On a Mac, memory is shared and the case doesn't arise.
fn keeps_quick(host: &Host) -> bool { !cfg!(target_os = "macos") && host.server.lock().unwrap().hardware.vram_gb >= 8 }

fn index_and_start(app: &AppHandle, host: &Host, model: std::path::PathBuf) {
    let inst = &host.installer;
    // Another swper on this computer already runs this model: use it instead of loading it twice.
    if host.server.lock().unwrap().share(&model) {
        inst.set("ready", "", 1.0, false);
        *MACHINE.lock().unwrap() = indexer::Record::load().0;
        return;
    }
    let (memory, vram, hw_context) = { let sv = host.server.lock().unwrap(); (sv.hardware.memory_gb, sv.hardware.vram_gb, sv.hardware.context) };
    let machine = indexer::Machine::detect(memory, vram, server::vram_free_gb());
    let file = model.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let bytes = std::fs::metadata(&model).map(|m| m.len()).unwrap_or(0);
    let before = indexer::Record::load();
    let known = before.context_that_worked(&machine, &file);
    // What worked before wins only when it's smaller: it's what this machine taught swper.
    let mut plan = indexer::plan(&machine, &file, bytes, inst.best.as_deref(), known.map_or(hw_context, |k| k.min(hw_context)));
    // Another program holds so much of the graphics card that the full model would run mostly on
    // the processor (a few words a second). If the small model fits on the card whole, answer with
    // it at full speed, and go back to the full one once the card has room.
    if plan.busy {
        if let Some(q) = inst.quick_installed() {
            let qfile = q.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let qbytes = std::fs::metadata(&q).map(|m| m.len()).unwrap_or(0);
            let qplan = indexer::plan(&machine, &qfile, qbytes, None, 32_768);
            let started = !qplan.fit && { let mut sv = host.server.lock().unwrap(); sv.fit = false; sv.start(q, 32_768, false).is_ok() };
            if started {
                *host.quick.lock().unwrap() = true;
                inst.offer(model.clone());
                inst.set("ready", "", 1.0, false);
                let in_use = machine.vram_free_gb.map_or(0.0, |f| vram as f64 - f);
                let mut r = indexer::Record::new(&machine, &qfile, &qplan);
                r.0["gpuBusy"] = true.into();
                r.note(format!("Another program is using {in_use:.0} GB of the graphics memory, so swper answers with its smaller model ({}), fully on the graphics card. It goes back to {} once the memory is free.",
                               indexer::short(&qfile), indexer::short(&file)));
                *MACHINE.lock().unwrap() = r.0;   // not saved: machine.json describes the full model
                watch_for_room(app.clone(), machine, file, bytes, plan.context, qbytes);
                return;
            }
        }
    }
    let mut record = indexer::Record::new(&machine, &file, &plan);
    let mut first = true;
    let port = loop {
        let started = { let mut sv = host.server.lock().unwrap(); sv.fit = plan.fit; sv.start(model.clone(), plan.context, !first).map(|_| sv.port) };
        let port = match started { Ok(p) => p, Err(e) => { engine_failed(inst, &e); return; } };
        if first { inst.set("ready", "", 1.0, false); first = false; }
        // Ready, still loading after 5 minutes (leave it be), or stopped: then try less context.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(300);
        let mut stopped = false;
        while std::time::Instant::now() < until {
            if server::wait_port_healthy(port, std::time::Duration::from_secs(1)) { break; }
            if !host.server.lock().unwrap().running() { stopped = true; break; }
        }
        if !stopped { break port; }
        // The CUDA build stopped: the same plan on the default build before asking for less.
        if host.server.lock().unwrap().give_up_cuda() {
            record.note("The CUDA build stopped while loading here, so swper runs the model with the Vulkan build.".into());
            continue;
        }
        // It stopped while loading, usually for want of memory: try again with less context.
        let Some(smaller) = indexer::next_context(plan.context) else {
            inst.fail("swper's AI engine stopped while loading. This usually means the computer ran short of memory: close some apps, then open swper again.",
                      &format!("llama-server exited while loading {file} even with {}K of context.", plan.context / 1024));
            return };
        record.note(format!("The model server didn't start with {}K of context, so swper uses {}K here.", plan.context / 1024, smaller / 1024));
        plan.context = smaller;
        record.0["context"] = smaller.into();
    };
    let backend = host.server.lock().unwrap().backend.name();
    record.0["backend"] = backend.into();
    record.note(format!("llama.cpp's {backend} build runs the model."));
    // Measure once per machine, model, context and llama.cpp build, and keep that. A speed measured cold (0.1.0)
    // or on a busy GPU isn't typical, so it's measured again. The reasons are always today's plan.
    let prev = before.0.get("measured")
        .filter(|m| m.get("warm").is_some() && m.get("busy").and_then(|b| b.as_bool()) != Some(true))
        .filter(|_| known == Some(plan.context))
        .filter(|_| before.0.get("backend").and_then(|b| b.as_str()).unwrap_or("Vulkan") == backend || cfg!(target_os = "macos"))
        .and_then(|m| Some((m.get("promptPerSecond")?.as_f64()?, m.get("writePerSecond")?.as_f64()?)));
    match prev {
        Some((read, write)) if plan.busy => record.set_measured_when_free(read, write),
        Some((read, write)) => record.set_measured(read, write, false),
        None => {
            let key = host.server.lock().unwrap().key.clone();
            if let Some((read, write)) = indexer::measure(port, &key) { record.set_measured(read, write, plan.busy); }
        }
    }
    record.save();
    *MACHINE.lock().unwrap() = record.0;
}

/// Opens an http(s) address in the system's browser, without a shell.
fn open_in_browser(url: &str) -> Result<(), String> {
    let ok = (url.starts_with("https://") || url.starts_with("http://")) && url.len() < 4000
        && !url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '"');
    if !ok { return Err("swper only opens web addresses (http or https).".into()); }
    let mut cmd = if cfg!(target_os = "macos") { let mut c = std::process::Command::new("/usr/bin/open"); c.arg(url); c }
        else if cfg!(windows) { let mut c = std::process::Command::new("rundll32"); c.args(["url.dll,FileProtocolHandler", url]); c }
        else { let mut c = std::process::Command::new("xdg-open"); c.arg(url); c };
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    cmd.spawn().map(|_| ()).map_err(|e| format!("Could not open the browser: {e}"))
}

/// The window only ever shows swper's own page. A link or a redirect to anywhere else is stopped
/// here (the page offers to open web links in the browser instead).
fn own_page(url: &tauri::Url) -> bool {
    match url.scheme() {
        "tauri" | "about" => true,                                     // the page (macOS, Linux); about:blank
        "http" | "https" => url.host_str() == Some("tauri.localhost"),   // the page on Windows
        _ => false,
    }
}

// ---------- Improve swper: by hand, or every night (improve.rs) ----------
static NIGHTLY_NOTE: Mutex<String> = Mutex::new(String::new());   // why tonight's run is waiting, for the panel

fn nightly_for(root: &std::path::Path) -> bool {
    chats::pref_bool("improveNightly", false) && std::path::Path::new(&chats::pref_str("improveRepo")) == root
}

fn start_improve(host: &Host, root: &std::path::Path, runs: u32) -> Result<Value, String> {
    let mut slot = host.improve.lock().unwrap();
    if slot.as_mut().map(|r| r.running()).unwrap_or(false) { return Err("swper is already improving itself.".into()); }
    if host.job.lock().unwrap().is_some() { return Err("An overnight job is running. Let it finish first.".into()); }
    if *host.quick.lock().unwrap() { return Err("swper is answering with its smaller model right now. Improve it once it's back on the full model, so the scores are for the model you use.".into()); }
    let (url, key_file) = {
        let mut sv = host.server.lock().unwrap();
        if !sv.running() { return Err("The model isn't running. Quit and reopen swper, then try again.".into()); }
        (format!("http://127.0.0.1:{}", sv.port), sv.key_file())
    };
    *slot = Some(improve::Run::start(root, &url, &key_file, runs)?);
    Ok(improve::status(root, slot.as_mut()))
}

/// Every 10 minutes: start tonight's run if "Every night" is on and improve::nightly_wait allows.
/// From 10 pm until that run starts, on power, the computer is kept from idle sleep (the display
/// may still sleep; a closed laptop lid still sleeps it), or there'd be no one awake at 1 am.
fn nightly_improve(app: AppHandle) {
    let mut awake: Option<std::process::Child> = None;
    loop {
        std::thread::sleep(std::time::Duration::from_secs(600));
        let root = PathBuf::from(chats::pref_str("improveRepo"));
        let on = chats::pref_bool("improveNightly", false) && improve::available(&root);
        let now = jobs::stamp();
        let hour = now.get(9..11).and_then(|h| h.parse::<u32>().ok()).unwrap_or(12);
        let ran_today = improve::run_names(&root).iter().any(|r| r.starts_with(now.get(0..8).unwrap_or("-")));
        let want_awake = on && (hour >= 22 || (hour < 5 && !ran_today)) && !jobs::on_battery();
        if want_awake && awake.is_none() { awake = jobs::keep_awake(); }
        if !want_awake { if let Some(mut a) = awake.take() { let _ = a.kill(); let _ = a.wait(); } }
        if !chats::pref_bool("improveNightly", false) { continue; }
        if !improve::available(&root) { *NIGHTLY_NOTE.lock().unwrap() = "The swper checkout for nightly runs is gone".into(); continue; }
        let host = app.state::<Host>();
        if host.improve.lock().unwrap().as_mut().map(|r| r.running()).unwrap_or(false) { continue; }
        let wait = improve::nightly_wait(&jobs::stamp(), &improve::run_names(&root), jobs::on_battery(), &improve::kept_branches(&root));
        let note = match wait {
            Some(w) => w,
            None => match start_improve(&host, &root, 3) { Ok(_) => String::new(), Err(e) => format!("Tonight's run didn't start: {e}") },
        };
        *NIGHTLY_NOTE.lock().unwrap() = note;
    }
}

/// While the small model stands in for a busy graphics card: every 20 seconds, see whether the
/// full model would fit on the card again (counting what the small one gives back when it stops),
/// and if so ask the page to switch between turns.
fn watch_for_room(app: AppHandle, machine: indexer::Machine, file: String, bytes: u64, context: u32, quick_bytes: u64) {
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(20));
        if !*app.state::<Host>().quick.lock().unwrap() { return; }
        let Some(free) = server::vram_free_gb() else { continue };
        let freed = quick_bytes as f64 / 1e9 + 0.75;   // the small model and its 32K of context
        let m = indexer::Machine { vram_free_gb: Some(free + freed), ..machine.clone() };
        if !indexer::plan(&m, &file, bytes, None, context).fit {
            if let Some(w) = app.get_webview_window("main") { let _ = w.eval("window.swperUpgradeReady && window.swperUpgradeReady()"); }
        }
    });
}

/// What the Environment panel shows once the full model runs: today's plan, and the speed
/// measured before for this machine and model.
fn describe_full(host: &Host, model: &std::path::Path, context: u32) -> Value {
    let (memory, vram) = { let sv = host.server.lock().unwrap(); (sv.hardware.memory_gb, sv.hardware.vram_gb) };
    let machine = indexer::Machine::detect(memory, vram, server::vram_free_gb());
    let file = model.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let bytes = std::fs::metadata(model).map(|m| m.len()).unwrap_or(0);
    let plan = indexer::plan(&machine, &file, bytes, host.installer.best.as_deref(), context);
    let mut r = indexer::Record::new(&machine, &file, &plan);
    let before = indexer::Record::load();
    if before.0.get("model").and_then(|v| v.as_str()) == Some(file.as_str()) {
        if let Some(m) = before.0.get("measured").filter(|m| !m.is_null()) {
            if let (Some(a), Some(b)) = (m.get("promptPerSecond").and_then(|v| v.as_f64()), m.get("writePerSecond").and_then(|v| v.as_f64())) {
                r.set_measured(a, b, false);
            }
        }
    }
    r.0
}

/// From the small model to the full one, between turns. With memory to spare the full model
/// loads while the small one still answers; on 16 GB computers the small one stops first.
fn switch_to_full(app: &AppHandle) -> Result<Value, String> {
    let host = app.state::<Host>();
    if !*host.quick.lock().unwrap() { return Ok(config_json(&host)); }
    let Some(full) = host.installer.take_offer() else { return Ok(config_json(&host)) };
    // Both load at once only when there's room for both: in the GPU's memory on a PC with one.
    let overlap = {
        let sv = host.server.lock().unwrap();
        let gb = |p: Option<&std::path::Path>| p.and_then(|p| std::fs::metadata(p).ok()).map_or(0.0, |m| m.len() as f64 / 1e9);
        let room = if cfg!(target_os = "macos") || sv.hardware.vram_gb < 8 { sv.hardware.memory_gb as f64 * 0.7 } else { sv.hardware.vram_gb as f64 };
        gb(sv.model.as_deref()) + gb(Some(&full)) + 4.0 <= room
    };
    if !overlap { host.server.lock().unwrap().stop(); }
    let mut next = server::ModelServer::new();
    let shared = next.share(&full);
    if !shared { next.start(full.clone(), 0, false)?; }
    let mut healthy = next.wait_healthy(std::time::Duration::from_secs(180));
    if !healthy && !shared && !next.running() && next.give_up_cuda() {
        next.stop();
        next.start(full.clone(), 0, false)?;
        healthy = next.wait_healthy(std::time::Duration::from_secs(180));
    }
    if !healthy {
        let log = next.log.display().to_string();
        next.stop();
        return Err(format!("The full model did not start. Details are in {log}"));
    }
    let last = host.installer.is_final(&full);
    let mut old = std::mem::replace(&mut *host.server.lock().unwrap(), next);
    *host.quick.lock().unwrap() = !last;   // the 9B, with the big model still on its way
    if overlap { old.stop(); }
    if last { host.installer.remove_quick(keeps_quick(&host)); }
    let context = host.server.lock().unwrap().context;
    *MACHINE.lock().unwrap() = describe_full(&host, &full, context);
    Ok(config_json(&host))
}

fn s<'a>(a: &'a Value, k: &str) -> Option<&'a str> { a.get(k).and_then(|v| v.as_str()) }


fn project(p: &PathBuf) -> Value {
    json!({"path": p.to_string_lossy(), "name": p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()})
}

#[tauri::command]
async fn swper(app: AppHandle, host: State<'_, Host>, op: String, args: Option<Value>) -> Result<Value, String> {
    let a = args.unwrap_or(Value::Null);
    match op.as_str() {
        // ---- start-up and the model ----
        "status" => Ok(host.installer.snapshot()),
        "config" => Ok(config_json(&host)),
        // ---- your other computers (peers.rs) ----
        "peers" => Ok(tauri::async_runtime::spawn_blocking(peers::status).await.map_err(|e| e.to_string())?),
        "pairStart" => { let id = a.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            tauri::async_runtime::spawn_blocking(move || wifi::pair_start(&id)).await.map_err(|e| e.to_string())?.map(|n| json!({"name": n})) }
        "pairFinish" => { let code = a.get("code").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let name = tauri::async_runtime::spawn_blocking(move || wifi::pair_finish(&code)).await.map_err(|e| e.to_string())??;
            let app2 = app.clone();
            tauri::async_runtime::spawn_blocking(move || peers::look_pass(&app2)).await.map_err(|e| e.to_string())?;
            Ok(json!({"name": name})) }
        "pairDecline" => { wifi::decline(); Ok(json!(true)) }
        "forgetPaired" => { wifi::forget_all(); *peers::PEERS.helper.lock().unwrap() = None; Ok(json!(true)) }
        // ---- your phone as a remote (remote.rs): the page is the source of truth ----
        "remoteState" => { remote::MAILBOX.put_state(a); Ok(json!({"seen": remote::MAILBOX.seen_recently()})) }
        "remoteTake" => Ok(json!({"actions": remote::MAILBOX.take(), "seen": remote::MAILBOX.seen_recently()})),
        "setSharing" => { peers::set_sharing(a.get("on").and_then(|v| v.as_bool()).unwrap_or(true)); Ok(json!(true)) }
        "restartModel" => {
            let app2 = app.clone();
            tauri::async_runtime::spawn_blocking(move || app2.state::<Host>().server.lock().unwrap().restart())
                .await.map_err(|e| e.to_string())??;
            Ok(json!(true))
        }
        "switchModel" => {
            let app2 = app.clone();
            tauri::async_runtime::spawn_blocking(move || switch_to_full(&app2)).await.map_err(|e| e.to_string())?
        }
        "devBusy" => {
            if custom::page_dir().is_some() { devweb::set_busy(&app, &DEV, a.get("busy").and_then(|v| v.as_bool()).unwrap_or(false)); }
            Ok(json!(true))
        }

        // ---- the project folder ----
        "pickFolder" => {
            let picked = app.dialog().file().set_title("Choose a project folder. swper can read and change files only inside it.").blocking_pick_folder();
            let Some(fp) = picked else { return Ok(Value::Null) };
            let p = fp.into_path().map_err(|e| e.to_string())?.canonicalize().map_err(|e| e.to_string())?;
            chats::remember_project(&p);
            *host.root.lock().unwrap() = Some(p.clone());
            Ok(project(&p))
        }
        "reopenFolder" => {
            // Only a folder the person picked themselves (the page can't name any other folder).
            match chats::known_project(s(&a, "path").unwrap_or("")) {
                Some(p) => { chats::remember_project(&p); *host.root.lock().unwrap() = Some(p.clone()); Ok(project(&p)) }
                None => Ok(Value::Null),
            }
        }
        // The page started (custom.rs keeps this copy as the one that works); anything undone meanwhile.
        "pageReady" => { custom::page_ready(); Ok(json!({"undone": custom::take_undone()})) }
        "customize" => customize(&app, a.get("on").and_then(|v| v.as_bool()).unwrap_or(false)),
        "closeFolder" => { *host.root.lock().unwrap() = None; chats::forget_last_project(); Ok(json!(true)) }

        // The branch and the uncommitted changes of the open project, for the status row and panel.
        "projectInfo" => {
            let t = tools::Tools { root: host.root.lock().unwrap().clone(), low_priority: false };
            tauri::async_runtime::spawn_blocking(move || t.project_info()).await.map_err(|e| e.to_string())?
        }
        // ---- updates (signed with swper's own key; see updater.rs) ----
        "updateStatus" => Ok(UPDATER.get().map(|u| u.snapshot()).unwrap_or(json!({"state": "off"}))),
        "checkForUpdates" => {
            if let Some(u) = UPDATER.get() { std::thread::spawn(move || u.check(true)); }
            Ok(json!(true))
        }
        "relaunchToUpdate" => {
            if UPDATER.get().map(|u| u.install(true)).unwrap_or(false) {
                let app2 = app.clone();
                std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(300)); app2.exit(0); });
            }
            Ok(json!(true))
        }
        // ---- chats: the current one, history, transcripts ----
        "saveChat" => chats::save_chat(s(&a, "data").unwrap_or(""), s(&a, "id"), s(&a, "meta"), a.get("historyOnly").and_then(|v| v.as_bool()).unwrap_or(false)),
        // The quick bar and the menu-bar item (ambient.rs).
        "activity" => { ambient::activity(&app, &a); Ok(json!(true)) }
        "barSize" => { ambient::size_bar(&app, a.get("height").and_then(|v| v.as_f64()).unwrap_or(60.0)); Ok(json!(true)) }
        "barHide" => { ambient::hide_bar(&app); Ok(json!(true)) }
        "barOpen" => { ambient::open_in_main(&app, s(&a, "id").unwrap_or("")); Ok(json!(true)) }
        "barInfo" => Ok(json!({"shortcut": ambient::has_shortcut(&app)})),
        "loadChat" => Ok(chats::load_chat()),
        "listChats" => Ok(chats::list_chats()),
        "openChat" => Ok(chats::open_chat(s(&a, "id").unwrap_or(""))),
        "deleteChat" => chats::delete_chat(s(&a, "id").unwrap_or("")),
        "saveTranscript" => chats::save_transcript(s(&a, "id").unwrap_or(""), s(&a, "content").unwrap_or("")),

        // ---- copy, export, report, attach ----
        "copyText" => { app.clipboard().write_text(s(&a, "text").unwrap_or("").to_string()).map_err(|e| e.to_string())?; Ok(json!(true)) }
        "exportChat" => {
            let name = chats::safe_name(s(&a, "name").unwrap_or("chat.md"));
            let Some(fp) = app.dialog().file().set_file_name(&name).add_filter("Markdown", &["md"]).blocking_save_file() else { return Ok(Value::Null) };
            let p = fp.into_path().map_err(|e| e.to_string())?;
            std::fs::write(&p, s(&a, "content").unwrap_or("")).map_err(|e| e.to_string())?;
            Ok(json!(p.to_string_lossy()))
        }
        "saveReport" => {
            let p = paths::data_dir().join("reports").join(chats::safe_name(s(&a, "name").unwrap_or("report.md")));
            paths::write_private(&p, s(&a, "content").unwrap_or("")).map_err(|e| e.to_string())?;
            Ok(json!(p.to_string_lossy()))
        }
        "openIssue" => {
            let base = report::issues_url().ok_or("This copy of swper has no issue page to report to.")?;
            open_in_browser(&report::issue_link(&base, s(&a, "title").unwrap_or(""), s(&a, "body").unwrap_or("")))?;
            Ok(json!(true))
        }
        "reportStartup" => {
            let machine = MACHINE.lock().unwrap().get("machine").cloned().unwrap_or_else(|| {
                let sv = host.server.lock().unwrap(); indexer::Machine::detect(sv.hardware.memory_gb, sv.hardware.vram_gb, server::vram_free_gb()).to_json() });
            let (path, title, body) = report::startup(s(&a, "message").unwrap_or(""), s(&a, "detail").unwrap_or(""), &machine)?;
            let opened = match report::issues_url() { Some(base) => open_in_browser(&report::issue_link(&base, &title, &body)).is_ok(), None => false };
            Ok(json!({"path": report::redact(&path), "opened": opened}))
        }
        "pickDocument" => {
            let Some(fp) = app.dialog().file().set_title("Attach a document").blocking_pick_file() else { return Ok(Value::Null) };
            let p = fp.into_path().map_err(|e| e.to_string())?;
            let p2 = p.clone();
            let text = tauri::async_runtime::spawn_blocking(move || docs::text(&p2)).await.map_err(|e| e.to_string())??;
            Ok(json!({"name": p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), "text": text}))
        }

        // ---- connections, updates and personal data (phases 2 and 3) ----
        "connections" => Ok(json!({"gmail": PERSONAL.gmail.status()})),
        "cancelConnect" => { PERSONAL.gmail.cancel_connect(); Ok(json!(true)) }
        "connectGmail" | "disconnectGmail" => {
            let op2 = op.clone();
            let r = tauri::async_runtime::spawn_blocking(move || {
                if op2 == "connectGmail" { PERSONAL.gmail.connect() } else { Ok(PERSONAL.gmail.disconnect()) }
            }).await.map_err(|e| e.to_string())?;
            if op == "connectGmail" && r.is_ok() { if let Some(w) = app.get_webview_window("main") { let _ = w.set_focus(); } }
            r
        }
        // A yes/no question as a real system dialog. The web view's own confirm() answers yes
        // without showing anything in this app, so the page asks here instead.
        "ask" => {
            use tauri_plugin_dialog::{MessageDialogButtons, MessageDialogKind};
            let msg = s(&a, "message").unwrap_or("Are you sure?").to_string();
            let ok = s(&a, "ok").unwrap_or("OK").to_string();
            let r = app.dialog().message(msg).title("swper").kind(MessageDialogKind::Warning)
                .buttons(MessageDialogButtons::OkCancelCustom(ok, "Cancel".into())).blocking_show();
            Ok(json!(r))
        }
        "openLink" => {
            // A link from a reply or a document, after the person said yes (the page asks, with the
            // full address). Only http(s), handed to the system's browser, never opened in this window.
            let url = s(&a, "url").unwrap_or("").trim().to_string();
            open_in_browser(&url)?;
            Ok(json!(true))
        }
        "tell" => {
            use tauri_plugin_dialog::MessageDialogKind;
            let msg = s(&a, "message").unwrap_or("").chars().take(2000).collect::<String>();
            app.dialog().message(msg).title("swper").kind(MessageDialogKind::Info).show(|_| {});
            Ok(json!(true))
        }
        // ---- improving swper itself (improve.rs, tests/improve.cjs) ----
        "improveStatus" => {
            let root = host.root.lock().unwrap().clone();
            let mut slot = host.improve.lock().unwrap();
            Ok(match root {
                Some(r) => {
                    let mut v = improve::status(&r, slot.as_mut());
                    v["nightly"] = json!(nightly_for(&r));
                    v["nightlyNote"] = json!(NIGHTLY_NOTE.lock().unwrap().clone());
                    v
                }
                None => json!({"available": false, "running": false}),
            })
        }
        "improveStart" => {
            let root = host.root.lock().unwrap().clone().ok_or("Open a swper checkout as the project first.")?;
            start_improve(&host, &root, a.get("runs").and_then(|v| v.as_u64()).unwrap_or(3) as u32)
        }
        "improveNightly" => {
            let root = host.root.lock().unwrap().clone().ok_or("Open a swper checkout as the project first.")?;
            if !improve::available(&root) { return Err("This project isn't a swper checkout.".into()); }
            let on = a.get("on").and_then(|v| v.as_bool()).unwrap_or(false);
            chats::set_pref_bool("improveNightly", on);
            if on { chats::set_pref_str("improveRepo", &root.to_string_lossy()); }
            *NIGHTLY_NOTE.lock().unwrap() = String::new();
            Ok(json!(nightly_for(&root)))
        }
        "improveStop" => {
            if let Some(mut r) = host.improve.lock().unwrap().take() { r.stop(); }
            Ok(json!(true))
        }
        // ---- overnight jobs ----
        "jobStart" => {
            if host.job.lock().unwrap().is_some() { return Err("An overnight job is already running.".into()); }
            let root = host.root.lock().unwrap().clone().ok_or("Open a project folder first.")?;
            let allowed: Vec<String> = a.get("allowed").and_then(|v| v.as_array())
                .map(|v| v.iter().filter_map(|x| x.as_str()).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).take(20).collect()).unwrap_or_default();
            let app2 = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let mut job = jobs::Job::start(&root)?;
                job.allowed = allowed;
                let summary = job.summary();
                *app2.state::<Host>().job.lock().unwrap() = Some(job);
                Ok(summary)
            }).await.map_err(|e| e.to_string())?
        }
        "jobFinish" | "jobDiff" | "jobClose" => {
            let app2 = app.clone();
            tauri::async_runtime::spawn_blocking(move || -> Result<Value, String> {
                let host = app2.state::<Host>();
                let mut slot = host.job.lock().unwrap();
                match op.as_str() {
                    "jobFinish" => {
                        let r = slot.as_mut().ok_or("No overnight job is running.")?.finish(s(&a, "task").unwrap_or(""), s(&a, "report").unwrap_or(""));
                        if let Some(w) = app2.get_webview_window("main") { let _ = w.request_user_attention(Some(tauri::UserAttentionType::Informational)); }
                        Ok(r)
                    }
                    "jobDiff" => Ok(json!(slot.as_ref().ok_or("No overnight job.")?.diff())),
                    _ => Ok(match slot.take() { Some(mut j) => j.close(a.get("keep").and_then(|v| v.as_bool()).unwrap_or(true)), None => json!(true) }),
                }
            }).await.map_err(|e| e.to_string())?
        }
        // ---- the person's own files and mail (read-only; see personal.rs) ----
        "foundFile" => {
            let a2 = a.clone();
            tauri::async_runtime::spawn_blocking(move || PERSONAL.found_file(s(&a2, "path").unwrap_or(""), s(&a2, "action").unwrap_or("")))
                .await.map_err(|e| e.to_string())?
        }
        "findMyFiles" | "readFoundFile" | "searchMail" | "readMail" => {
            let (op2, a2) = (op.clone(), a.clone());
            tauri::async_runtime::spawn_blocking(move || {
                let p = &*PERSONAL;
                let n = |k: &str, d: u64| a2.get(k).and_then(|v| v.as_u64()).unwrap_or(d);
                match op2.as_str() {
                    "findMyFiles" => p.find_files(s(&a2, "query").unwrap_or(""), s(&a2, "type").unwrap_or(""), n("limit", 15) as usize),
                    "readFoundFile" => p.read_found(s(&a2, "path").unwrap_or("")).map(Value::from),
                    "searchMail" => p.search_mail(s(&a2, "query").unwrap_or(""), n("limit", 15) as usize, n("days", 0)),
                    _ => {
                        let id = match a2.get("id") { Some(Value::String(x)) => x.clone(), Some(v) => v.to_string(), None => String::new() };
                        p.read_mail(&id)
                    }
                }
            }).await.map_err(|e| e.to_string())?
        }
        "calendar" => {
            let a2 = a.clone();
            tauri::async_runtime::spawn_blocking(move || calendar::events(s(&a2, "from").unwrap_or(""), s(&a2, "to").unwrap_or(""), s(&a2, "query").unwrap_or("")))
                .await.map_err(|e| e.to_string())?
        }

        // ---- project tools, off the main thread ----
        "list" | "read" | "write" | "search" | "find" | "git" | "run" | "checkpoint" | "checkpointRestore" => {
            // Tools of the overnight job (its worktree, low priority) when the page says job: true.
            let t = if a.get("job").and_then(|v| v.as_bool()) == Some(true) {
                let j = host.job.lock().unwrap();
                let j = j.as_ref().ok_or("No overnight job is running.")?;
                // Nobody is watching an overnight job: the host checks its commands itself.
                if op == "run" { jobs::check_command(s(&a, "command").unwrap_or(""), &j.allowed)?; }
                tools::Tools { root: j.tools.root.clone(), low_priority: true }
            } else { tools::Tools { root: host.root.lock().unwrap().clone(), low_priority: false } };
            tauri::async_runtime::spawn_blocking(move || -> Result<Value, String> {
                match op.as_str() {
                    "list" => Ok(json!(t.list(s(&a, "path"), a.get("depth").and_then(|v| v.as_i64()).unwrap_or(2))?)),
                    "read" => Ok(json!(t.read(s(&a, "path").unwrap_or(""))?)),
                    "write" => Ok(json!(t.write(s(&a, "path").unwrap_or(""), s(&a, "content").unwrap_or(""))?)),
                    "search" => Ok(json!(t.search(s(&a, "pattern").unwrap_or(""), s(&a, "path"), s(&a, "glob").unwrap_or(""),
                                                  a.get("ignoreCase").and_then(|v| v.as_bool()).unwrap_or(false))?)),
                    "find" => Ok(json!(t.find(s(&a, "pattern").unwrap_or(""), s(&a, "path"))?)),
                    "git" => {
                        let args: Vec<String> = a.get("args").and_then(|v| v.as_array())
                            .map(|v| v.iter().map(|x| x.as_str().map(String::from).unwrap_or_else(|| x.to_string())).collect()).unwrap_or_default();
                        t.git_tool(s(&a, "command").unwrap_or(""), &args)
                    }
                    "checkpoint" => t.checkpoint(s(&a, "label").unwrap_or("A check passed")),
                    "checkpointRestore" => t.checkpoint_restore(s(&a, "id").unwrap_or("")),
                    // A project check the page ran without asking: always in the sandbox.
                    _ if a.get("sandbox").and_then(|v| v.as_bool()) == Some(true) => t.run_sandboxed(s(&a, "command").unwrap_or(""), a.get("timeout").and_then(|v| v.as_f64()).unwrap_or(120.0)),
                    _ => t.run(s(&a, "command").unwrap_or(""), a.get("timeout").and_then(|v| v.as_f64()).unwrap_or(120.0)),
                }
            }).await.map_err(|e| e.to_string())?
        }
        _ => Err(format!("unknown op {op}")),
    }
}

pub static PERSONAL: std::sync::LazyLock<personal::Personal> = std::sync::LazyLock::new(Default::default);
static UPDATER: std::sync::OnceLock<updater::Updater> = std::sync::OnceLock::new();
static DEV: std::sync::LazyLock<Mutex<devweb::DevState>> = std::sync::LazyLock::new(Default::default);

/// The person's own copy reloads when it changes, like development (once per launch).
fn watch_custom(app: &AppHandle) {
    static WATCHING: std::sync::Once = std::sync::Once::new();
    let app = app.clone();
    WATCHING.call_once(move || { custom::reloading(); custom::watchdog(app.clone()); devweb::watch(app, custom::web_dir(), &DEV); });
}

/// Customize swper on or off. On opens the copy as the project. The page reloads after either.
pub fn customize(app: &AppHandle, on: bool) -> Result<Value, String> {
    let b = custom::built_in().ok_or("swper's own files aren't available.")?;
    custom::set(on, b, &app.package_info().version.to_string())?;
    // The menu's check mark follows, whichever way it was turned.
    if let Some(tauri::menu::MenuItemKind::Check(c)) = app.menu().and_then(|m| m.get("devMode")) { let _ = c.set_checked(custom::on()); }
    if !on { return Ok(json!({"custom": false})); }
    watch_custom(app);
    let p = custom::dir().canonicalize().map_err(|e| e.to_string())?;
    chats::remember_project(&p);
    *app.state::<Host>().root.lock().unwrap() = Some(p.clone());
    Ok(json!({"custom": true, "project": project(&p)}))
}

/// Mac and Linux: a stop signal (kill, Ctrl-C, a closed terminal) quits swper the normal way,
/// so the model server stops with it instead of keeping its memory. The handler only writes a
/// byte to a pipe (all a signal handler may safely do); a thread reads it and quits. Handlers,
/// unlike a blocked signal mask, are reset in the programs swper starts, so they still stop normally.
#[cfg(unix)]
fn quit_on_stop_signals() {
    static PIPE_WRITE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
    extern "C" fn on_signal(_: libc::c_int) {
        let fd = PIPE_WRITE.load(std::sync::atomic::Ordering::Relaxed);
        if fd >= 0 { unsafe { libc::write(fd, [1u8].as_ptr().cast(), 1); } }
    }
    unsafe {
        let mut fds = [0; 2];
        if libc::pipe(fds.as_mut_ptr()) != 0 { return; }
        for fd in fds { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC); }
        PIPE_WRITE.store(fds[1], std::sync::atomic::Ordering::Relaxed);
        let read_fd = fds[0];
        std::thread::spawn(move || {
            let mut b = [0u8; 1];
            while libc::read(read_fd, b.as_mut_ptr().cast(), 1) < 0 {}   // retry if interrupted
            match STOP_APP.get() {
                Some(app) => app.exit(0),   // runs RunEvent::Exit, which stops the model server
                None => std::process::exit(0),   // nothing started yet
            }
        });
        let mut act: libc::sigaction = std::mem::zeroed();
        act.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
        act.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut act.sa_mask);
        for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] { libc::sigaction(sig, &act, std::ptr::null_mut()); }
    }
}
#[cfg(unix)]
static STOP_APP: std::sync::OnceLock<tauri::AppHandle> = std::sync::OnceLock::new();

fn main() {
    #[cfg(unix)]
    quit_on_stop_signals();
    let mut context = tauri::generate_context!();
    // The page comes from disk when there is a folder for it: SWPER_WEB (development) or the
    // person's own copy (Customize swper, custom.rs); otherwise from the app. Decided per request.
    custom::load();
    let built_in = context.set_assets(Box::new(devweb::NoAssets));
    custom::keep_built_in(built_in);
    context.set_assets(Box::new(custom::PageAssets));
    let host = Host { server: Mutex::new(server::ModelServer::new()), root: Mutex::new(None),
                      installer: installer::Installer::new(), quick: Mutex::new(false), job: Mutex::new(None), improve: Mutex::new(None) };
    let app = tauri::Builder::default()
        .plugin(tauri::plugin::Builder::<tauri::Wry>::new("own-page").on_navigation(|_, url| own_page(url)).build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(host)
        .invoke_handler(tauri::generate_handler![swper])
        .on_menu_event(menu::on_event)
        .on_window_event(|w, e| {
            // Closing the main window: hidden while there's a way back (ambient.rs), otherwise quit,
            // since the hidden quick bar would keep swper running unseen.
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                if w.label() != "main" { return; }
                if ambient::keeps_running(w.app_handle()) { api.prevent_close(); let _ = w.hide(); } else { w.app_handle().exit(0); }
            }
        })
        .setup(|app| {
            #[cfg(unix)]
            let _ = STOP_APP.set(app.handle().clone());
            let h = app.handle().clone();
            std::thread::spawn(move || start_up(h));
            let h2 = app.handle().clone();
            std::thread::spawn(move || nightly_improve(h2));
            peers::start(app.handle());
            ambient::setup(app.handle());
            let u = UPDATER.get_or_init(|| updater::Updater::new(&app.package_info().version.to_string(), &app.config().identifier));
            u.start(app.handle().clone());
            if cfg!(target_os = "macos") { app.set_menu(menu::build(app.handle(), u.automatic())?)?; }
            if let Some(dir) = devweb::dir() {
                if let Some(w) = app.get_webview_window("main") {
                    let name = dir.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let _ = w.set_title(&format!("swper (dev: {name})"));
                }
                devweb::watch(app.handle().clone(), dir, &DEV);
            } else if custom::on() { watch_custom(app.handle()); }
            Ok(())
        })
        .build(context)
        .expect("swper failed to start");
    app.run(|app, event| {
        match event {
            tauri::RunEvent::Exit => app.state::<Host>().server.lock().unwrap().stop(),   // never leave the model server running
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => ambient::show_main(app),   // the Dock icon brings the window back
            _ => {}
        }
    });
}

#[cfg(test)]
mod link_tests {
    use super::own_page;
    #[test]
    fn the_window_stays_on_swpers_page() {
        let u = |s: &str| tauri::Url::parse(s).unwrap();
        assert!(own_page(&u("tauri://localhost/index.html")));
        assert!(own_page(&u("http://tauri.localhost/index.html")));
        assert!(own_page(&u("about:blank")));
        for bad in ["https://example.invalid/?d=secret", "http://localhost:8123/", "http://127.0.0.1:8123/v1/models", "file:///etc/passwd", "javascript:alert(1)", "https://tauri.localhost.example.invalid/"] {
            assert!(!own_page(&u(bad)), "{bad}");
        }
        assert!(super::open_in_browser("file:///etc/passwd").is_err());
        assert!(super::open_in_browser("https://a.invalid/x y").is_err());
    }
}
