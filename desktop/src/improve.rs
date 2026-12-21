// "Improve swper": runs tests/improve.cjs (see EVAL.md) from a swper checkout opened as the
// project, in the background, on this app's own model server. The loop measures swper on its
// practice tasks, lets swper propose one change on its own branch, measures that, and keeps it
// only if it helps; a kept change waits on its branch for the person to review and merge.
// Needs Node.js, which anyone working on swper's code has. Nothing leaves this computer.
use crate::jobs::{keep_awake, stamp};
use serde_json::{json, Value};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use crate::proc::no_window;

pub struct Run { child: Child, awake: Option<Child> }

/// "dev" when built with SWPER_EDITION=dev or run from a web folder (SWPER_WEB); else "release".
/// Only a dev edition changes itself: a release copy changes through tested updates.
pub fn edition() -> &'static str {
    if option_env!("SWPER_EDITION") == Some("dev") || crate::devweb::dir().is_some() { "dev" } else { "release" }
}

/// Is this folder a swper checkout that has the improvement loop, in a dev edition?
pub fn available(root: &Path) -> bool { edition() == "dev" && root.join("tests/improve.cjs").is_file() && root.join("web/agent.js").is_file() }

fn node() -> Option<String> {
    // Apps started from the Dock don't get the shell's PATH, so look in the usual places too.
    let mut c = vec!["node".to_string()];
    if cfg!(unix) { c.extend(["/opt/homebrew/bin/node", "/usr/local/bin/node", "/usr/bin/node"].map(String::from)); }
    c.into_iter().find(|n| no_window(&mut Command::new(n)).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false))
}

impl Run {
    pub fn start(root: &Path, url: &str, key_file: &Path, runs: u32) -> Result<Run, String> {
        if !available(root) { return Err("Open a swper checkout (with tests/improve.cjs) as the project first.".into()); }
        let node = node().ok_or("Improving swper needs Node.js (node), which isn't installed on this computer.")?;
        let out = root.join("build").join("improve").join(stamp());
        std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        let log = std::fs::File::create(out.join("run.log")).map_err(|e| e.to_string())?;
        let mut cmd = Command::new(node);
        no_window(&mut cmd);
        cmd.args(["tests/improve.cjs", "loop", "--url", url, "--key-file"]).arg(key_file)
            .args(["--runs", &runs.max(1).to_string(), "--out"]).arg(&out)
            .current_dir(root).stdin(Stdio::null())
            .stdout(log.try_clone().map_err(|e| e.to_string())?).stderr(log);
        #[cfg(unix)]
        { use std::os::unix::process::CommandExt; cmd.process_group(0); }   // stopping it stops the evals it runs too
        let child = cmd.spawn().map_err(|e| format!("Couldn't start the improvement loop: {e}"))?;
        Ok(Run { child, awake: keep_awake() })
    }

    pub fn running(&mut self) -> bool { matches!(self.child.try_wait(), Ok(None)) }

    pub fn stop(&mut self) {
        #[cfg(unix)]
        { let _ = no_window(&mut Command::new("kill")).args(["-TERM", &format!("-{}", self.child.id())]).status(); }
        #[cfg(not(unix))]
        { let _ = self.child.kill(); }
        let _ = self.child.wait();
        if let Some(mut a) = self.awake.take() { let _ = a.kill(); }
    }
}

impl Drop for Run { fn drop(&mut self) { if self.running() { self.stop(); } else if let Some(mut a) = self.awake.take() { let _ = a.kill(); } } }

/// The newest run's status.json in this checkout, with whether it is still running here.
pub fn status(root: &Path, run: Option<&mut Run>) -> Value {
    let running = run.map(|r| r.running()).unwrap_or(false);
    let dir = std::fs::read_dir(root.join("build/improve")).ok().and_then(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).max());
    let mut v = dir.as_ref().and_then(|d| std::fs::read_to_string(d.join("status.json")).ok()).and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or(json!({}));
    v["running"] = json!(running);
    v["available"] = json!(available(root));
    if let Some(d) = dir {
        if !running && v.get("phase").and_then(|p| p.as_str()).map(|p| p != "done" && p != "failed").unwrap_or(true) && v.get("started").is_some() {
            v["phase"] = json!("stopped");   // the app quit or the loop was stopped partway
        }
        v["report"] = json!(std::fs::read_to_string(d.join("report.md")).unwrap_or_default());
    }
    v
}

// ---------- every night ----------
// With "Every night" on (prefs improveNightly, for the checkout in improveRepo), the app starts
// the loop by itself between 1 and 5 am, at most once a day, on power, when nothing else runs
// and no change kept on an earlier night is still waiting for the person's review.

/// Why tonight's run should wait, or None when it may start. `now` is stamp() (yyyyMMdd-HHmm);
/// `runs` the names of earlier run folders (also stamps); `kept` unreviewed improve/* branches.
pub fn nightly_wait(now: &str, runs: &[String], on_battery: bool, kept: &[String]) -> Option<String> {
    let (day, hour) = (now.get(0..8).unwrap_or(""), now.get(9..11).and_then(|h| h.parse::<u32>().ok()).unwrap_or(99));
    if !(1..5).contains(&hour) { return Some("Next run tonight between 1 and 5 am".into()); }
    if runs.iter().any(|r| r.starts_with(day)) { return Some("Already ran tonight".into()); }
    if let Some(b) = kept.first() { return Some(format!("Waiting for you to review {b}")); }
    if on_battery { return Some("Waiting for power".into()); }
    None
}

pub fn run_names(root: &Path) -> Vec<String> {
    std::fs::read_dir(root.join("build/improve")).map(|rd| rd.flatten().filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default()
}

/// improve/* branches in the checkout: kept changes nobody has merged or deleted yet.
pub fn kept_branches(root: &Path) -> Vec<String> {
    let t = crate::tools::Tools::at(root.to_path_buf());
    let r = t.git(&["branch".into(), "--list".into(), "improve/*".into(), "--format=%(refname:short)".into()], 30.0);
    if r.code != 0 { return vec![]; }
    r.output.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::nightly_wait;
    #[test]
    fn nightly_runs_once_at_night_on_power_with_nothing_to_review() {
        let none: Vec<String> = vec![];
        assert!(nightly_wait("20261221-0130", &none, false, &none).is_none());
        assert!(nightly_wait("20261221-2330", &none, false, &none).is_some(), "not in the evening");
        assert!(nightly_wait("20261221-0500", &none, false, &none).is_some(), "not after 5");
        assert!(nightly_wait("20261221-0130", &["20261221-0110".into()], false, &none).unwrap().contains("Already"));
        assert!(nightly_wait("20261221-0130", &["20261220-0110".into()], false, &none).is_none(), "yesterday's run doesn't count");
        assert!(nightly_wait("20261221-0130", &none, true, &none).unwrap().contains("power"));
        assert!(nightly_wait("20261221-0130", &none, false, &["improve/x".into()]).unwrap().contains("review"));
    }
}
