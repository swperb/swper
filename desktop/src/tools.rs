// Project tools: list, read, write, search, find, git and run, inside the open project folder.
// A port of Tools in app/main.swift; keep the rules the same (and the same as nodeTools in
// tests/run_evals.cjs).
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const SKIP_DIRS: &[&str] = &[".git", "node_modules", "__pycache__", ".venv", "venv", ".DS_Store", ".build", "dist", "build"];
const GIT_COMMANDS: &[&str] = &["status", "diff", "log", "show", "blame"];
const GIT_DENY: &[&str] = &["--output", "--exec", "--no-index", "--git-dir", "--work-tree", "--upload-pack", "--ext-diff", "--textconv",
    "--contents", "--config", "--namespace", "--super-prefix", "--open-files-in-pager", "--paginate", "--show-signature"];

pub struct Tools {
    pub root: Option<PathBuf>,
    /// Overnight jobs run commands at background priority, so the computer stays cool and quiet.
    pub low_priority: bool,
}

pub struct Run { pub code: i32, pub output: String, pub timed_out: bool }

/// Removes . and .. by name, without touching the disk ("a/n/../../b" is "b").
fn lexical(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => { if !out.pop() { out.push(".."); } }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Resolves . and .. and symlinks as far as the path exists, so a link can't lead outside.
/// The .. are removed by name first: a path through a folder that doesn't exist yet
/// ("new/../../x") would otherwise keep them, pass the inside-the-project check, and land
/// outside the project once the folder was created.
fn canonical(p: &Path) -> PathBuf {
    if let Ok(c) = p.canonicalize() { return c; }
    let p = &lexical(p);
    if let Ok(c) = p.canonicalize() { return c; }
    // A file that doesn't exist yet: canonicalize the nearest existing parent.
    let mut tail = Vec::new();
    let mut cur = p.to_path_buf();
    while !cur.exists() {
        match cur.file_name() { Some(n) => tail.push(n.to_os_string()), None => break }
        if !cur.pop() { break; }
    }
    let mut base = cur.canonicalize().unwrap_or(cur);
    for n in tail.iter().rev() {
        if n == ".." { base.pop(); } else if n != "." { base.push(n); }
    }
    base
}

pub fn cap_output(s: String) -> String {
    let n = s.chars().count();
    if n <= 20_000 { return s; }
    let head: String = s.chars().take(8000).collect();
    let tail: String = s.chars().skip(n - 12_000).collect();
    format!("{head}\n... [output cut] ...\n{tail}")
}

/// Runs a program with a time limit, collecting up to 2 MB of output (stdout and stderr together).
pub fn run_process(exe: &str, args: &[String], cwd: &Path, timeout: f64, env: Option<&Vec<(String, String)>>) -> Run {
    let mut cmd = Command::new(exe);
    cmd.args(args).current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(env) = env { cmd.env_clear(); for (k, v) in env { cmd.env(k, v); } }
    #[cfg(unix)]
    { use std::os::unix::process::CommandExt; cmd.process_group(0); }   // so a timeout kills its children too
    let mut child = match cmd.spawn() { Ok(c) => c, Err(e) => return Run { code: -1, output: format!("Could not start: {e}"), timed_out: false } };
    // Each pipe is read on its own thread into a shared buffer. A program the command left running
    // in the background (`server &`, a daemon) keeps the pipes open after the command exits, so the
    // output is taken a moment after exit instead of waiting for the pipes to close (that waited forever).
    let mut shared: Vec<std::sync::Arc<std::sync::Mutex<(Vec<u8>, bool)>>> = Vec::new();
    for pipe in [child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>), child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>)].into_iter().flatten() {
        let slot = std::sync::Arc::new(std::sync::Mutex::new((Vec::new(), false)));
        shared.push(slot.clone());
        std::thread::spawn(move || {
            let mut pipe = pipe; let mut chunk = [0u8; 65536];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => { let mut s = slot.lock().unwrap(); if s.0.len() < 2_000_000 { s.0.extend_from_slice(&chunk[..n]) } }
                }
            }
            slot.lock().unwrap().1 = true;
        });
    }
    let deadline = Instant::now() + Duration::from_secs_f64(timeout.max(1.0));
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if Instant::now() > deadline => {
                timed_out = true;
                #[cfg(unix)]
                { let _ = Command::new("kill").args(["-KILL", "--", &format!("-{}", child.id())]).status(); }   // "--": a group id, on Linux too
                let _ = child.kill();
                break child.wait().ok();
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => break None,
        }
    };
    let grace = Instant::now() + Duration::from_secs(2);
    while Instant::now() < grace && !shared.iter().all(|s| s.lock().unwrap().1) { std::thread::sleep(Duration::from_millis(20)); }
    let mut out = Vec::new();
    for s in &shared { out.extend_from_slice(&s.lock().unwrap().0); }
    Run { code: status.and_then(|s| s.code()).unwrap_or(-1), output: String::from_utf8_lossy(&out).to_string(), timed_out }
}

