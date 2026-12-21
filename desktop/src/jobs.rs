// Overnight jobs: a git worktree on its own branch, tools rooted there at low priority, and the
// computer kept awake until the job is done. A port of OvernightJob in app/main.swift.
use crate::{paths, tools::Tools};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

pub struct Job {
    pub id: String,
    pub branch: String,
    pub folder: PathBuf,
    pub work: PathBuf,
    pub repo: Tools,
    pub tools: Tools,
    /// Commands the person allowed for this job; the host checks every one (check_command).
    pub allowed: Vec<String>,
    awake: Option<Child>,
}

// ---------- the overnight allow-list, checked by the host ----------
// The same rules as checkCommand in web/overnight.js, so a page that went wrong still can't run
// anything else. Both are tested against tests/fixtures/overnight-commands.json.

fn shell_problem(c: &str) -> Option<&'static str> {
    use regex::Regex;
    if c.contains('\n') || c.contains('\r') { return Some("more than one line"); }
    if c.contains('`') || c.contains('$') { return Some("a $ or backtick"); }
    if c.contains("<(") || c.contains(">(") { return Some("process substitution"); }
    let rest = c.replace("&&", " ");
    let rest = Regex::new(r"\d?>&\d").unwrap().replace_all(&rest, " ");
    let rest = Regex::new(r"\d?>\s*/dev/null").unwrap().replace_all(&rest, " ");
    let rest = Regex::new(r"<\s*/dev/null").unwrap().replace_all(&rest, " ");
    if rest.contains('&') { return Some("a background &"); }
    if rest.contains('<') || rest.contains('>') { return Some("redirection to a file"); }
    None
}

pub fn check_command(cmd: &str, allowed: &[String]) -> Result<(), String> {
    use regex::Regex;
    let c = cmd.trim();
    if c.is_empty() { return Err("Empty command.".into()); }
    let never = Regex::new(r"(^|\s)(sudo|curl|wget|ssh|scp|rsync|open|osascript|shutdown|reboot|launchctl|brew|pip install|npm install|npm i|gem install|cargo install|git push|git remote)\b|rm\s+-[a-z]*r[a-z]*f?\s+(/|~)").unwrap();
    if never.is_match(c) || shell_problem(c).is_some() {
        return Err(format!("Not run: overnight jobs never run commands like this ({}).", c.chars().take(80).collect::<String>()));
    }
    let prefixes: Vec<&str> = allowed.iter().map(|a| a.trim()).filter(|a| !a.is_empty()).collect();
    let plain = Regex::new(r"\d?>&\d").unwrap().replace_all(c, "");
    let plain = Regex::new(r"\d?>\s*/dev/null").unwrap().replace_all(&plain, "");
    let plain = Regex::new(r"<\s*/dev/null").unwrap().replace_all(&plain, "").to_string();
    let filters = Regex::new(r"^(head|tail|grep|egrep|sort|uniq|wc|cut|tr)(\s|$)").unwrap();
    let path_arg = Regex::new(r"(^|\s)(/|~|\.\.)").unwrap();
    let cd = Regex::new(r"^cd\s+\S+\s*$").unwrap();
    let cd_out = Regex::new(r"^cd\s+(/|~|\.\.)").unwrap();
    let chain = Regex::new(r"\|\||&&|;").unwrap();
    for link in chain.split(&plain).map(|p| p.trim()).filter(|p| !p.is_empty()) {
        for (i, raw) in link.split('|').map(|p| p.trim()).filter(|p| !p.is_empty()).enumerate() {
            if cd.is_match(raw) && !cd_out.is_match(raw) { continue; }
            if i > 0 && filters.is_match(raw) {
                let args = raw.splitn(2, char::is_whitespace).nth(1).unwrap_or("");
                if !path_arg.is_match(args) { continue; }
            }
            if !prefixes.iter().any(|a| raw == *a || raw.starts_with(&format!("{a} "))) {
                return Err(format!("Not run: \"{}\" isn't on the list of commands allowed for this overnight job.", raw.chars().take(80).collect::<String>()));
            }
        }
    }
    Ok(())
}

