// The person's own files and mail, read-only. Like PersonalData in app/main.swift.
// Files: the system's own index across the home folder (Spotlight on a Mac, Windows Search,
// plocate or locate on Linux); a file can be opened only if a search in this launch returned
// it. Mail: Apple Mail through its public scripting interface (macOS asks once to let swper
// "control Mail"); a message can be read only if a search returned it. What these return is
// untrusted text: web/agent.js marks it as data.

use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use crate::proc::no_window;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

pub struct Personal {
    pub gmail: std::sync::LazyLock<crate::gmail::Gmail>,
    found_paths: Mutex<HashSet<PathBuf>>,
    found_mail: Mutex<HashSet<String>>,
}

fn home() -> PathBuf { std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default() }

fn type_exts(t: &str) -> Option<&'static [&'static str]> {
    Some(match t {
        "spreadsheet" => &["xlsx", "xls", "numbers", "csv", "tsv", "ods"],
        "document" => &["doc", "docx", "pages", "rtf", "txt", "md", "odt", "pdf"],
        "pdf" => &["pdf"],
        "presentation" => &["key", "ppt", "pptx", "odp"],
        "image" => &["jpg", "jpeg", "png", "heic", "gif", "tif", "tiff", "webp"],
        _ => return None,
    })
}

/// Words safe to put inside an index query, cut to their stem so that "plumber" finds
/// "plumbing" and "refunds" finds "refund" (each word is matched as a prefix).
/// Keep in step with PersonalData.words in app/main.swift and nodePersonal in tests/run_evals.cjs.
pub fn words(q: &str) -> Vec<String> {
    q.split_whitespace()
        .map(|w| w.chars().filter(|c| !"\"\\*()=<>&|$'`!?".contains(*c)).collect::<String>().to_lowercase())
        .filter(|w| !w.is_empty()).take(6).map(|w| stem(&w)).collect()
}

fn stem(w: &str) -> String {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^(.{4,}?)(ings?|ers?|ed|es|s)$").unwrap());
    RE.captures(w).map(|c| c[1].to_string()).unwrap_or_else(|| w.to_string())
}

pub fn display(p: &Path) -> String {
    let h = home();
    match p.strip_prefix(&h) { Ok(rel) if !h.as_os_str().is_empty() => format!("~/{}", rel.to_string_lossy()), _ => p.to_string_lossy().to_string() }
}

/// Show a file selected in Explorer. Explorer only parses `/select,"C:\a b\x.txt"`; Command
/// would quote the whole `/select,C:\a b\x.txt` argument when the path has a space, and Explorer
/// then opens Documents instead. Windows paths can't contain `"`, so the raw argument is safe.
/// Explorer exits with 1 even when it worked, so it isn't waited on.
#[cfg(windows)]
fn reveal_windows(p: &std::path::Path) -> Result<Value, String> {
    use std::os::windows::process::CommandExt;
    no_window(&mut std::process::Command::new("explorer")).raw_arg(format!("/select,\"{}\"", p.display()))
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
        .spawn().map(|_| json!(true)).map_err(|e| format!("Couldn't open it: {e}"))
}
#[cfg(not(windows))]
fn reveal_windows(_: &std::path::Path) -> Result<Value, String> { unreachable!() }

fn expand(p: &str) -> PathBuf {
    let path = match p.strip_prefix("~/") { Some(rest) => home().join(rest), None => PathBuf::from(p) };
    path.canonicalize().unwrap_or(path)
}

