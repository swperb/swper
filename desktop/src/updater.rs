// Signed updates, with swper's own key: the same update.json and Ed25519 key as the Mac app
// (Updater in app/main.swift; signed with scripts/update_key.swift). Each system has its own
// entry in the feed, "desktop-<os>-<arch>", signed separately.
//
// Before anything is installed:
//  1. The feed entry is signed by swper's update key (the public key is built in).
//  2. Its version is newer than this one.
//  3. The download has exactly the signed size and SHA-256.
//  4. Mac: the unpacked app has this app's identifier and the announced version, its code
//     signature is valid and from the same team as this copy, and Gatekeeper accepts it.
// The feed request carries nothing about the person: a plain GET of a public file.
//
// Installing waits for swper to quit, then swaps the new copy in (Mac: the .app; Linux: the
// AppImage; Windows: runs the signed installer quietly) and opens it again.

use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use crate::proc::no_window;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager};

const BUILT_IN_KEY: &str = include_str!("../../app/update-key.pub");
const BUILT_IN_FEED: Option<&str> = option_env!("SWPER_UPDATE_FEED");

#[derive(Default)]
struct St {
    state: String, // idle, checking, current, downloading, ready, installing, failed, off
    message: String,
    progress: f64,
    version: String,
    notes: String,
    staged: Option<PathBuf>,
    install_started: bool,
}

pub struct Updater {
    st: Mutex<St>,
    pub current: String,
    identifier: String,
    feed: Option<String>,
    key: Option<VerifyingKey>,
    dir: PathBuf,
    test: bool,
    app: Mutex<Option<AppHandle>>,
}

/// The feed entry for this system.
pub fn platform() -> String { format!("desktop-{}-{}", std::env::consts::OS, std::env::consts::ARCH) }

/// The exact bytes the release signs. Keep in step with Updater.signedMessage in app/main.swift.
pub fn signed_message(version: &str, platform: &str, sha256: &str, size: u64) -> Vec<u8> {
    format!("swper-update-v1\n{platform}\n{version}\n{}\n{size}", sha256.to_lowercase()).into_bytes()
}

pub fn newer(a: &str, than: &str) -> bool {
    let p = |s: &str| s.split('.').map(|x| x.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    let (x, y) = (p(a), p(than));
    for i in 0..x.len().max(y.len()) {
        let (a, b) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
        if a != b { return a > b; }
    }
    false
}

pub fn parse_key(s: &str) -> Option<VerifyingKey> {
    let b = base64::engine::general_purpose::STANDARD.decode(s.trim()).ok()?;
    VerifyingKey::from_bytes(&b.try_into().ok()?).ok()
}

/// What to install, from a feed: checked against the key. Err says why not, in plain words.
pub struct Entry { pub version: String, pub url: String, pub sha256: String, pub size: u64, pub notes: String, pub min_os: Option<String> }

pub fn read_feed(data: &[u8], key: &VerifyingKey, platform: &str, test: bool) -> Result<Entry, String> {
    let bad = || "The update information wasn't in the expected form.".to_string();
    let feed: Value = serde_json::from_slice(data).map_err(|_| bad())?;
    let e = feed.get("platforms").and_then(|p| p.get(platform)).ok_or_else(|| format!("There is no update for {platform} yet."))?;
    // An entry may carry its own version (the desktop app is versioned apart from the Mac app for now).
    let version = e.get("version").or_else(|| feed.get("version")).and_then(|v| v.as_str()).ok_or_else(bad)?.to_string();
    let url = e.get("url").and_then(|v| v.as_str()).ok_or_else(bad)?.to_string();
    if !(url.starts_with("https://") || (test && (url.starts_with("file://") || url.starts_with("http://127.0.0.1")))) { return Err(bad()); }
    let sha256 = e.get("sha256").and_then(|v| v.as_str()).filter(|s| s.len() == 64).ok_or_else(bad)?.to_lowercase();
    let size = e.get("size").and_then(|v| v.as_u64()).filter(|n| *n > 0).ok_or_else(bad)?;
    let sig = e.get("signature").and_then(|v| v.as_str())
        .and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok())
        .and_then(|b| Signature::from_slice(&b).ok()).ok_or_else(bad)?;
    key.verify_strict(&signed_message(&version, platform, &sha256, size), &sig)
        .map_err(|_| "The update information isn't signed by swper's update key, so swper ignored it.".to_string())?;
    Ok(Entry {
        version, url, sha256, size,
        notes: feed.get("notes").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        min_os: e.get("minimumSystemVersion").and_then(|v| v.as_str()).map(String::from),
    })
}