pub fn stamp() -> String {
    // yyyyMMdd-HHmm in local time, without a date library.
    let out = Command::new(if cfg!(windows) { "powershell" } else { "date" })
        .args(if cfg!(windows) { vec!["-NoProfile", "-Command", "Get-Date -Format yyyyMMdd-HHmm"] } else { vec!["+%Y%m%d-%H%M"] })
        .output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    if out.len() == 13 { out } else { format!("{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)) }
}

/// Keeps the computer from sleeping while this swper runs (macOS caffeinate, Linux systemd-inhibit).
pub fn keep_awake() -> Option<Child> {
    let pid = std::process::id().to_string();
    if cfg!(target_os = "macos") {
        Command::new("/usr/bin/caffeinate").args(["-i", "-w", &pid]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()
    } else if cfg!(target_os = "linux") {
        Command::new("systemd-inhibit").args(["--what=idle:sleep", "--who=swper", "--why=swper is working on an overnight job", "sleep", "infinity"])
            .stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()
    } else { None }   // Windows: phase 3 (SetThreadExecutionState)
}

pub fn on_battery() -> bool {
    if cfg!(target_os = "macos") {
        return Command::new("/usr/bin/pmset").args(["-g", "batt"]).output().map(|o| String::from_utf8_lossy(&o.stdout).contains("Battery Power")).unwrap_or(false);
    }
    if cfg!(target_os = "linux") {
        return std::fs::read_dir("/sys/class/power_supply").map(|rd| rd.flatten().any(|e| {
            std::fs::read_to_string(e.path().join("status")).map(|s| s.trim() == "Discharging").unwrap_or(false)
        })).unwrap_or(false);
    }
    false
}

impl Job {
    pub fn start(repo_root: &PathBuf) -> Result<Job, String> {
        let repo = Tools::at(repo_root.clone());
        if let Some(p) = repo.repo_problem() { return Err(format!("Overnight jobs need a git repository: {p}")); }
        let id = stamp();
        let branch = format!("swper/night-{id}");
        let name = repo_root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "project".into());
        let folder = paths::data_dir().join("jobs").join(format!("{name}-{id}"));
        let work = folder.join("work");
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let r = repo.git(&["worktree".into(), "add".into(), "-q".into(), "-b".into(), branch.clone(), work.to_string_lossy().to_string(), "HEAD".into()], 300.0);
        if r.code != 0 { return Err(format!("Couldn't set up the job's branch: {}", r.output.chars().take(300).collect::<String>())); }
        let mut tools = Tools::at(work.canonicalize().map_err(|e| e.to_string())?);
        tools.low_priority = true;
        Ok(Job { id, branch, folder, work, repo, tools, allowed: Vec::new(), awake: keep_awake() })
    }

    pub fn summary(&self) -> Value {
        let files: Vec<String> = std::fs::read_dir(&self.work).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default();
        let uncommitted = !self.repo.git(&["status".into(), "--porcelain".into()], 30.0).output.trim().is_empty();
        json!({"id": self.id, "branch": self.branch, "files": files, "onBattery": on_battery(), "uncommitted": uncommitted})
    }

    fn let_sleep(&mut self) { if let Some(mut c) = self.awake.take() { let _ = c.kill(); let _ = c.wait(); } }

    /// Commits what the job changed on its branch, saves the report, lets the computer sleep.
    pub fn finish(&mut self, task: &str, report: &str) -> Value {
        let t = &self.tools;
        let changed = !t.git(&["status".into(), "--porcelain".into()], 30.0).output.trim().is_empty();
        let mut stat = "(no changes)".to_string();
        if changed {
            t.git(&["add".into(), "-A".into()], 60.0);
            let title: String = task.chars().take(60).collect();
            t.git(&["-c".into(), "user.name=swper".into(), "-c".into(), "user.email=swper@localhost".into(), "commit".into(), "-q".into(), "-m".into(), format!("swper overnight job: {title}")], 120.0);
            stat = t.git(&["diff".into(), "--stat".into(), "HEAD~1".into(), "HEAD".into()], 30.0).output;
        }
        let md = format!("# Morning report\n\n**Task:** {task}\n**Branch:** {}\n\n{report}\n\n---\n```\n{stat}\n```\n", self.branch);
        let report_path = self.folder.join("REPORT.md");
        let _ = std::fs::write(&report_path, md);
        self.let_sleep();
        json!({"changed": changed, "stat": stat, "branch": self.branch, "report": report_path.to_string_lossy()})
    }

    pub fn diff(&self) -> String {
        crate::tools::cap_output(self.tools.git(&["show".into(), "--stat".into(), "--patch".into(), "HEAD".into()], 60.0).output)
    }

    /// Keep: the branch stays in the project to look at or merge. Discard: it's deleted.
    pub fn close(&mut self, keep: bool) -> Value {
        self.let_sleep();
        self.repo.git(&["worktree".into(), "remove".into(), "--force".into(), self.work.to_string_lossy().to_string()], 120.0);
        if !keep { self.repo.git(&["branch".into(), "-D".into(), self.branch.clone()], 30.0); }
        json!({"branch": self.branch, "kept": keep})
    }
}

impl Drop for Job {
    fn drop(&mut self) { self.let_sleep(); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_checks_the_allow_list_like_the_page() {
        let f: serde_json::Value = serde_json::from_str(include_str!("../../tests/fixtures/overnight-commands.json")).unwrap();
        let allowed: Vec<String> = f["allowed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        for c in f["ok"].as_array().unwrap() { let c = c.as_str().unwrap(); assert!(check_command(c, &allowed).is_ok(), "should run: {c:?} {:?}", check_command(c, &allowed)); }
        for c in f["refused"].as_array().unwrap() { let c = c.as_str().unwrap(); assert!(check_command(c, &allowed).is_err(), "should not run: {c:?}"); }
    }

    #[test]
    fn a_job_works_on_its_own_branch() {
        let dir = std::env::temp_dir().join(format!("swper-job-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        let root = dir.canonicalize().unwrap();
        let setup = Tools::at(root.clone()).run("git init -q && git add -A && git -c user.email=t@t -c user.name=t commit -qm init", 60.0).unwrap();
        assert_eq!(setup["code"], 0);
        let data = std::env::temp_dir().join(format!("swper-job-test-data-{}", std::process::id()));
        std::env::set_var("SWPER_TEST_DATA_DIR", &data);
        let mut job = Job::start(&root).unwrap();
        assert!(job.work.starts_with(&data));
        assert_eq!(job.summary()["uncommitted"], false);
        job.tools.write("a.txt", "two\n").unwrap();
        let low = job.tools.run("echo hi", 30.0).unwrap();
        assert_eq!(low["code"], 0, "{low}");
        let done = job.finish("Change a.txt", "Changed one line.");
        assert_eq!(done["changed"], true);
        assert!(std::fs::read_to_string(job.folder.join("REPORT.md")).unwrap().contains("Changed one line."));
        assert!(job.diff().contains("+two"));
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "one\n", "the project itself is untouched");
        let branch = job.branch.clone();
        job.close(false);
        let branches = Tools::at(root.clone()).run("git branch", 30.0).unwrap();
        assert!(!branches["output"].as_str().unwrap().contains(&branch));
    }
}
