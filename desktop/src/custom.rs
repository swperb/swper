// "Customize swper": the person's own copy of swper's harness (the page: web/agent.js holds the
// prompt and tools, app.js the app, plus index.html and style.css), in swper's data folder.
// Turned on, the app runs that copy instead of the built-in one and reloads when it changes, so
// swper can change itself when its owner asks. "Back to release" turns it off; the copy is kept.
//
// The official release doesn't change this way: it changes only through reviewed, tested updates.
// Only the person turns this on (the page's button or the menu, never a tool the model can call),
// and in the copy every edit swper makes asks them first (web/app.js).
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::utils::assets::{AssetKey, AssetsIter, CspHash};
use tauri::{Assets, Runtime};

static ON: AtomicBool = AtomicBool::new(false);
const PREF: &str = "customWeb";

/// The custom copy: a project folder, with the page in web/.
pub fn dir() -> PathBuf { crate::paths::data_dir().join("custom") }
pub fn web_dir() -> PathBuf { dir().join("web") }
pub fn exists() -> bool { exists_at(&dir()) }
fn exists_at(root: &Path) -> bool { root.join("web/index.html").is_file() && root.join("web/agent.js").is_file() }
pub fn on() -> bool { ON.load(Ordering::Relaxed) }
/// The release the copy started from (or was last brought up to).
pub fn base() -> String { std::fs::read_to_string(dir().join("BASE_VERSION")).map(|s| s.trim().to_string()).unwrap_or_default() }

/// At launch: on if the person left it on and the copy is still there.
pub fn load() { ON.store(crate::chats::pref_bool(PREF, false) && exists(), Ordering::Relaxed); }

/// Where the page comes from: SWPER_WEB (development), else the custom copy when on.
pub fn page_dir() -> Option<PathBuf> {
    crate::devweb::dir().or_else(|| if on() { Some(web_dir()) } else { None })
}

const README: &str = "# Your copy of swper\n\n\
This folder is your own version of swper's harness. While \"Customize swper\" is on, swper runs\n\
this copy instead of the one built into the app, and reloads when a file here changes.\n\n\
- `web/agent.js`: swper's instructions (`systemPrompt`) and tools (`CODER_TOOLS`), and how it uses them\n\
- `web/app.js`, `web/index.html`, `web/style.css`: the app's window\n\n\
Ask swper to change itself with this folder open as the project; it asks before each edit.\n\
\"Back to release\" (in swper's side panel or the swper menu) returns to the built-in copy;\n\
this folder stays, and turning Customize on again picks it up.\n\n\
Nothing here leaves this computer. To suggest a change for everyone, open a pull request at\n\
https://github.com/swperb/swper: the release changes only after review and testing.\n";

/// Makes the copy from the built-in page, once. `built_in` lists and reads the app's own files.
pub fn create<R: Runtime>(built_in: &dyn Assets<R>, version: &str) -> Result<(), String> { create_at(&dir(), built_in, version) }
fn create_at<R: Runtime>(root: &Path, built_in: &dyn Assets<R>, version: &str) -> Result<(), String> {
    if exists_at(root) { return Ok(()); }
    let web = root.join("web");
    std::fs::create_dir_all(&web).map_err(|e| e.to_string())?;
    let keys: Vec<String> = built_in.iter().map(|(k, _)| k.to_string()).collect();
    let mut n = 0;
    for k in keys {
        let rel = k.trim_start_matches('/');
        if rel.is_empty() || rel.split(['/', '\\']).any(|s| s == ".." || s.is_empty()) { continue; }
        let Some(bytes) = built_in.get(&AssetKey::from(k.as_str())) else { continue };
        let p = web.join(rel);
        if let Some(d) = p.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
        std::fs::write(&p, &bytes).map_err(|e| e.to_string())?;
        n += 1;
    }
    if n == 0 || !exists_at(root) { return Err("Couldn't copy swper's own files.".into()); }
    std::fs::write(root.join("README.md"), README).map_err(|e| e.to_string())?;
    std::fs::write(root.join("BASE_VERSION"), format!("{version}\n")).map_err(|e| e.to_string())?;
    git_init(root, version);
    Ok(())
}