impl Updater {
    pub fn new(current: &str, identifier: &str) -> Updater {
        let test = std::env::var_os("SWPER_UPDATE_TEST").is_some();
        let feed = std::env::var("SWPER_UPDATE_FEED").ok().or(BUILT_IN_FEED.map(String::from))
            .filter(|u| u.starts_with("https://") || (test && (u.starts_with("file://") || u.starts_with("http://127.0.0.1"))));
        let key = parse_key(&std::env::var("SWPER_UPDATE_PUBLIC_KEY").unwrap_or_else(|_| BUILT_IN_KEY.to_string()));
        Updater {
            st: Mutex::new(St { state: "idle".into(), ..Default::default() }),
            current: current.into(), identifier: identifier.into(), feed, key,
            // Apart from the Mac app's updates/, which it tidies.
            dir: crate::paths::data_dir().join("desktop-updates"), test, app: Mutex::new(None),
        }
    }

    pub fn snapshot(&self) -> Value {
        let s = self.st.lock().unwrap();
        json!({"state": s.state, "message": s.message, "progress": s.progress, "version": s.version, "current": self.current,
               "notes": s.notes, "automatic": self.automatic(), "available": self.feed.is_some() && self.key.is_some()})
    }

    fn set(&self, state: &str, message: &str, progress: f64) {
        let changed = {
            let mut s = self.st.lock().unwrap();
            let changed = s.state != state || s.message != message;
            s.state = state.into(); s.message = message.into(); s.progress = progress;
            changed
        };
        if changed { self.log(&format!("{state} {message}")); }
        if let Some(app) = self.app.lock().unwrap().as_ref() {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.eval(format!("window.swperUpdate && window.swperUpdate({})", self.snapshot()));
            }
        }
    }

    /// updates/update.log: one line per state change (no personal data), kept under 64 KB.
    fn log(&self, line: &str) {
        use std::io::Write;
        let f = self.dir.join("update.log");
        let _ = std::fs::create_dir_all(&self.dir);
        if std::fs::metadata(&f).map(|m| m.len() > 64_000).unwrap_or(false) { let _ = std::fs::remove_file(&f); }
        if let Ok(mut h) = std::fs::OpenOptions::new().create(true).append(true).open(&f) {
            let _ = writeln!(h, "{} {} {line}", crate::jobs::stamp(), self.current);
        }
    }

    /// Check on its own (at launch and every six hours); the app menu turns it off and on.
    pub fn automatic(&self) -> bool { crate::chats::pref_bool("autoUpdate", true) }
    pub fn set_automatic(&self, on: bool) {
        crate::chats::set_pref_bool("autoUpdate", on);
        let st = self.st.lock().unwrap().state.clone();
        let msg = self.st.lock().unwrap().message.clone();
        self.set(&st, &msg, self.st.lock().unwrap().progress);
    }

    fn busy(&self) -> bool { ["checking", "downloading", "ready", "installing"].contains(&self.st.lock().unwrap().state.as_str()) }

    /// Starts checking: soon after launch, then every six hours.
    pub fn start(&'static self, app: AppHandle) {
        *self.app.lock().unwrap() = Some(app);
        self.report_last_install();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(if self.test { 3 } else { 20 }));
            loop {
                if self.automatic() { self.check(false); }
                std::thread::sleep(Duration::from_secs(6 * 3600));
            }
        });
    }

    /// The running copy, as the thing an update replaces: the .app (Mac), the AppImage (Linux),
    /// the program (Windows).
    fn target() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
        if cfg!(target_os = "macos") { return exe.ancestors().find(|p| p.extension().map(|e| e == "app").unwrap_or(false)).map(Path::to_path_buf); }
        if cfg!(target_os = "linux") { return std::env::var_os("APPIMAGE").map(PathBuf::from); }
        Some(exe)
    }

    /// Why this copy can't update itself, or None.
    pub fn cannot_update(&self) -> Option<String> {
        if self.feed.is_none() || self.key.is_none() { return Some("This build of swper has no update feed or key.".into()); }
        let Some(target) = Self::target() else {
            return Some(if cfg!(target_os = "linux") {
                "This copy of swper was installed by your package manager; update it there.".into()
            } else { "This copy of swper isn't a packaged app, so it can't update itself.".into() });
        };
        if cfg!(target_os = "macos") {
            let p = target.to_string_lossy();
            if p.contains("/AppTranslocation/") || p.starts_with("/Volumes/") {
                return Some("swper can update itself once it is in your Applications folder. Drag it there from the disk image, then open it from Applications.".into());
            }
            if team_id(&target).is_none() && !self.test { return Some("This copy of swper isn't signed with a Developer ID, so it can't update itself.".into()); }
        }
        None
    }

    pub fn check(&self, user_initiated: bool) {
        if self.busy() { return; }
        if let Some(why) = self.cannot_update() { self.set("off", &why, 0.0); return; }
        self.set("checking", "", 0.0);
        if let Err(e) = self.run() {
            // Background checks fail quietly (offline is normal); asked-for checks say why.
            self.set(if user_initiated { "failed" } else { "idle" }, &e, 0.0);
        }
    }

    fn fetch(&self, url: &str) -> Result<Vec<u8>, String> {
        if let Some(p) = url.strip_prefix("file://") { return std::fs::read(p).map_err(|e| e.to_string()); }
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(30))).build().into();
        let mut r = agent.get(url).header("User-Agent", &format!("swper/{}", self.current)).call()
            .map_err(|e| format!("Couldn't reach the update server ({e})."))?;
        r.body_mut().with_config().limit(1 << 20).read_to_vec().map_err(|e| e.to_string())
    }

    fn run(&self) -> Result<(), String> {
        let (Some(feed), Some(key)) = (&self.feed, &self.key) else { return Ok(()) };
        let platform = platform();
        let e = read_feed(&self.fetch(feed)?, key, &platform, self.test)?;
        if !newer(&e.version, &self.current) { self.set("current", &format!("swper {} is the newest version.", self.current), 0.0); return Ok(()); }
        if let (Some(min), Some(have)) = (&e.min_os, os_version()) {
            if newer(min, &have) { self.set("current", &format!("swper {} needs a newer system ({min} or later).", e.version), 0.0); return Ok(()); }
        }
        { let mut s = self.st.lock().unwrap(); s.version = e.version.clone(); s.notes = e.notes.clone(); }
        // A verified copy of this version may already be waiting from an earlier run; drop others.
        let vdir = self.dir.join(&e.version);
        std::fs::create_dir_all(&vdir).map_err(|x| x.to_string())?;
        for old in std::fs::read_dir(&self.dir).map_err(|x| x.to_string())?.flatten() {
            let n = old.file_name().to_string_lossy().to_string();
            if n != e.version && n != "previous" && !n.starts_with('.') && old.path().is_dir() { let _ = std::fs::remove_dir_all(old.path()); }
        }
        let payload = vdir.join(match std::env::consts::OS { "macos" => "swper.zip", "windows" => "swper-setup.exe", _ => "swper.AppImage" });
        self.set("downloading", "", 0.0);
        let have = std::fs::metadata(&payload).map(|m| m.len()).unwrap_or(0);
        let (sha, n) = if have >= e.size || e.url.starts_with("file://") {
            if have < e.size { std::fs::copy(e.url.trim_start_matches("file://"), &payload).map_err(|x| x.to_string())?; }
            hash_file(&payload)?
        } else {
            let size = e.size as f64;
            crate::installer::download_hashed(&e.url, &payload, |done| self.progress(done as f64 / size))?
        };
        if n != e.size || sha != e.sha256 {
            let _ = std::fs::remove_file(&payload);
            return Err("The downloaded update didn't match its signed checksum, so swper deleted it.".into());
        }
        let staged = self.stage(&payload, &vdir, &e.version)?;
        self.st.lock().unwrap().staged = Some(staged);
        self.set("ready", &format!("swper {} is ready. Relaunch to update.", e.version), 1.0);
        Ok(())
    }

    fn progress(&self, p: f64) {
        // Only every whole percent, so the page isn't flooded.
        let last = self.st.lock().unwrap().progress;
        if (p * 100.0).floor() > (last * 100.0).floor() { self.set("downloading", "", p.min(1.0)); }
    }

    /// Unpacks and checks the download; returns what install() swaps in.
    fn stage(&self, payload: &Path, vdir: &Path, version: &str) -> Result<PathBuf, String> {
        if cfg!(target_os = "macos") {
            let unpacked = vdir.join("app");
            let _ = std::fs::remove_dir_all(&unpacked);
            std::fs::create_dir_all(&unpacked).map_err(|x| x.to_string())?;
            let ok = no_window(&mut Command::new("/usr/bin/ditto")).arg("-x").arg("-k").arg(payload).arg(&unpacked).status().map(|s| s.success()).unwrap_or(false);
            let app = unpacked.join("swper.app");
            if !ok || !app.exists() { return Err("The update couldn't be unpacked.".into()); }
            self.verify_mac(&app, version)?;
            return Ok(app);
        }
        #[cfg(unix)]
        { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(payload, std::fs::Permissions::from_mode(0o755)); }
        Ok(payload.to_path_buf())
    }

    /// Check 4 on a Mac: the same app, the announced version, signed by the same team.
    fn verify_mac(&self, app: &Path, version: &str) -> Result<(), String> {
        let plist = app.join("Contents/Info.plist");
        let read = |k: &str| no_window(&mut Command::new("/usr/libexec/PlistBuddy")).args(["-c", &format!("Print :{k}")]).arg(&plist).output()
            .ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        if read("CFBundleIdentifier") != self.identifier { return Err("The update is a different app, so swper ignored it.".into()); }
        if read("CFBundleShortVersionString") != version { return Err("The update's version doesn't match what was announced.".into()); }
        let team = Self::target().and_then(|t| team_id(&t));
        let Some(team) = team else {
            if self.test { return Ok(()); }
            return Err("This copy of swper isn't signed, so it can't check updates.".into());
        };
        // A release must be Developer ID from Apple for the same team; a test only the same team.
        let req = if self.test {
            format!("=anchor apple generic and certificate leaf[subject.OU] = \"{team}\"")
        } else {
            format!("=anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"{team}\"")
        };
        let ok = no_window(&mut Command::new("/usr/bin/codesign")).args(["--verify", "--deep", "--strict", "-R"]).arg(&req).arg(app)
            .stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
        if !ok { return Err("The update isn't signed by swper's developer, so swper ignored it.".into()); }
        if std::env::var_os("SWPER_UPDATE_SKIP_GATEKEEPER").is_none() {
            let ok = no_window(&mut Command::new("/usr/sbin/spctl")).args(["--assess", "--type", "execute"]).arg(app)
                .stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
            if !ok { return Err("macOS didn't accept the update (it isn't notarized), so swper ignored it.".into()); }
        }
        Ok(())
    }

    /// Starts the swap, which waits for swper to quit; the caller then quits. If the swap fails
    /// the old copy is put back, and the next launch says so.
    pub fn install(&self, relaunch: bool) -> bool {
        let (staged, version) = {
            let mut s = self.st.lock().unwrap();
            let Some(staged) = s.staged.clone() else { return false };
            if s.install_started { return false; }
            s.install_started = true;
            (staged, s.version.clone())
        };
        let Some(target) = Self::target() else { self.st.lock().unwrap().install_started = false; return false };
        self.set("installing", &format!("Installing swper {version}…"), 1.0);
        let result = self.dir.join("last-install.txt");
        let pid = std::process::id().to_string();
        let started = if cfg!(windows) {
            // The signed installer replaces the program; /S runs it without questions.
            let ps = format!(
                "Wait-Process -Id {pid} -ErrorAction SilentlyContinue; \
                 $p = Start-Process -FilePath '{s}' -ArgumentList '/S' -Wait -PassThru; \
                 if ($p.ExitCode -eq 0) {{ 'ok {version}' | Set-Content '{r}' }} else {{ 'failed {version} the installer stopped with code ' + $p.ExitCode | Set-Content '{r}' }}; \
                 if ({rl}) {{ Start-Process -FilePath '{t}' }}",
                s = staged.display(), r = result.display(), t = target.display(), rl = if relaunch { "$true" } else { "$false" });
            no_window(&mut Command::new("powershell")).args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps]).spawn().is_ok()
        } else {
            let script = self.dir.join("install.sh");
            let open = if cfg!(target_os = "macos") { r#"open "$target""# } else { r#"nohup "$target" >/dev/null 2>&1 &"# };
            let text = format!(r#"#!/bin/sh
# Written by swper: waits for swper to quit, then swaps in the verified update.
pid="$1"; target="$2"; staged="$3"; backup="$4"; relaunch="$5"; result="$6"; version="$7"
while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
rm -rf "$backup"; mkdir -p "$(dirname "$backup")"
# Copy first (the update may be on another disk), then rename into place.
rm -rf "$target.new"
if cp -R "$staged" "$target.new" && mv "$target" "$backup"; then
  if mv "$target.new" "$target"; then echo "ok $version" > "$result"
  else mv "$backup" "$target"; echo "failed $version couldn't move the new version into place" > "$result"; fi
else rm -rf "$target.new"; echo "failed $version couldn't move the old version aside" > "$result"; fi
if [ "$relaunch" = 1 ]; then {open}; fi
"#);
            let backup = self.dir.join("previous").join(target.file_name().unwrap_or_default());
            std::fs::write(&script, text).is_ok()
                && no_window(&mut Command::new("/bin/sh")).arg(&script).arg(&pid).arg(&target).arg(&staged).arg(&backup)
                    .arg(if relaunch { "1" } else { "0" }).arg(&result).arg(&version)
                    .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok()
        };
        if !started {
            self.st.lock().unwrap().install_started = false;
            self.set("failed", "The update couldn't start installing.", 0.0);
        }
        started
    }

    /// After an install: say if it failed; once the new version has run a minute, drop the old copy.
    fn report_last_install(&'static self) {
        let f = self.dir.join("last-install.txt");
        let Ok(line) = std::fs::read_to_string(&f) else { return };
        let _ = std::fs::remove_file(&f);
        let parts: Vec<&str> = line.trim().splitn(3, ' ').collect();
        if parts[0] == "failed" {
            self.set("failed", &format!("The update to swper {} didn't install: {}. Relaunch to retry update.",
                parts.get(1).unwrap_or(&""), parts.get(2).unwrap_or(&"unknown reason")), 0.0);
        } else if parts.get(1) == Some(&self.current.as_str()) {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(60));
                let _ = std::fs::remove_dir_all(self.dir.join("previous"));
                let _ = std::fs::remove_dir_all(self.dir.join(&self.current));
            });
        }
    }
}