/// Runs a read-only helper: its output, or Err with what it printed on failure.
fn run_quiet(exe: &str, args: &[&str], timeout: Duration) -> Result<String, String> {
    let mut c = no_window(&mut Command::new(exe)).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|_| format!("could not start {exe}"))?;
    let (mut out, mut err) = (c.stdout.take().unwrap(), c.stderr.take().unwrap());
    let reader = std::thread::spawn(move || { use std::io::Read; let mut b = Vec::new(); let _ = out.by_ref().take(4_000_000).read_to_end(&mut b); b });
    let ereader = std::thread::spawn(move || { use std::io::Read; let mut b = Vec::new(); let _ = err.by_ref().take(100_000).read_to_end(&mut b); b });
    let until = std::time::Instant::now() + timeout;
    let status = loop {
        if let Some(s) = c.try_wait().map_err(|e| e.to_string())? { break Some(s); }
        if std::time::Instant::now() > until { let _ = c.kill(); let _ = c.wait(); break None; }
        std::thread::sleep(Duration::from_millis(50));
    };
    let (o, e) = (reader.join().unwrap_or_default(), ereader.join().unwrap_or_default());
    match status {
        Some(s) if s.success() => Ok(String::from_utf8_lossy(&o).trim().to_string()),
        Some(_) => Err(String::from_utf8_lossy(&e).trim().to_string()),
        None => Err("it took too long".into()),
    }
}

impl Default for Personal {
    fn default() -> Self {
        Personal { gmail: std::sync::LazyLock::new(crate::gmail::Gmail::new), found_paths: Default::default(), found_mail: Default::default() }
    }
}