/// A git history for the copy, so each change can be seen and undone. Skipped where git isn't set
/// up (on a Mac without the developer tools, /usr/bin/git would pop up an installer instead).
fn git_init(root: &Path, version: &str) {
    if cfg!(target_os = "macos") && !crate::proc::no_window(&mut std::process::Command::new("xcode-select")).arg("-p").output().map(|o| o.status.success()).unwrap_or(false) { return; }
    let git = |args: &[&str]| crate::proc::no_window(&mut std::process::Command::new("git")).args(args).current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1").output().map(|o| o.status.success()).unwrap_or(false);
    if !git(&["init", "-q"]) { return; }
    let _ = git(&["add", "-A"]);
    let msg = format!("swper {version}, as released");
    let _ = git(&["-c", "user.name=swper", "-c", "user.email=swper@localhost", "commit", "-q", "-m", &msg]);
}

/// Turns the copy on or off and remembers it. On makes the copy first if needed.
pub fn set<R: Runtime>(on: bool, built_in: &dyn Assets<R>, version: &str) -> Result<(), String> {
    if on { create(built_in, version)?; }
    crate::chats::set_pref_bool(PREF, on);
    ON.store(on && exists(), Ordering::Relaxed);
    Ok(())
}

// ---------- a change that keeps swper from starting is undone by itself ----------
// When the page comes up (it says so with pageReady) the copy is saved as the last version that
// worked. If after a reload it doesn't come up within a while, that version is put back, the
// broken files are kept aside in custom/broken/<time>/, and the page says what happened.
const START_WAIT: Duration = Duration::from_secs(30);
static RELOADED: Mutex<Option<Instant>> = Mutex::new(None);
static UNDONE: Mutex<String> = Mutex::new(String::new());
fn good_dir() -> PathBuf { dir().join(".last-good") }

/// The page is about to load again (devweb::reload, the page's own reloads, the launch).
pub fn reloading() { *RELOADED.lock().unwrap() = Some(Instant::now()); }

/// The page started: this copy works, so it's the one to go back to.
pub fn page_ready() {
    *RELOADED.lock().unwrap() = None;
    if on() { let _ = copy_tree(&web_dir(), &good_dir()); }
}

/// What was undone since the page last asked (once), for its notice.
pub fn take_undone() -> String { std::mem::take(&mut *UNDONE.lock().unwrap()) }

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    let _ = std::fs::remove_dir_all(to);
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let p = e.path();
        if p.is_dir() { copy_tree(&p, &to.join(e.file_name()))?; } else { std::fs::copy(&p, to.join(e.file_name()))?; }
    }
    Ok(())
}

/// Puts the last working copy back. The broken one goes to broken/<when>/. True if it did.
fn undo_at(root: &Path, when: &str) -> bool {
    let (web, good) = (root.join("web"), root.join(".last-good"));
    if !good.join("index.html").is_file() { return false; }
    let aside = root.join("broken").join(when);
    if copy_tree(&web, &aside).is_err() || copy_tree(&good, &web).is_err() { return false; }
    true
}

/// Checks every few seconds; started with the copy's file watcher.
pub fn watchdog<R: Runtime>(app: tauri::AppHandle<R>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(3));
        let late = RELOADED.lock().unwrap().is_some_and(|t| t.elapsed() > START_WAIT);
        if !late || !on() { continue; }
        *RELOADED.lock().unwrap() = None;
        let when = crate::jobs::stamp();
        if undo_at(&dir(), &when) {
            *UNDONE.lock().unwrap() = format!("Your last change kept swper from starting, so it was undone. The changed files are kept in {}.", dir().join("broken").join(&when).display());
            eprintln!("swper: the custom copy didn't start; put back the last version that worked");
            crate::devweb::reload(&app);
        }
    });
}

