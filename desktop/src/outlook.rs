// Outlook on Windows, read-only: the calendar and mail of the Outlook app the person already
// uses, through Outlook's own automation interface (PowerShell and COM). Like Apple Mail on a
// Mac: search returns ids, and a message can be read only if a search returned it (personal.rs).
// Values reach the script as environment variables, never as part of its text.

use serde_json::Value;

#[cfg(windows)]
fn run(script: &str, vars: &[(&str, String)]) -> Result<Value, String> {
    use std::process::{Command, Stdio};
    let full = format!("$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[Text.Encoding]::UTF8; {script}");
    let mut c = Command::new("powershell");
    crate::proc::no_window(&mut c);
    c.args(["-NoProfile", "-NonInteractive", "-Command", &full]).stdin(Stdio::null());
    for (k, v) in vars { c.env(k, v); }
    let out = c.output().map_err(|e| format!("Couldn't start PowerShell: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Outlook didn't answer: {}", err.lines().next().unwrap_or("unknown error").chars().take(200).collect::<String>()));
    }
    if text.is_empty() { return Ok(Value::Array(vec![])); }
    let v: Value = serde_json::from_str(&text).map_err(|_| "Outlook gave an answer swper couldn't read.".to_string())?;
    // ConvertTo-Json gives a single object for one result.
    Ok(if v.is_object() && vars.iter().all(|(k, _)| *k != "SWPER_ONE") { Value::Array(vec![v]) } else { v })
}

#[cfg(not(windows))]
fn run(_script: &str, _vars: &[(&str, String)]) -> Result<Value, String> { Err("Outlook is only used on Windows.".into()) }

/// Is the Outlook app installed (Windows)?
pub fn available() -> bool {
    if !cfg!(windows) { return false; }
    run("if ([type]::GetTypeFromProgID('Outlook.Application')) { '[1]' } else { '[]' }", &[])
        .map(|v| v.as_array().map(|a| !a.is_empty()).unwrap_or(false)).unwrap_or(false)
}

const OPEN: &str = "$o = New-Object -ComObject Outlook.Application; $ns = $o.GetNamespace('MAPI');";

#[cfg_attr(not(windows), allow(dead_code))]
/// Events from the start of `from` to the end of `to` (yyyy-MM-dd, local time; default the next 7 days).
pub fn calendar(from: &str, to: &str) -> Result<Value, String> {
    let script = format!("{OPEN}
        $f = [datetime]::Today; if ($env:SWPER_FROM) {{ $f = [datetime]::ParseExact($env:SWPER_FROM, 'yyyy-MM-dd', $null) }}
        $t = $f.AddDays(7); if ($env:SWPER_TO) {{ $t = [datetime]::ParseExact($env:SWPER_TO, 'yyyy-MM-dd', $null).AddDays(1) }}
        if ($t -le $f) {{ $t = $f.AddDays(1) }}; if (($t - $f).TotalDays -gt 400) {{ $t = $f.AddDays(400) }}
        $items = $ns.GetDefaultFolder(9).Items; $items.IncludeRecurrences = $true; $items.Sort('[Start]')
        $r = $items.Restrict(\"[Start] < '\" + $t.ToString('g') + \"' AND [End] > '\" + $f.ToString('g') + \"'\")
        $out = @(); foreach ($e in $r) {{ if ($out.Count -ge 200) {{ break }}
          $out += [pscustomobject]@{{ title = $e.Subject; start = $e.Start.ToString('yyyy-MM-ddTHH:mm'); end = $e.End.ToString('yyyy-MM-ddTHH:mm');
            allDay = [bool]$e.AllDayEvent; calendar = 'Outlook'; location = [string]$e.Location; notes = ([string]$e.Body).Substring(0, [Math]::Min(300, ([string]$e.Body).Length)) }} }}
        ConvertTo-Json -InputObject @($out) -Depth 3");
    run(&script, &[("SWPER_FROM", from.to_string()), ("SWPER_TO", to.to_string())])
}

/// Inbox and Sent, newest first: each word must be in the subject or the sender's name.
pub fn search_mail(words: &[String], limit: usize, days: u64) -> Result<Value, String> {
    let script = format!("{OPEN}
        $ws = $env:SWPER_WORDS -split ' ' | Where-Object {{ $_ }}
        $parts = foreach ($w in $ws) {{ \"(\"\"urn:schemas:httpmail:subject\"\" LIKE '%$w%' OR \"\"urn:schemas:httpmail:fromname\"\" LIKE '%$w%')\" }}
        $days = [int]$env:SWPER_DAYS
        if ($days -gt 0) {{ $parts += \"\"\"urn:schemas:httpmail:datereceived\"\" > '\" + [datetime]::Now.AddDays(-$days).ToString('yyyy-MM-dd') + \"'\" }}
        $filter = '@SQL=' + ($parts -join ' AND ')
        $out = @()
        foreach ($pair in @(@(6, 'Inbox'), @(5, 'Sent'))) {{
          $items = $ns.GetDefaultFolder($pair[0]).Items; $items.Sort('[ReceivedTime]', $true)
          $n = 0; foreach ($m in $items.Restrict($filter)) {{ if ($n -ge [int]$env:SWPER_LIMIT) {{ break }}; $n++
            $out += [pscustomobject]@{{ id = 'o:' + $m.EntryID; subject = [string]$m.Subject; from = [string]$m.SenderName;
              date = $m.ReceivedTime.ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ'); mailbox = $pair[1] }} }} }}
        ConvertTo-Json -InputObject @($out | Sort-Object date -Descending | Select-Object -First ([int]$env:SWPER_LIMIT)) -Depth 3");
    // Words reach the filter text, so only letters, digits, @ . - _ are kept (personal::words removed quotes).
    let clean: Vec<String> = words.iter().map(|w| w.chars().filter(|c| c.is_alphanumeric() || "@.-_".contains(*c)).collect()).filter(|w: &String| !w.is_empty()).collect();
    if clean.is_empty() { return Err("Give one or two words to search for.".into()); }
    run(&script, &[("SWPER_WORDS", clean.join(" ")), ("SWPER_LIMIT", limit.clamp(1, 30).to_string()), ("SWPER_DAYS", days.min(3650).to_string())])
}

pub fn read_mail(entry_id: &str) -> Result<Value, String> {
    let script = format!("{OPEN}
        $m = $ns.GetItemFromID($env:SWPER_ID)
        $b = [string]$m.Body
        ConvertTo-Json -Depth 3 -InputObject ([pscustomobject]@{{ subject = [string]$m.Subject; from = [string]$m.SenderName; to = [string]$m.To;
          date = $m.ReceivedTime.ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ'); body = $b.Substring(0, [Math]::Min(30000, $b.Length)) }})");
    run(&script, &[("SWPER_ID", entry_id.to_string()), ("SWPER_ONE", "1".into())]).map_err(|_| "That message is no longer in Outlook.".to_string())
}

/// Shows one message in Outlook's own window (for the mail card). Nothing is changed.
pub fn show_mail(entry_id: &str) -> Result<Value, String> {
    let script = format!("{OPEN} $ns.GetItemFromID($env:SWPER_ID).Display(); '[]'");
    run(&script, &[("SWPER_ID", entry_id.to_string())]).map(|_| Value::Bool(true)).map_err(|_| "That message is no longer in Outlook.".to_string())
}