impl Personal {
    pub fn find_files(&self, query: &str, kind: &str, limit: usize) -> Result<Value, String> {
        let ws = words(query);
        if ws.is_empty() { return Err("Give one or more words to search for.".into()); }
        let home = home();
        let candidates = search_index(&home, &ws)?;
        let exts = type_exts(&kind.to_lowercase());
        let skip = ["/Library/", "/.Trash/", "/node_modules/", ".app/", "/.git/", "/Applications/", "/AppData/", "/.cache/", "/.local/share/Trash/"];
        let mut hits: Vec<(PathBuf, SystemTime, u64, bool)> = Vec::new();
        for p in candidates.into_iter().take(5000) {
            let Ok(rel) = p.strip_prefix(&home) else { continue };
            let rel = format!("/{}", rel.to_string_lossy().replace('\\', "/"));
            if rel.contains("/.") || skip.iter().any(|s| rel.contains(s)) || rel.starts_with("/Library") { continue; }
            if let Some(exts) = exts {
                let e = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                if !exts.contains(&e.as_str()) { continue; }
            }
            let Ok(m) = std::fs::metadata(&p) else { continue };
            hits.push((p, m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), m.is_dir()));
        }
        hits.sort_by(|a, b| b.1.cmp(&a.1));
        hits.truncate(limit.clamp(1, 30));
        let mut found = self.found_paths.lock().unwrap();
        Ok(Value::Array(hits.into_iter().map(|(p, t, n, dir)| {
            if !dir { found.insert(p.canonicalize().unwrap_or(p.clone())); }
            json!({"path": display(&p), "modified": date(t), "bytes": n, "folder": dir})
        }).collect()))
    }

    /// A file a search showed, for the result card: "reveal" (show it in the file manager),
    /// "open" (in its own app) or "thumb" (a small picture of an image, as a data: URL; "" for
    /// other files). Only files find_files returned, like read_found. No shell is involved.
    pub fn found_file(&self, path: &str, action: &str) -> Result<Value, String> {
        let p = expand(path);
        if !self.found_paths.lock().unwrap().contains(&p) || !p.exists() { return Err("That file isn't there anymore.".into()); }
        let run = |exe: &str, args: Vec<std::ffi::OsString>| no_window(&mut std::process::Command::new(exe)).args(args)
            .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
            .spawn().map(|_| json!(true)).map_err(|e| format!("Couldn't open it: {e}"));
        let os = |x: &str| std::ffi::OsString::from(x);
        match action {
            "reveal" if cfg!(target_os = "macos") => run("/usr/bin/open", vec![os("-R"), p.clone().into()]),
            "reveal" if cfg!(windows) => reveal_windows(&p),
            "reveal" => run("xdg-open", vec![p.parent().unwrap_or(&p).into()]),
            "open" if cfg!(target_os = "macos") => run("/usr/bin/open", vec![p.clone().into()]),
            "open" if cfg!(windows) => run("explorer", vec![p.clone().into()]),
            "open" => run("xdg-open", vec![p.clone().into()]),
            "thumb" => {
                use base64::Engine;
                let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                let mime = match ext.as_str() { "jpg" | "jpeg" => "image/jpeg", "png" => "image/png", "gif" => "image/gif", "webp" => "image/webp", _ => "" };
                let small = std::fs::metadata(&p).map(|m| m.len() < 8_000_000).unwrap_or(false);
                if mime.is_empty() || !small { return Ok(json!("")); }
                let bytes = std::fs::read(&p).map_err(|e| e.to_string())?;
                Ok(json!(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))))
            }
            _ => Err(format!("unknown action {action}")),
        }
    }

    pub fn read_found(&self, path: &str) -> Result<String, String> {
        let p = expand(path);
        if !self.found_paths.lock().unwrap().contains(&p) {
            return Err("swper can only open files that find_my_files returned. Search for it first.".into());
        }
        let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        if size > 50_000_000 { return Err(format!("That file is too large to read ({} MB).", size / 1_000_000)); }
        let text = crate::docs::text(&p)?;
        Ok(if text.chars().count() > 200_000 { text.chars().take(200_000).collect() } else { text })
    }

    // ---- Mail ----

    /// Gmail when the person connected it, otherwise Apple Mail. days > 0: only the last N days.
    pub fn search_mail(&self, query: &str, limit: usize, days: u64) -> Result<Value, String> {
        let v = if self.gmail.connected() {
            Value::Array(self.gmail.search(query, limit, days)?)
        } else if cfg!(windows) && crate::outlook::available() {
            crate::outlook::search_mail(&words(query), limit, days)?
        } else {
            let ws = words(query);
            if ws.is_empty() { return Err("Give one or two words to search for.".into()); }
            let mut args = vec!["search".to_string(), limit.clamp(1, 30).to_string(), days.min(3650).to_string()];
            args.extend(ws);
            run_mail(&args)?
        };
        let mut found = self.found_mail.lock().unwrap();
        for m in v.as_array().into_iter().flatten() { if let Some(id) = m["id"].as_str() { found.insert(id.to_string()); } }
        Ok(v)
    }

    /// Opens an email a search showed in the person's own mail app (for the mail card under an
    /// answer): Apple Mail, Outlook, or Gmail in their browser. Only ids search_mail returned.
    pub fn found_mail(&self, id: &str, action: &str) -> Result<Value, String> {
        if action != "open" { return Err(format!("unknown action {action}")); }
        if !self.found_mail.lock().unwrap().contains(id) { return Err("That email isn't in this chat's search anymore.".into()); }
        if let Some(g) = id.strip_prefix("g:") {
            if !g.chars().all(|c| c.is_ascii_alphanumeric()) { return Err("That email can't be opened.".into()); }
            let user = crate::chats::pref_str("gmailEmail");
            let who = if user.is_empty() { String::new() } else { format!("?authuser={}", crate::gmail::enc(&user)) };
            crate::gmail::open_browser(&format!("https://mail.google.com/mail/u/0/{who}#all/{g}"));
            return Ok(json!(true));
        }
        if let Some(o) = id.strip_prefix("o:") { return crate::outlook::show_mail(o); }
        if id.parse::<i64>().is_err() { return Err("That email can't be opened.".into()); }
        let v = run_mail(&["msgid".to_string(), id.to_string()])?;
        let Some(mid) = v.as_str().filter(|m| !m.is_empty()) else { return Err("That message is no longer in Mail.".into()) };
        // message://<Message-ID> is how Mail itself links to a message; the id is percent-encoded.
        let url = format!("message://%3C{}%3E", crate::gmail::enc(mid.trim_matches(['<', '>'])));
        no_window(&mut Command::new("/usr/bin/open")).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .spawn().map(|_| json!(true)).map_err(|e| format!("Couldn't open Mail: {e}"))
    }

    pub fn read_mail(&self, id: &str) -> Result<Value, String> {
        let again = "swper can only open messages that search_mail returned. Search for it first.".to_string();
        if !self.found_mail.lock().unwrap().contains(id) { return Err(again); }
        if let Some(g) = id.strip_prefix("g:") { return self.gmail.read(g); }
        if let Some(o) = id.strip_prefix("o:") { return crate::outlook::read_mail(o); }
        if id.parse::<i64>().is_err() { return Err(again); }
        let v = run_mail(&["read".to_string(), id.to_string()])?;
        if v.is_null() { return Err("That message is no longer in Mail.".into()); }
        Ok(v)
    }
}