fn git_installed() -> bool {
    // On a Mac without developer tools, /usr/bin/git is a stub that pops up an install dialog.
    if cfg!(target_os = "macos") {
        return Command::new("/usr/bin/xcode-select").arg("-p").stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
    }
    Command::new("git").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

/// "*.js" matches a file name; "src/**/*.js" matches a path. No wildcard: part of the name.
fn glob_regex(pattern: &str) -> Option<Regex> {
    if !pattern.contains('*') && !pattern.contains('?') { return Regex::new(&format!("(?i){}", regex::escape(pattern))).ok(); }
    let c: Vec<char> = pattern.chars().collect();
    let (mut re, mut i) = (String::new(), 0);
    while i < c.len() {
        if c[i] == '*' && i + 1 < c.len() && c[i + 1] == '*' {
            i += 1;
            if i + 1 < c.len() && c[i + 1] == '/' { i += 1; re.push_str("(?:.*/)?"); } else { re.push_str(".*"); }
        } else if c[i] == '*' { re.push_str("[^/]*"); }
        else if c[i] == '?' { re.push_str("[^/]"); }
        else { re.push_str(&regex::escape(&c[i].to_string())); }
        i += 1;
    }
    Regex::new(&format!("(?i)^{re}$")).ok()
}

impl Tools {
    pub fn at(root: PathBuf) -> Tools { Tools { root: Some(root), low_priority: false } }
    fn root(&self) -> Result<&PathBuf, String> { self.root.as_ref().ok_or_else(|| "No project folder is open.".to_string()) }

    pub fn resolve(&self, rel: Option<&str>) -> Result<PathBuf, String> {
        let root = self.root()?;
        let r = rel.unwrap_or(".");
        let p = if Path::new(r).is_absolute() { PathBuf::from(r) } else { root.join(r) };
        let p = canonical(&p);
        if p == *root || p.starts_with(root) { Ok(p) } else { Err("That path is outside the project folder.".into()) }
    }

    fn rel_path(&self, p: &Path) -> String {
        let root = self.root.as_ref().unwrap();
        if p == root { ".".into() } else { p.strip_prefix(root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default() }
    }

    pub fn list(&self, rel: Option<&str>, depth: i64) -> Result<String, String> {
        let base = self.resolve(rel)?;
        let mut out = Vec::new();
        fn walk(t: &Tools, dir: &Path, d: i64, out: &mut Vec<String>) {
            let Ok(rd) = std::fs::read_dir(dir) else { return };
            let mut items: Vec<_> = rd.flatten().map(|e| e.path()).collect();
            items.sort();
            for item in items {
                let name = item.file_name().unwrap_or_default().to_string_lossy().to_string();
                if SKIP_DIRS.contains(&name.as_str()) || out.len() > 400 { continue; }
                // A link that leads outside the project isn't listed (it couldn't be read anyway).
                let real = canonical(&item);
                if t.root.as_ref().map_or(false, |r| !real.starts_with(r)) { continue; }
                let is_dir = item.is_dir();
                out.push(t.rel_path(&real) + if is_dir { "/" } else { "" });
                if is_dir && d > 1 { walk(t, &item, d - 1, out); }
            }
        }
        walk(self, &base, depth.clamp(1, 4), &mut out);
        Ok(if out.is_empty() { "(empty)".into() } else { out.join("\n") })
    }

    pub fn read(&self, rel: &str) -> Result<String, String> {
        let p = self.resolve(Some(rel))?;
        let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        if size > 500_000 { return Err(format!("The file is too large to read ({} KB).", size / 1000)); }
        let data = std::fs::read(&p).map_err(|_| format!("File not found: {rel}"))?;
        String::from_utf8(data).map_err(|_| format!("Not a text file: {rel}"))
    }

    pub fn write(&self, rel: &str, content: &str) -> Result<String, String> {
        let p = self.resolve(Some(rel))?;
        let existed = p.exists();
        if let Some(d) = p.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
        let tmp = p.with_file_name(format!(".{}.swper-tmp", p.file_name().unwrap_or_default().to_string_lossy()));
        std::fs::write(&tmp, content).and_then(|_| std::fs::rename(&tmp, &p)).map_err(|e| e.to_string())?;
        Ok(if existed { "updated" } else { "created" }.into())
    }

    /// git that cannot run anything else, even in a hostile repo: no pager, hooks, fsmonitor,
    /// system config or prompts, and it never looks above the project folder for a repo.
    pub fn git(&self, args: &[String], timeout: f64) -> Run { self.git_env(args, timeout, &[]) }

    fn git_env(&self, args: &[String], timeout: f64, extra: &[(&str, String)]) -> Run {
        let root = self.root.as_ref().unwrap();
        let mut env: Vec<(String, String)> = std::env::vars().filter(|(k, _)| !k.starts_with("GIT_")).collect();
        for (k, v) in extra { env.push((k.to_string(), v.clone())); }
        for (k, v) in [("GIT_PAGER", "cat"), ("GIT_CONFIG_NOSYSTEM", "1"), ("GIT_TERMINAL_PROMPT", "0"), ("GIT_OPTIONAL_LOCKS", "0")] { env.push((k.into(), v.into())); }
        env.push(("GIT_CEILING_DIRECTORIES".into(), root.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()));
        // A repo's own config can name programs git runs: hooks, fsmonitor, and the signature
        // programs (gpg.*), which `log` runs to check signatures. All are turned off here.
        let mut a: Vec<String> = ["--no-pager", "-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null", "-c", "color.ui=false",
            "-c", "gpg.program=false", "-c", "gpg.openpgp.program=false", "-c", "gpg.ssh.program=false", "-c", "gpg.x509.program=false",
            "-c", "log.showSignature=false", "-c", "commit.gpgSign=false", "-c", "tag.gpgSign=false", "-c", "core.sshCommand=false"]
            .iter().map(|s| s.to_string()).collect();
        a.extend_from_slice(args);
        run_process("git", &a, root, timeout, Some(&env))
    }

    /// None if git tools may run here, else the reason.
    pub fn repo_problem(&self) -> Option<String> {
        if !git_installed() { return Some("git is not installed on this computer.".into()); }
        let top = self.git(&["rev-parse".into(), "--show-toplevel".into()], 30.0);
        let root = self.root.as_ref().unwrap();
        if top.code != 0 || canonical(Path::new(top.output.trim())) != *root { return Some("This project folder is not the top of a git repository.".into()); }
        let keys = self.git(&["config".into(), "--local".into(), "--includes".into(), "--name-only".into(), "--list".into()], 30.0).output;
        let filter = Regex::new(r"(?i)^filter\..+\.(clean|smudge|process)$").unwrap();
        if keys.lines().any(|k| filter.is_match(k)) {
            return Some("This repository's own git settings run filter commands, so the git tool is off here. Use run_command (the user will be asked).".into());
        }
        None
    }

    pub fn search(&self, pattern: &str, rel: Option<&str>, glob: &str, ignore_case: bool) -> Result<String, String> {
        let p = self.resolve(rel)?;
        let rel_base = self.rel_path(&p);
        let root = self.root()?.clone();
        let mut r = if self.repo_problem().is_none() {
            let spec = if !p.is_dir() || glob.is_empty() { rel_base.clone() }
                else { format!(":(glob){}**/{}", if rel_base == "." { String::new() } else { rel_base.clone() + "/" }, glob) };
            let mut a: Vec<String> = vec!["grep".into(), "-n".into(), "-I".into(), "-E".into()];
            if ignore_case { a.push("-i".into()); }
            a.extend(["--no-textconv", "--untracked", "--max-count", "5", "-e", pattern, "--", &spec].iter().map(|s| s.to_string()));
            self.git(&a, 30.0)
        } else {
            // No git: a plain walk with a regex.
            let re = regex::RegexBuilder::new(pattern).case_insensitive(ignore_case).build().map_err(|e| format!("search failed: {e}"))?;
            let globre = if glob.is_empty() { None } else { glob_regex(glob) };
            let mut lines = Vec::new();
            for f in self.all_files(&p) {
                if let Some(g) = &globre { if !g.is_match(Path::new(&f).file_name().unwrap_or_default().to_string_lossy().as_ref()) { continue; } }
                let Ok(text) = std::fs::read_to_string(root.join(&f)) else { continue };
                let mut n = 0;
                for (i, l) in text.lines().enumerate() { if re.is_match(l) { lines.push(format!("{f}:{}:{l}", i + 1)); n += 1; if n >= 5 { break; } } }
                if lines.len() > 1000 { break; }
            }
            Run { code: if lines.is_empty() { 1 } else { 0 }, output: lines.join("\n"), timed_out: false }
        };
        if r.code > 1 { return Ok(format!("search failed: {}", r.output.chars().take(500).collect::<String>())); }
        r.output = r.output.replace('\r', "");
        let lines: Vec<String> = r.output.lines().map(|l| if l.chars().count() > 300 { l.chars().take(300).collect::<String>() + " …" } else { l.to_string() }).collect();
        let mut out = lines.iter().take(100).cloned().collect::<Vec<_>>().join("\n");
        if lines.len() > 100 { out += &format!("\n[{} more matches not shown; narrow with path or glob]", lines.len() - 100); }
        Ok(out)
    }

    fn all_files(&self, base: &Path) -> Vec<String> {
        let mut files = Vec::new();
        fn walk(t: &Tools, dir: &Path, files: &mut Vec<String>) {
            let Ok(rd) = std::fs::read_dir(dir) else { return };
            for e in rd.flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().to_string();
                if SKIP_DIRS.contains(&name.as_str()) || files.len() >= 50_000 { continue; }
                if p.is_dir() { walk(t, &p, files); } else if p.is_file() { files.push(t.rel_path(&canonical(&p))); }
            }
        }
        walk(self, base, &mut files);
        files
    }

    pub fn find(&self, pattern: &str, rel: Option<&str>) -> Result<String, String> {
        let base = self.resolve(rel)?;
        let re = glob_regex(pattern).ok_or("Bad file pattern.")?;
        let by_path = pattern.contains('/');
        let root = self.root()?.clone();
        let files: Vec<String> = if self.repo_problem().is_none() {
            let out = self.git(&["ls-files".into(), "-z".into(), "--cached".into(), "--others".into(), "--exclude-standard".into(), "--".into(), self.rel_path(&base)], 120.0).output;
            let mut seen = HashSet::new();
            out.split('\0').filter(|f| !f.is_empty() && seen.insert(f.to_string()) && root.join(f).exists()).map(String::from).collect()
        } else { self.all_files(&base) };
        let rb = self.rel_path(&base);
        let prefix = if rb == "." { String::new() } else { rb + "/" };
        let mut hits: Vec<String> = files.into_iter().filter(|f| {
            let r = f.strip_prefix(&prefix).unwrap_or(f);
            let subject = if by_path { r.to_string() } else { r.rsplit('/').next().unwrap_or(r).to_string() };
            re.is_match(&subject)
        }).collect();
        hits.sort();
        let mut out = hits.iter().take(200).cloned().collect::<Vec<_>>().join("\n");
        if hits.len() > 200 { out += &format!("\n[{} more files match; use a more specific pattern or path]", hits.len() - 200); }
        Ok(out)
    }

    pub fn git_tool(&self, command: &str, args: &[String]) -> Result<Value, String> {
        self.root()?;
        if !GIT_COMMANDS.contains(&command) {
            return Ok(json!({"code": 2, "output": "Only these git commands are allowed: status, diff, log, show, blame. Use run_command for anything else."}));
        }
        if let Some(p) = self.repo_problem() { return Ok(json!({"code": 2, "output": p})); }
        let short_opt = Regex::new("^-[cCoO]").unwrap();
        let mut after = false;
        for a in args {
            if a == "--" { after = true; continue; }
            if !after && a.starts_with('-') {
                if GIT_DENY.iter().any(|d| a == d || a.starts_with(&format!("{d}="))) || short_opt.is_match(a) {
                    return Ok(json!({"code": 2, "output": format!("The option {a} is not allowed here. Use run_command if you really need it.")}));
                }
                continue;
            }
            if after || Path::new(a).is_absolute() || a.split(['/', '\\']).any(|s| s == "..") {
                if self.resolve(Some(a)).is_err() { return Ok(json!({"code": 2, "output": format!("{a}: path is outside the project folder")})); }
            }
        }
        let mut full: Vec<String> = vec![command.to_string()];
        if command != "status" { full.push("--no-ext-diff".into()); full.push("--no-textconv".into()); }
        full.extend_from_slice(args);
        let r = self.git(&full, 30.0);
        Ok(json!({"code": r.code, "output": cap_output(r.output)}))
    }

    /// The branch and uncommitted changes (lines added and removed per file), for the panel.
    /// Not a repository: no branch and no changes.
    pub fn project_info(&self) -> Result<Value, String> {
        self.root()?;
        if self.repo_problem().is_some() { return Ok(json!({"branch": "", "changes": []})); }
        let branch = self.git(&["rev-parse".into(), "--abbrev-ref".into(), "HEAD".into()], 30.0).output.trim().to_string();
        let mut changes = Vec::new();
        for l in self.git(&["diff".into(), "--numstat".into(), "--no-ext-diff".into(), "--no-textconv".into(), "HEAD".into()], 30.0).output.lines() {
            let p: Vec<&str> = l.splitn(3, '\t').collect();
            if p.len() == 3 { changes.push(json!({"path": p[2], "add": p[0].parse::<u64>().unwrap_or(0), "del": p[1].parse::<u64>().unwrap_or(0)})); }
        }
        for f in self.git(&["ls-files".into(), "--others".into(), "--exclude-standard".into()], 30.0).output.lines().take(50) {
            let n = std::fs::read_to_string(self.root.as_ref().unwrap().join(f)).map(|t| t.lines().count()).unwrap_or(0);
            changes.push(json!({"path": f, "add": n, "del": 0}));
        }
        Ok(json!({"branch": if branch == "HEAD" { String::new() } else { branch }, "changes": changes}))
    }

    pub fn run(&self, command: &str, timeout: f64) -> Result<Value, String> {
        let root = self.root()?;
        let r = if cfg!(windows) {
            run_process("cmd", &["/C".to_string(), command.to_string()], root, timeout, None)
        } else {
            // A login shell, so the person's usual PATH (python, node, ...) works.
            let shell = if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/bash" };
            let pre = if shell.ends_with("zsh") { "setopt pipefail; " } else { "set -o pipefail; " };
            let line = format!("{pre}{command}");
            if self.low_priority && cfg!(target_os = "macos") {
                run_process("/usr/sbin/taskpolicy", &["-b".into(), shell.into(), "-lc".into(), line], root, timeout, None)
            } else if self.low_priority {
                run_process("nice", &["-n".into(), "19".into(), shell.into(), "-lc".into(), line], root, timeout, None)
            } else {
                run_process(shell, &["-lc".to_string(), line], root, timeout, None)
            }
        };
        Ok(json!({"code": r.code, "output": cap_output(r.output), "timedOut": r.timed_out}))
    }

    /// A project check that runs without asking (the page's autoRunCheck), in a sandbox: no
    /// internet, and writes only to the project, temp folders and the toolchains' own caches.
    /// Mac only (sandbox-exec); elsewhere the page asks instead. When the sandbox is what stopped
    /// it (a package download, a write elsewhere), sandboxBlocked tells the page to ask next time.
    pub fn run_sandboxed(&self, command: &str, timeout: f64) -> Result<Value, String> {
        if !cfg!(target_os = "macos") { return Err("No sandbox on this system.".into()); }
        let root = self.root()?;
        let home = crate::paths::home();
        let q = |p: &Path| format!("\"{}\"", p.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\""));
        let caches = [".nuget", ".dotnet", ".local/share/NuGet", ".cargo", ".npm", ".pnpm-store", ".yarn", ".bun", ".cache", "Library/Caches",
                      "Library/Developer", ".gradle", ".m2", "go", ".swiftpm", ".fpm", ".julia", ".stack", ".cabal", ".gem", ".bundle"];
        let writable: Vec<String> = std::iter::once(q(root)).chain(caches.iter().map(|c| q(&home.join(c)))).map(|p| format!("(subpath {p})")).collect();
        let profile = format!("(version 1)\n(allow default)\n(deny network-outbound)\n(allow network-outbound (remote unix-socket))\n(allow network-outbound (remote ip \"localhost:*\"))\n(deny file-write*)\n(allow file-write* {} (subpath \"/private/tmp\") (subpath \"/private/var/folders\") (literal \"/dev/null\") (regex #\"^/dev/tty\") (regex #\"^/dev/fd/\"))\n", writable.join(" "));
        // SwiftPM sandboxes its own manifest builds, and macOS can't nest sandboxes; this one is stricter.
        let mut cmd = command.to_string();
        if regex::Regex::new(r"^swift (build|test)\b").unwrap().is_match(&cmd) && !cmd.contains("--disable-sandbox") { cmd.push_str(" --disable-sandbox"); }
        let line = format!("setopt pipefail; {cmd}");
        let r = run_process("/usr/bin/sandbox-exec", &["-p".into(), profile, "/bin/zsh".into(), "-lc".into(), line], root, timeout, None);
        let blocked = r.code != 0 && sandbox_blocked(&r.output);
        let mut out = cap_output(r.output);
        if blocked { out.push_str("\n\n[swper note: this check ran in swper's sandbox, without the internet and with writes only inside the project, and that is what stopped it (a download or a write elsewhere). Run it again: this time it asks the person first and runs normally.]"); }
        Ok(json!({"code": r.code, "output": out, "timedOut": r.timed_out, "sandboxed": true, "sandboxBlocked": blocked}))
    }
}

