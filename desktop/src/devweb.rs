// Dev mode (SWPER_WEB set to a web/ folder): the page is read from that folder instead of the
// copy built into the app, and reloads when a file in it changes. A stylesheet change swaps the
// CSS in place; any other change saves the chat and reloads. While swper is working (the page
// says so with devBusy) reloads wait, so a change never cuts a reply or an overnight job short.
// A port of WebWatcher and setDevBusy in app/main.swift.
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use tauri::utils::assets::{AssetKey, AssetsIter, CspHash};
use tauri::{AppHandle, Assets, Manager, Runtime};

pub fn dir() -> Option<PathBuf> {
    std::env::var_os("SWPER_WEB").map(PathBuf::from).filter(|d| d.join("index.html").is_file())
}

/// Serves the page from the folder, falling back to the built-in copy.
pub struct DiskAssets<R: Runtime> { pub dir: PathBuf, pub built_in: Box<dyn Assets<R>> }

impl<R: Runtime> Assets<R> for DiskAssets<R> {
    fn get(&self, key: &AssetKey) -> Option<Cow<'_, [u8]>> {
        let rel = key.as_ref().trim_start_matches('/');
        let p = self.dir.join(rel);
        // Only files inside the folder.
        if !rel.split(['/', '\\']).any(|s| s == "..") {
            if let Ok(b) = std::fs::read(&p) { return Some(Cow::Owned(b)); }
        }
        self.built_in.get(key)
    }
    fn iter(&self) -> Box<AssetsIter<'_>> { self.built_in.iter() }
    fn csp_hashes(&self, html_path: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> { self.built_in.csp_hashes(html_path) }
}

/// Stands in for a moment while the built-in assets are wrapped.
pub struct NoAssets;
impl<R: Runtime> Assets<R> for NoAssets {
    fn get(&self, _: &AssetKey) -> Option<Cow<'_, [u8]>> { None }
    fn iter(&self) -> Box<AssetsIter<'_>> { Box::new(std::iter::empty()) }
    fn csp_hashes(&self, _: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> { Box::new(std::iter::empty()) }
}

#[derive(Default)]
pub struct DevState { pub busy: bool, pending: BTreeSet<String> }

fn busy_file() -> Option<PathBuf> { std::env::var_os("SWPER_DEV_BUSY_FILE").map(PathBuf::from) }

fn reload<R: Runtime>(app: &AppHandle<R>) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.eval("window.swperBeforeReload && window.swperBeforeReload(); location.reload()");
    }
}

/// The page says whether swper is working; a held reload happens once it isn't.
pub fn set_busy<R: Runtime>(app: &AppHandle<R>, state: &Mutex<DevState>, busy: bool) {
    let pending = {
        let mut s = state.lock().unwrap();
        s.busy = busy;
        if busy { None } else { Some(std::mem::take(&mut s.pending)) }
    };
    if let Some(f) = busy_file() {
        let _ = if busy { std::fs::write(&f, "busy\n") } else { std::fs::remove_file(&f) };
    }
    if pending.map(|p| !p.is_empty()).unwrap_or(false) { reload(app); }
}

fn scan(dir: &PathBuf) -> HashMap<String, SystemTime> {
    std::fs::read_dir(dir).map(|rd| rd.flatten().filter_map(|e| {
        let n = e.file_name().to_string_lossy().to_string();
        let ext = n.rsplit('.').next().unwrap_or("");
        if !["js", "css", "html"].contains(&ext) { return None; }
        Some((n, e.metadata().ok()?.modified().ok()?))
    }).collect()).unwrap_or_default()
}

/// Watches the folder (a light poll, like the Mac app) and reloads or holds as above.
pub fn watch<R: Runtime>(app: AppHandle<R>, dir: PathBuf, state: &'static Mutex<DevState>) {
    set_busy(&app, state, false);
    std::thread::spawn(move || {
        let mut stamps = scan(&dir);
        loop {
            std::thread::sleep(Duration::from_millis(400));
            let now = scan(&dir);
            let mut changed: Vec<String> = now.keys().chain(stamps.keys()).filter(|k| now.get(*k) != stamps.get(*k)).cloned().collect();
            changed.sort(); changed.dedup();
            stamps = now;
            if changed.is_empty() { continue; }
            let css_only = changed.iter().all(|n| n.ends_with(".css"));
            let Some(w) = app.get_webview_window("main") else { continue };
            let mut s = state.lock().unwrap();
            if css_only && !s.busy {
                eprintln!("swper dev: {} changed, swapping styles", changed.join(", "));
                let _ = w.eval("document.querySelectorAll('link[rel=stylesheet]').forEach(l => { l.href = l.href.split('?')[0] + '?' + Date.now(); })");
            } else if s.busy {
                if s.pending.is_empty() { eprintln!("swper dev: {} changed, reloading when swper is idle", changed.join(", ")); }
                s.pending.extend(changed);
                let list = s.pending.iter().cloned().collect::<Vec<_>>().join(", ");
                let _ = w.eval(&format!("window.swperReloadPending && window.swperReloadPending({})", serde_json::to_string(&list).unwrap()));
            } else {
                drop(s);
                eprintln!("swper dev: {} changed, reloading", changed.join(", "));
                reload(&app);
            }
        }
    });
}
