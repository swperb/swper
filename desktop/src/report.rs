// Reporting a problem. Start-up problems: swper saves a report file and opens a new GitHub issue in
// the browser with a short summary filled in; the person presses Submit. Chat problems: reports
// are public on GitHub, so one person's problem becomes a test and a fix for everyone. The person
// sees the exact text first (web/agent.js publicReport leaves out mail, files, keys and email
// addresses; redact here swaps the home folder for ~) and posts it with one click: through gh when
// it is signed in, else the issue page opens with the report on the clipboard to paste.
// The issue page is this repository's (SWPER_ISSUES_URL, set at build time).

use crate::paths;
use serde_json::Value;

pub fn issues_url() -> Option<String> {
    std::env::var("SWPER_ISSUES_URL").ok().or(option_env!("SWPER_ISSUES_URL").map(String::from))
        .filter(|u| u.starts_with("https://") && !u.contains(['?', '#', ' ']))
}

fn enc(s: &str) -> String {
    s.bytes().map(|c| if c.is_ascii_alphanumeric() || b"-._~".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") }).collect()
}

/// A new-issue link with the title and text filled in (cut short to keep the link a safe length).
pub fn issue_link(base: &str, title: &str, body: &str) -> String {
    let title: String = title.chars().take(200).collect();
    let body: String = body.chars().take(5000).collect();
    format!("{base}?title={}&body={}", enc(&title), enc(&body))
}

/// The person's home folder and user name never go into a report: they become ~ and "you".
pub fn redact(text: &str) -> String {
    let home = paths::home().to_string_lossy().to_string();
    let mut t = if home.len() > 1 { text.replace(&home, "~") } else { text.to_string() };
    if let Some(user) = home.rsplit(['/', '\\']).next().filter(|u| u.len() >= 3) {
        t = t.replace(&format!("/{user}/"), "/you/").replace(&format!("\\{user}\\"), "\\you\\");
    }
    t
}

/// owner/repo of the issue page (https://github.com/OWNER/REPO/issues/new).
pub fn issues_repo(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://github.com/")?;
    let mut it = rest.split('/');
    let (o, r) = (it.next()?, it.next()?);
    let ok = |x: &str| !x.is_empty() && x.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    (ok(o) && ok(r)).then(|| format!("{o}/{r}"))
}

/// gh, if it is installed and signed in. A Mac app doesn't get the shell's PATH, so look where
/// Homebrew puts it too.
fn gh() -> Option<String> {
    for exe in ["gh", "/opt/homebrew/bin/gh", "/usr/local/bin/gh"] {
        let ok = crate::proc::no_window(&mut std::process::Command::new(exe)).args(["auth", "status"])
            .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
            .status().map(|s| s.success()).unwrap_or(false);
        if ok { return Some(exe.to_string()); }
    }
    None
}

/// Posts a public report as a new issue with gh. Ok(Some(url)) when posted, Ok(None) when gh
/// isn't there or isn't signed in (the caller falls back to the browser), Err when gh failed.
pub fn post_with_gh(repo: &str, title: &str, body_file: &std::path::Path) -> Result<Option<String>, String> {
    let Some(exe) = gh() else { return Ok(None) };
    let out = crate::proc::no_window(&mut std::process::Command::new(&exe))
        .args(["issue", "create", "-R", repo, "--title", title, "--body-file"]).arg(body_file)
        .stdin(std::process::Stdio::null()).output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    if !out.status.success() { return Err(format!("gh couldn't post it: {}", redact(String::from_utf8_lossy(&out.stderr).trim()))); }
    Ok(text.lines().map(str::trim).find(|l| l.starts_with("https://")).map(String::from).or(Some(String::new())))
}

fn log_tail(lines: usize) -> String {
    let text = std::fs::read_to_string(paths::log_dir().join("model-server.log")).unwrap_or_default();
    let keep: Vec<&str> = text.lines().filter(|l| !l.contains("unused tensor")).collect();
    keep[keep.len().saturating_sub(lines)..].join("\n")
}

/// A start-up problem: the saved report's path, and the issue's title and text.
pub fn startup(message: &str, detail: &str, machine: &Value) -> Result<(String, String, String), String> {
    let m = |k: &str| machine.get(k).map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string())).unwrap_or_else(|| "?".into());
    let summary = format!("swper {} · {} {} · {} · {} GB memory · GPU: {} ({} GB)", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH,
        m("cpu"), m("memoryGB"), if m("gpu").is_empty() { "none".into() } else { m("gpu") }, m("vramGB"));
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let name = format!("startup-{stamp}.md");
    let detail = redact(detail);
    let file = format!("# swper didn't start\n\n**What the person saw:** {message}\n\n**Details:** {}\n\n**This computer:** {summary}\n\n## Model server log (last 80 lines)\n\n```\n{}\n```\n",
        if detail.is_empty() { "(none)" } else { &detail }, redact(&log_tail(80)));
    let path = paths::data_dir().join("reports").join(&name);
    paths::write_private(&path, &file).map_err(|e| e.to_string())?;
    let title = format!("swper didn't start: {}", message.chars().take(90).collect::<String>());
    let body = format!("**What happened:** {message}\n\n**Details:** {}\n\n**This computer:** {summary}\n\n**Report file:** swper saved the full report, with the model server's log, as `{name}` in swper's reports folder. Drag it here to attach it (it has no chats or personal files).\n\n### Anything else?\n\n(What were you doing when it happened?)",
        if detail.is_empty() { "(none)" } else { &detail });
    Ok((path.to_string_lossy().to_string(), title, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_leave_out_the_home_folder_and_make_safe_links() {
        let home = paths::home().to_string_lossy().to_string();
        let r = redact(&format!("could not open {home}/Library/swper/models/m.gguf"));
        assert!(!r.contains(&home) && r.contains("~/Library"));
        let link = issue_link("https://github.com/o/r/issues/new", "swper didn't start: a & b", "line 1\nline 2 #3");
        assert!(link.starts_with("https://github.com/o/r/issues/new?title=swper%20didn%27t%20start%3A%20a%20%26%20b&body=line%201%0Aline%202%20%233"));
        assert!(issue_link("https://x/new", "t", &"é".repeat(9000)).len() < 5000 * 6 + 100);
        assert_eq!(issues_repo("https://github.com/swperb/swper/issues/new").as_deref(), Some("swperb/swper"));
        assert_eq!(issues_repo("https://example.com/a/b/issues/new"), None);
        assert_eq!(issues_repo("https://github.com/a b/c/issues/new"), None);
    }
}