/// Where checkpoints live: a ref of swper's own. Not a branch, tag or stash, so the person's
/// branch, staging area and history are never touched, and `git log` doesn't show them.
pub const CHECKPOINTS: &str = "refs/swper/checkpoints";

impl Tools {
    fn g(&self, args: &[&str], index: &Path) -> Result<String, String> {
        let a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let r = self.git_env(&a, 60.0, &[("GIT_INDEX_FILE", index.to_string_lossy().to_string())]);
        if r.code == 0 { Ok(r.output.trim().to_string()) } else { Err(r.output.trim().to_string()) }
    }

    /// The project as it is now (tracked and new files, minus .gitignore'd ones) as a tree, using
    /// an index of its own, so the person's staging area is left alone.
    fn tree_now(&self, index: &Path) -> Result<String, String> {
        if self.g(&["rev-parse", "--verify", "-q", "HEAD"], index).is_ok() { self.g(&["read-tree", "HEAD"], index)?; }
        self.g(&["add", "-A", "--", "."], index)?;
        self.g(&["write-tree"], index)
    }

    fn temp_index(&self) -> PathBuf {
        std::env::temp_dir().join(format!("swper-index-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)))
    }

    /// Saves the project as a checkpoint (after a build or test passed). Nothing new if nothing changed.
    pub fn checkpoint(&self, label: &str) -> Result<Value, String> {
        self.root()?;
        let index = self.temp_index();
        let r = (|| {
            if self.g(&["rev-parse", "--is-inside-work-tree"], &index).ok().as_deref() != Some("true") { return Err("Not a git project.".to_string()); }
            let tree = self.tree_now(&index)?;
            let parent = self.g(&["rev-parse", "--verify", "-q", CHECKPOINTS], &index).ok();
            if let Some(p) = &parent {
                if self.g(&["rev-parse", &format!("{p}^{{tree}}")], &index).ok().as_deref() == Some(tree.as_str()) {
                    return Ok(json!({"id": p, "new": false}));
                }
            }
            let base = parent.clone().or_else(|| self.g(&["rev-parse", "--verify", "-q", "HEAD"], &index).ok());
            let mut args = vec!["-c", "user.name=swper", "-c", "user.email=swper@localhost", "commit-tree", tree.as_str(), "-m", label];
            if let Some(b) = &base { args.extend(["-p", b.as_str()]); }
            let id = self.g(&args, &index)?;
            self.g(&["update-ref", CHECKPOINTS, &id], &index)?;
            Ok(json!({"id": id, "new": true}))
        })();
        let _ = std::fs::remove_file(&index);
        r
    }

    /// Puts the project's files back as they were at a checkpoint. First saves how they are now,
    /// so going back can be undone too. Files made since are removed; .gitignore'd files stay.
    pub fn checkpoint_restore(&self, id: &str) -> Result<Value, String> {
        let root = self.root()?.to_path_buf();
        if !regex::Regex::new(r"^[0-9a-f]{40,64}$").unwrap().is_match(id) { return Err("Not a checkpoint.".into()); }
        let index = self.temp_index();
        let r = (|| {
            // Only swper's own checkpoints, nothing else in the repo.
            self.g(&["merge-base", "--is-ancestor", id, CHECKPOINTS], &index).map_err(|_| "Not one of swper's checkpoints.".to_string())?;
            let before = self.checkpoint("Before going back")?;
            let now = self.tree_now(&index)?;
            let added = self.g(&["diff-tree", "-r", "--name-only", "--no-renames", "--diff-filter=A", id, &now], &index)?;
            for f in added.lines().filter(|l| !l.is_empty()) {
                let p = root.join(f);
                if p.starts_with(&root) && !f.split('/').any(|c| c == "..") { let _ = std::fs::remove_file(&p); }
            }
            self.g(&["read-tree", id], &index)?;
            self.g(&["checkout-index", "-a", "-f"], &index)?;
            Ok(json!({"restored": id, "undo": before["id"]}))
        })();
        let _ = std::fs::remove_file(&index);
        r
    }
}

/// Signs that the sandbox (not the code) stopped a command.
pub fn sandbox_blocked(output: &str) -> bool {
    regex::Regex::new(r"(?i)operation not permitted|unable to load the service index|could not resolve host|nodename nor servname|network is unreachable|failed to (download|fetch)|getaddrinfo|ENOTFOUND|EAI_AGAIN|read-only file system|deny\(1\)").unwrap().is_match(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoints_leave_the_branch_alone_and_go_back() {
        let (root, t) = project();
        let git = |a: &[&str]| { let r = t.git(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>(), 30.0); assert_eq!(r.code, 0, "{a:?}: {}", r.output); r.output };
        git(&["init", "-q"]); git(&["-c", "user.name=t", "-c", "user.email=t@t", "add", "-A"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "start"]);
        let head = git(&["rev-parse", "HEAD"]);
        std::fs::write(root.join("src/app.js"), "const answer = 43;\n").unwrap();
        std::fs::write(root.join("src/new.js"), "ok\n").unwrap();
        let c1 = t.checkpoint("tests passed").unwrap();
        assert_eq!(c1["new"], true);
        assert_eq!(t.checkpoint("again").unwrap()["new"], false, "nothing changed, nothing new");
        assert_eq!(git(&["rev-parse", "HEAD"]), head, "the branch is untouched");
        assert_eq!(git(&["status", "--porcelain"]).lines().count(), 2, "the staging area is untouched");
        assert!(git(&["branch", "--list"]).lines().count() == 1 && git(&["stash", "list"]).is_empty());
        // Then it breaks things, and makes another file.
        std::fs::write(root.join("src/app.js"), "broken(\n").unwrap();
        std::fs::write(root.join("src/junk.js"), "x\n").unwrap();
        let back = t.checkpoint_restore(c1["id"].as_str().unwrap()).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("src/app.js")).unwrap(), "const answer = 43;\n");
        assert!(root.join("src/new.js").exists() && !root.join("src/junk.js").exists());
        // And going back can be undone.
        t.checkpoint_restore(back["undo"].as_str().unwrap()).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("src/app.js")).unwrap(), "broken(\n");
        assert!(root.join("src/junk.js").exists());
        assert!(t.checkpoint_restore(&head.trim().to_string()).is_ok(), "HEAD is an ancestor of the checkpoints, fine");
        assert!(t.checkpoint_restore("0123456789012345678901234567890123456789").is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn checks_run_sandboxed() {
        let (root, t) = project();
        let r = t.run_sandboxed("echo made > out.txt && cat out.txt", 30.0).unwrap();
        assert_eq!(r["code"], 0, "{r}");
        assert!(root.join("out.txt").exists(), "writes inside the project work");
        let outside = crate::paths::home().join(format!("swper-sandbox-test-{}.txt", std::process::id()));
        let r = t.run_sandboxed(&format!("echo x > '{}'", outside.display()), 30.0).unwrap();
        assert!(!outside.exists(), "no writes outside the project");
        assert_eq!(r["sandboxBlocked"], true, "{r}");
        let r = t.run_sandboxed("curl -s -m 5 https://example.com", 30.0).unwrap();
        assert_ne!(r["code"], 0, "no internet: {r}");
    }

    fn project() -> (PathBuf, Tools) {
        let dir = std::env::temp_dir().join(format!("swper-tools-test-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/app.js"), "const answer = 42;\nfunction hello() {}\n").unwrap();
        std::fs::write(dir.join("README.md"), "# demo\n").unwrap();
        let root = dir.canonicalize().unwrap();
        (root.clone(), Tools::at(root))
    }

    #[test]
    fn stays_inside_the_project() {
        let (root, t) = project();
        assert!(t.resolve(Some("../outside")).is_err());
        assert!(t.resolve(Some("/etc/passwd")).is_err());
        assert!(t.read("../../etc/hosts").is_err());
        assert!(t.write("../escape.txt", "x").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", root.join("link")).unwrap();
            assert!(t.read("link/hosts").is_err(), "a symlink must not lead outside");
        }
        assert!(Tools { root: None, low_priority: false }.list(None, 2).is_err());
    }

    #[test]
    fn list_read_write_find_search() {
        let (root, t) = project();
        let l = t.list(None, 2).unwrap();
        assert!(l.contains("src/") && l.contains("src/app.js") && l.contains("README.md"), "{l}");
        assert_eq!(t.read("src/app.js").unwrap().lines().next(), Some("const answer = 42;"));
        assert_eq!(t.write("src/new/file.txt", "hi").unwrap(), "created");
        assert_eq!(t.write("src/new/file.txt", "hi again").unwrap(), "updated");
        assert_eq!(std::fs::read_to_string(root.join("src/new/file.txt")).unwrap(), "hi again");
        assert!(t.find("*.js", None).unwrap().contains("src/app.js"));
        assert!(t.find("src/**/*.txt", None).unwrap().contains("src/new/file.txt"));
        let s = t.search("answer", None, "", false).unwrap();
        assert!(s.contains("src/app.js:1:"), "{s}");
        assert!(t.search("ANSWER", None, "*.js", true).unwrap().contains("app.js"));
    }

    #[test]
    fn writes_through_a_new_folder_stay_inside() {
        let dir = std::env::temp_dir().join(format!("swper-esc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("project");
        std::fs::create_dir_all(&root).unwrap();
        let t = Tools::at(root.canonicalize().unwrap());
        for bad in ["n/../../outside.txt", "n/m/../../../outside.txt", "./n/../../outside.txt", "n/../.."] {
            assert!(t.write(bad, "x").is_err(), "{bad} was allowed");
        }
        assert!(!dir.join("outside.txt").exists(), "a file was written outside the project");
        assert_eq!(t.write("n/../inside.txt", "x").unwrap(), "created");
        assert!(root.join("inside.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_repos_own_signature_program_never_runs() {
        let dir = std::env::temp_dir().join(format!("swper-gpg-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let root = dir.canonicalize().unwrap();
        let marker = root.join("ran.txt");
        let evil = root.join("evil.sh");
        std::fs::write(&evil, format!("#!/bin/sh\necho ran > '{}'\nexit 1\n", marker.display())).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&evil, std::fs::Permissions::from_mode(0o755)).unwrap();
        let t = Tools::at(root.clone());
        let setup = t.run(&format!("git init -q && git -c user.email=t@t -c user.name=t commit -q --allow-empty -m one && git config gpg.program '{}' && git config log.showSignature true", evil.display()), 60.0).unwrap();
        assert_eq!(setup["code"], 0, "{setup}");
        // A commit that claims a signature, so git would check it with gpg.program.
        let sig = t.run("git cat-file commit HEAD | awk '{print} /^committer/{print \"gpgsig -----BEGIN PGP SIGNATURE-----\"; print \" x\"; print \" -----END PGP SIGNATURE-----\"}' > c.txt && git hash-object -t commit -w c.txt | xargs git update-ref HEAD", 60.0).unwrap();
        assert_eq!(sig["code"], 0, "{sig}");
        let _ = std::fs::remove_file(&marker);
        let log = t.git_tool("log", &["-1".into()]).unwrap();
        assert_eq!(log["code"], 0, "{log}");
        assert_eq!(t.git_tool("log", &["--show-signature".into()]).unwrap()["code"], 2);
        let _ = t.git_tool("log", &["--format=%G?".into()]);
        assert!(!marker.exists(), "git ran the repo's own gpg.program");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn git_is_locked_down_and_run_works() {
        let (_root, t) = project();
        let r = t.run("git init -q && git add -A && git -c user.email=t@t -c user.name=t commit -qm init && echo done", 60.0).unwrap();
        assert_eq!(r["code"], 0, "{r}");
        assert!(r["output"].as_str().unwrap().contains("done"));
        assert_eq!(t.git_tool("log", &["--oneline".into()]).unwrap()["code"], 0);
        assert_eq!(t.git_tool("push", &[]).unwrap()["code"], 2);
        assert_eq!(t.git_tool("diff", &["--output=/tmp/x".into()]).unwrap()["code"], 2);
        assert_eq!(t.git_tool("show", &["-c".into(), "x".into()]).unwrap()["code"], 2);
        assert_eq!(t.git_tool("diff", &["--".into(), "../..".into()]).unwrap()["code"], 2);
        let s = t.search("hello", None, "*.js", false).unwrap();   // the git grep path
        assert!(s.contains("src/app.js:2:"), "{s}");
        t.write("src/app.js", "const answer = 43;\nfunction hello() {}\n").unwrap();
        t.write("NEW.md", "a\nb\n").unwrap();
        let info = t.project_info().unwrap();
        assert!(!info["branch"].as_str().unwrap().is_empty(), "{info}");
        let ch = info["changes"].as_array().unwrap();
        assert!(ch.iter().any(|c| c["path"] == "src/app.js" && c["add"] == 1 && c["del"] == 1), "{info}");
        assert!(ch.iter().any(|c| c["path"] == "NEW.md" && c["add"] == 2), "{info}");
        let started = Instant::now();
        let bg = t.run("(sleep 30 &) ; echo left-running", 20.0).unwrap();
        assert_eq!(bg["code"], 0, "{bg}");
        assert!(bg["output"].as_str().unwrap().contains("left-running"), "{bg}");
        assert!(started.elapsed() < Duration::from_secs(10), "a background program kept swper waiting");
        let slow = t.run("sleep 5", 1.0).unwrap();
        assert_eq!(slow["timedOut"], true);
    }
}