fn hash_file(p: &Path) -> Result<(String, u64), String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    let (mut h, mut n, mut buf) = (Sha256::new(), 0u64, vec![0u8; 8 << 20]);
    loop { let k = f.read(&mut buf).map_err(|e| e.to_string())?; if k == 0 { break; } h.update(&buf[..k]); n += k as u64; }
    Ok((crate::installer::hex(&h.finalize()), n))
}

/// The team that signed a Mac app, or None (ad hoc or unsigned).
fn team_id(app: &Path) -> Option<String> {
    if !cfg!(target_os = "macos") { return None; }
    let out = no_window(&mut Command::new("/usr/bin/codesign")).arg("-dv").arg(app).output().ok()?;
    let text = String::from_utf8_lossy(&out.stderr);
    text.lines().find_map(|l| l.strip_prefix("TeamIdentifier=")).map(str::trim).filter(|t| *t != "not set" && !t.is_empty()).map(String::from)
}

fn os_version() -> Option<String> {
    if !cfg!(target_os = "macos") { return None; }
    let out = no_window(&mut Command::new("/usr/bin/sw_vers")).arg("-productVersion").output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn feed(k: &SigningKey, version: &str, platform: &str, sha: &str, size: u64, signed_as: &str) -> Vec<u8> {
        let sig = base64::engine::general_purpose::STANDARD.encode(k.sign(&signed_message(signed_as, platform, sha, size)).to_bytes());
        serde_json::to_vec(&json!({"version": "9.9.9", "platforms": {platform: {
            "version": version, "url": "https://example.invalid/x", "sha256": sha, "size": size, "signature": sig}}})).unwrap()
    }

    #[test]
    fn only_signed_feeds_are_read() {
        let k = SigningKey::from_bytes(&[7u8; 32]);
        let pubkey = parse_key(&base64::engine::general_purpose::STANDARD.encode(k.verifying_key().to_bytes())).unwrap();
        let sha = "ab".repeat(32);
        let e = read_feed(&feed(&k, "0.2.0", "desktop-linux-x86_64", &sha, 10, "0.2.0"), &pubkey, "desktop-linux-x86_64", false).unwrap();
        assert_eq!((e.version.as_str(), e.size), ("0.2.0", 10));
        // A version changed after signing, another system's entry, another key: all refused.
        assert!(read_feed(&feed(&k, "0.3.0", "desktop-linux-x86_64", &sha, 10, "0.2.0"), &pubkey, "desktop-linux-x86_64", false).is_err());
        assert!(read_feed(&feed(&k, "0.2.0", "desktop-linux-x86_64", &sha, 10, "0.2.0"), &pubkey, "desktop-windows-x86_64", false).is_err());
        let other = SigningKey::from_bytes(&[8u8; 32]);
        assert!(read_feed(&feed(&other, "0.2.0", "desktop-linux-x86_64", &sha, 10, "0.2.0"), &pubkey, "desktop-linux-x86_64", false).is_err());
        // The built-in key parses.
        assert!(parse_key(BUILT_IN_KEY).is_some());
    }

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("0.10.0", "0.9.9") && newer("1.0.1", "1.0") && !newer("1.0", "1.0.0") && !newer("0.1.0", "0.2"));
    }
}
