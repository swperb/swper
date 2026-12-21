// The access log: one plain line for each time swper searched or opened the person's own files,
// mail or calendar, kept on this computer only (access-log.txt in swper's data folder) and never
// sent anywhere. It records what was asked of the system (the search words, the file, the email's
// sender and subject), not what the file or email said. For people who need to show what software
// looked at (lawyers, doctors, accountants), and for anyone who wants to check. Kept to about
// 10 MB: the older half moves to access-log.1.txt.

use std::io::Write;

pub fn path() -> std::path::PathBuf { crate::paths::data_dir().join("access-log.txt") }

/// Appends "2026-12-21 09:41:03  searched files for "lease"  (ok)".
pub fn record(what: &str, ok: bool) {
    let p = path();
    if std::fs::metadata(&p).map(|m| m.len() > 5_000_000).unwrap_or(false) {
        let _ = std::fs::rename(&p, crate::paths::data_dir().join("access-log.1.txt"));
    }
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let line = format!("{now}  {}  ({})\n", what.replace(['\n', '\r'], " "), if ok { "ok" } else { "refused or failed" });
    let mut o = std::fs::OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    { use std::os::unix::fs::OpenOptionsExt; o.mode(0o600); }
    if let Ok(mut f) = o.open(&p) { let _ = f.write_all(line.as_bytes()); }
}

/// Shows the log in the file manager (made empty first, so there is always something to show).
pub fn reveal() -> Result<serde_json::Value, String> {
    let p = path();
    if !p.exists() { let _ = std::fs::create_dir_all(crate::paths::data_dir()); let _ = crate::paths::write_private(&p, ""); }
    use crate::proc::no_window;
    use std::process::Command;
    let r = if cfg!(target_os = "macos") { no_window(&mut Command::new("/usr/bin/open")).arg("-R").arg(&p).spawn() }
        else if cfg!(windows) { no_window(&mut Command::new("notepad")).arg(&p).spawn() }
        else { no_window(&mut Command::new("xdg-open")).arg(&p).spawn() };
    r.map(|_| serde_json::json!(true)).map_err(|e| format!("Couldn't show the access log: {e}"))
}

/// The line for one personal-data call.
pub fn describe(op: &str, a: &serde_json::Value, result: &Result<serde_json::Value, String>) -> String {
    let s = |k: &str| a.get(k).and_then(|v| v.as_str()).unwrap_or("").chars().take(200).collect::<String>();
    match op {
        "findMyFiles" => format!("searched files for \"{}\"{}", s("query"), if s("type").is_empty() { String::new() } else { format!(" ({})", s("type")) }),
        "readFoundFile" => format!("read file {}", s("path")),
        "foundFile" => format!("{} file {}", match s("action").as_str() { "open" => "opened", "reveal" => "showed in folder", _ => "made a preview of" }, s("path")),
        "searchMail" => format!("searched mail for \"{}\"{}", s("query"),
            if crate::PERSONAL.gmail.connected() { " in Gmail (the search words went to Google)" } else if cfg!(windows) { " in Outlook" } else { " in Apple Mail" }),
        "readMail" | "foundMail" => {
            let id = match a.get("id") { Some(serde_json::Value::String(x)) => x.clone(), Some(v) => v.to_string(), None => String::new() };
            let what = result.as_ref().ok().map(|m| format!(": from {}, \"{}\"", m["from"].as_str().unwrap_or(""), m["subject"].as_str().unwrap_or(""))).filter(|_| op == "readMail").unwrap_or_default();
            format!("{} email {id}{what}", if op == "readMail" { "read" } else { "opened in the mail app" })
        }
        "calendar" => format!("read calendar {} to {}", s("from"), s("to")),
        _ => op.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn lines_say_what_was_looked_at_not_what_it_said() {
        assert_eq!(super::describe("findMyFiles", &json!({"query": "lease", "type": "pdf"}), &Ok(json!([]))), "searched files for \"lease\" (pdf)");
        assert_eq!(super::describe("readFoundFile", &json!({"path": "~/Documents/a.pdf"}), &Ok(json!("secret text"))), "read file ~/Documents/a.pdf");
        let m = json!({"from": "Shop <a@b.c>", "subject": "Refund", "body": "secret body"});
        let line = super::describe("readMail", &json!({"id": "1003"}), &Ok(m));
        assert_eq!(line, "read email 1003: from Shop <a@b.c>, \"Refund\"");
        assert!(!line.contains("secret"));
    }
}