pub fn date(t: SystemTime) -> String {
    // YYYY-MM-DD in UTC, without a date library: days since 1970 to a civil date.
    let days = t.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs() / 86400).unwrap_or(0) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

/// Paths the system's index has for these words (all must match).
fn search_index(home: &Path, ws: &[String]) -> Result<Vec<PathBuf>, String> {
    let home_s = home.to_string_lossy().to_string();
    if cfg!(target_os = "macos") {
        // Each word must match a word in the file's name, title or text (word prefix), or be part of its name.
        let q = ws.iter().map(|w| format!("(** == \"{w}*\"cdw || kMDItemFSName == \"*{w}*\"cd)")).collect::<Vec<_>>().join(" && ");
        let out = run_quiet("/usr/bin/mdfind", &["-onlyin", &home_s, &q], Duration::from_secs(20)).unwrap_or_default();
        return Ok(out.lines().map(PathBuf::from).collect());
    }
    if cfg!(windows) {
        // Windows Search: the words in the name or the indexed text, under the home folder.
        let cond = ws.iter().map(|w| format!("(System.FileName LIKE '%{w}%' OR CONTAINS(*, '\"{w}*\"'))")).collect::<Vec<_>>().join(" AND ");
        let scope = home_s.replace('\\', "/").replace('\'', "''");
        let ps = format!(
            "$c=New-Object -ComObject ADODB.Connection;$r=New-Object -ComObject ADODB.Recordset;\
             $c.Open(\"Provider=Search.CollatorDSO;Extended Properties='Application=Windows';\");\
             $r.Open(\"SELECT TOP 5000 System.ItemPathDisplay FROM SYSTEMINDEX WHERE SCOPE='file:{scope}' AND {cond}\",$c);\
             while(-not $r.EOF){{$r.Fields.Item('System.ItemPathDisplay').Value;$r.MoveNext()}}");
        let out = run_quiet("powershell", &["-NoProfile", "-NonInteractive", "-Command", &ps], Duration::from_secs(20))
            .map_err(|_| "Windows Search didn't answer. Check that indexing is on (Settings → Privacy & security → Searching Windows).".to_string())?;
        return Ok(out.lines().map(PathBuf::from).collect());
    }
    // Linux: plocate or locate matches names only (no text inside files).
    let first = &ws[0];
    for exe in ["plocate", "locate"] {
        if let Ok(out) = run_quiet(exe, &["-i", "-l", "20000", first], Duration::from_secs(20)) {
            return Ok(out.lines().filter(|l| {
                let name = Path::new(l).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                l.starts_with(&home_s) && ws.iter().all(|w| name.contains(w.as_str()))
            }).map(PathBuf::from).collect());
        }
    }
    Err("Searching your files needs a file index. Install plocate (or mlocate) with your package manager, then try again.".into())
}

