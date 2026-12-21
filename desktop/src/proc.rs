// Starting other programs. swper's release build on Windows is a windowed app with no console,
// so any console program it starts gets a console window of its own, popping up on screen,
// unless it's started with CREATE_NO_WINDOW. Every Command goes through no_window; the test
// below fails the build's tests if one doesn't.

use std::process::Command;

/// Starts the program with no console window on Windows (CREATE_NO_WINDOW). Elsewhere it does
/// nothing. Use it on every Command: `no_window(&mut Command::new("git")).arg(..)`, or
/// `let mut cmd = Command::new(exe); no_window(&mut cmd);`.
pub fn no_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// Lines (1-based) of `Command::new` that don't go through no_window. A line passes if
/// no_window wraps it (`no_window(&mut Command::new(..))`), if it is `let mut NAME =
/// Command::new(..)` and `no_window(&mut NAME)` follows within 8 lines, or if it carries the
/// marker `// gui-launch` (a GUI program such as rundll32 opening a link: it has no console).
#[cfg(test)]
fn unflagged(src: &str) -> Vec<usize> {
    let new = concat!("Command", "::new(");   // split so this file's own text doesn't match
    let lines: Vec<&str> = src.lines().collect();
    let mut bad = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        let mut rest = code;
        while let Some(at) = rest.find(new) {
            let before = &rest[..at];
            let before = before.strip_suffix("std::process::").unwrap_or(before);
            let wrapped = before.ends_with("no_window(&mut ");
            let named = before.trim_end().strip_suffix('=')
                .and_then(|b| b.trim_end().rsplit(char::is_whitespace).next().map(str::to_string))
                .filter(|_| before.contains("let mut "))
                .map(|name| lines[i..(i + 9).min(lines.len())].iter()
                    .any(|l| l.split("//").next().unwrap_or("").contains(&format!("no_window(&mut {name})"))))
                .unwrap_or(false);
            if !(wrapped || named || line.contains("// gui-launch")) { bad.push(i + 1); break; }
            rest = &rest[at + new.len()..];
        }
    }
    bad
}

#[cfg(test)]
mod tests {
    use super::unflagged;

    #[test]
    fn every_command_goes_through_no_window() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut problems = Vec::new();
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = e.path();
            if path.extension().map_or(true, |x| x != "rs") { continue; }
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            let src = std::fs::read_to_string(&path).unwrap();
            for n in unflagged(&src) { problems.push(format!("{name}:{n}")); }
            if name != "proc.rs" && src.contains(concat!("creation_", "flags(")) {
                problems.push(format!("{name}: sets creation flags itself; use proc::no_window"));
            }
        }
        assert!(problems.is_empty(),
            "These start a program without proc::no_window, so on Windows a console window pops up:\n  {}",
            problems.join("\n  "));
    }

    #[test]
    fn the_scan_catches_an_unflagged_command() {
        let c = concat!("Command", "::new");
        let bad = format!("fn a() {{\n    let _ = {c}(\"git\").arg(\"x\").status();\n}}");
        assert_eq!(unflagged(&bad), vec![2]);
        let bad_let = format!("let mut cmd = {c}(exe);\ncmd.arg(\"x\");\nlet _ = cmd.status();");
        assert_eq!(unflagged(&bad_let), vec![1]);
        let other_name = format!("let mut cmd = {c}(exe);\nno_window(&mut other);");
        assert_eq!(unflagged(&other_name), vec![1]);
        let commented_out = format!("let mut cmd = {c}(exe);\n// no_window(&mut cmd);");
        assert_eq!(unflagged(&commented_out), vec![1]);
        let full_path = format!("let _ = std::process::{c}(\"git\").status();");
        assert_eq!(unflagged(&full_path), vec![1]);
        let two_on_a_line = format!("no_window(&mut {c}(\"a\")).status(); {c}(\"b\").status();");
        assert_eq!(unflagged(&two_on_a_line), vec![1]);

        let wrapped = format!("let _ = no_window(&mut {c}(\"git\")).arg(\"x\").status();");
        assert!(unflagged(&wrapped).is_empty());
        let full_wrapped = format!("let _ = no_window(&mut std::process::{c}(\"git\")).status();");
        assert!(unflagged(&full_wrapped).is_empty());
        let named = format!("let mut cmd = {c}(exe);\nno_window(&mut cmd);");
        assert!(unflagged(&named).is_empty());
        let gui = format!("let _ = {c}(\"rundll32\").spawn();   // gui-launch");
        assert!(unflagged(&gui).is_empty());
    }
}