static BUILT_IN: OnceLock<Box<dyn Assets<tauri::Wry>>> = OnceLock::new();
pub fn keep_built_in(a: Box<dyn Assets<tauri::Wry>>) { let _ = BUILT_IN.set(a); }
pub fn built_in() -> Option<&'static dyn Assets<tauri::Wry>> { BUILT_IN.get().map(|b| b.as_ref()) }

/// The app's page: from page_dir() when there is one (file by file, falling back to the built-in
/// copy), else built in. Decided per request, so switching needs only a reload.
pub struct PageAssets;
impl Assets<tauri::Wry> for PageAssets {
    fn get(&self, key: &AssetKey) -> Option<Cow<'_, [u8]>> {
        if let Some(dir) = page_dir() {
            let rel = key.as_ref().trim_start_matches('/');
            if !rel.split(['/', '\\']).any(|s| s == "..") {
                if let Ok(b) = std::fs::read(dir.join(rel)) { return Some(Cow::Owned(b)); }
            }
        }
        built_in()?.get(key)
    }
    fn iter(&self) -> Box<AssetsIter<'_>> { match built_in() { Some(b) => b.iter(), None => Box::new(std::iter::empty()) } }
    fn csp_hashes(&self, html_path: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        match built_in() { Some(b) => b.csp_hashes(html_path), None => Box::new(std::iter::empty()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Stands in for the app's built-in page.
    struct Fake(HashMap<&'static str, &'static [u8]>);
    impl Assets<tauri::Wry> for Fake {
        fn get(&self, key: &AssetKey) -> Option<Cow<'_, [u8]>> { self.0.get(key.as_ref()).map(|b| Cow::Borrowed(*b)) }
        fn iter(&self) -> Box<AssetsIter<'_>> { Box::new(self.0.iter().map(|(k, b)| (Cow::Borrowed(*k), Cow::Borrowed(*b)))) }
        fn csp_hashes(&self, _: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> { Box::new(std::iter::empty()) }
    }

    #[test]
    fn a_copy_that_cant_start_is_put_back() {
        let root = std::env::temp_dir().join(format!("swper-custom-undo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("web")).unwrap();
        std::fs::write(root.join("web/index.html"), "<html>").unwrap();
        std::fs::write(root.join("web/agent.js"), "// works").unwrap();
        assert!(!undo_at(&root, "t0"), "nothing to go back to yet");
        copy_tree(&root.join("web"), &root.join(".last-good")).unwrap();
        std::fs::write(root.join("web/agent.js"), "// broken (").unwrap();
        assert!(undo_at(&root, "t1"));
        assert_eq!(std::fs::read_to_string(root.join("web/agent.js")).unwrap(), "// works");
        assert_eq!(std::fs::read_to_string(root.join("broken/t1/agent.js")).unwrap(), "// broken (");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_copy_is_the_built_in_page_once() {
        let root = std::env::temp_dir().join(format!("swper-custom-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let page = Fake(HashMap::from([("/index.html", &b"<html>"[..]), ("/agent.js", &b"// agent"[..]), ("/../evil.js", &b"x"[..])]));
        create_at(&root, &page, "0.1.0").unwrap();
        assert!(exists_at(&root));
        assert_eq!(std::fs::read_to_string(root.join("web/agent.js")).unwrap(), "// agent");
        assert_eq!(std::fs::read_to_string(root.join("BASE_VERSION")).unwrap().trim(), "0.1.0");
        assert!(!root.join("evil.js").exists(), "nothing outside web/");
        // Made once: the person's changes survive turning it off and on again.
        std::fs::write(root.join("web/agent.js"), "// mine").unwrap();
        create_at(&root, &page, "0.2.0").unwrap();
        assert_eq!(std::fs::read_to_string(root.join("web/agent.js")).unwrap(), "// mine");
        let _ = std::fs::remove_dir_all(&root);
    }
}