// Apple Mail's scripting interface, read-only. Keep in step with PersonalData.mailScript in
// app/main.swift. Subject and sender are searched (fast on big mailboxes); if Mail wasn't
// open, swper closes it again.
const MAIL_SCRIPT: &str = r#"
function run(argv) {
  const Mail = Application('Mail');
  const wasRunning = Mail.running();
  try {
    if (argv[0] === 'search') {
      const limit = +argv[1], days = +argv[2], words = argv.slice(3);
      const one = w => ({ _or: [{ subject: { _contains: w } }, { sender: { _contains: w } }] });
      const parts = words.map(one);
      if (days > 0) parts.push({ dateReceived: { _greaterThan: new Date(Date.now() - days * 86400000) } });
      const cond = parts.length === 1 ? parts[0] : { _and: parts };
      const out = [];
      for (const [box, name] of [[Mail.inbox, 'Inbox'], [Mail.sentMailbox, 'Sent']]) {
        const ms = box.messages.whose(cond);
        const ids = ms.id(), subj = ms.subject(), from = ms.sender(), dates = ms.dateReceived();
        for (let i = 0; i < ids.length; i++) out.push({ id: String(ids[i]), subject: subj[i] || '', from: from[i] || '', date: dates[i] ? dates[i].toISOString() : '', mailbox: name });
      }
      out.sort((a, b) => a.date < b.date ? 1 : -1);
      return JSON.stringify(out.slice(0, limit));
    }
    if (argv[0] === 'read') {
      const id = +argv[1];
      for (const box of [Mail.inbox, Mail.sentMailbox]) {
        const ms = box.messages.whose({ id: id });
        if (ms.id().length) {
          const m = ms[0];
          let to = '';
          try { to = m.toRecipients.address().join(', '); } catch (e) {}
          return JSON.stringify({ subject: m.subject() || '', from: m.sender() || '', to: to, date: m.dateReceived().toISOString(), body: String(m.content() || '').slice(0, 30000) });
        }
      }
      return 'null';
    }
    if (argv[0] === 'msgid') {
      const id = +argv[1];
      for (const box of [Mail.inbox, Mail.sentMailbox]) {
        const ms = box.messages.whose({ id: id });
        if (ms.id().length) return JSON.stringify(ms[0].messageId() || '');
      }
      return 'null';
    }
    return 'null';
  } finally {
    if (!wasRunning) { try { Mail.quit(); } catch (e) {} }
  }
}
"#;

fn run_mail(args: &[String]) -> Result<Value, String> {
    if !cfg!(target_os = "macos") {
        return Err("Gmail isn't connected. The person can connect it with the Connect Gmail button.".into());
    }
    let mut a: Vec<&str> = vec!["-l", "JavaScript", "-e", MAIL_SCRIPT];
    a.extend(args.iter().map(String::as_str));
    let out = run_quiet("/usr/bin/osascript", &a, Duration::from_secs(90)).map_err(|e| {
        if e.contains("-1743") || e.to_lowercase().contains("not allowed") {
            "swper isn't allowed to read Apple Mail. The person can allow it in System Settings → Privacy & Security → Automation → swper → Mail.".to_string()
        } else { format!("Couldn't search Apple Mail: {}", e.chars().take(300).collect::<String>()) }
    })?;
    serde_json::from_str(&out).map_err(|_| "Apple Mail gave an answer swper couldn't read.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_cleaned_and_stemmed() {
        assert_eq!(words("Plumber refunds \"tax*\" (2024) a"), vec!["plumb", "refund", "tax", "2024", "a"]);
        assert_eq!(words("  "), Vec::<String>::new());
        assert_eq!(date(SystemTime::UNIX_EPOCH + Duration::from_secs(1_766_188_800)), "2025-12-20");
    }

    #[test]
    fn only_found_files_open() {
        let p = Personal::default();
        let f = std::env::temp_dir().join(format!("swper-found-{}.txt", std::process::id()));
        std::fs::write(&f, "hello").unwrap();
        assert!(p.read_found(&f.to_string_lossy()).is_err());
        p.found_paths.lock().unwrap().insert(f.canonicalize().unwrap());
        assert_eq!(p.read_found(&f.to_string_lossy()).unwrap(), "hello");
        assert!(p.read_mail("123").is_err());
        let _ = std::fs::remove_file(&f);
    }
}
