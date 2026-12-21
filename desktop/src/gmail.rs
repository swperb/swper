// Gmail, read-only. Like Gmail in app/main.swift: the person signs in in their own browser
// (OAuth with PKCE, sent back to a one-time listener on 127.0.0.1); the lasting sign-in token
// goes in the system's keyring (Keychain on a Mac, Credential Manager on Windows, Secret Service
// on Linux) under the same name as the Mac app's, so both share it. Only the gmail.readonly
// scope is asked for: swper can search and read, never send, change or delete.

use base64::Engine;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const SCOPE: &str = "https://www.googleapis.com/auth/gmail.readonly";
// Where the system has no calendar of its own (Windows without Outlook, Linux), the same sign-in
// also asks to read Google Calendar. A Mac uses its own calendar, so it asks for mail only.
const CALENDAR_SCOPE: &str = "https://www.googleapis.com/auth/calendar.readonly";
fn scopes() -> String { if cfg!(target_os = "macos") { SCOPE.to_string() } else { format!("{SCOPE} {CALENDAR_SCOPE}") } }
const API: &str = "https://gmail.googleapis.com/gmail/v1/users/me/";
const SERVICE: &str = "org.swper.gmail";

fn keyring(account: &str) -> Option<keyring::Entry> { keyring::Entry::new(SERVICE, account).ok() }
fn key_get(account: &str) -> Option<String> { keyring(account)?.get_password().ok() }
fn key_set(account: &str, v: &str) -> bool { keyring(account).map(|e| e.set_password(v).is_ok()).unwrap_or(false) }
fn key_delete(account: &str) { if let Some(e) = keyring(account) { let _ = e.delete_credential(); } }

pub struct Gmail {
    client_id: String,
    client_secret: String,
    access: Mutex<Option<(String, Instant)>>,
    signing_in: AtomicBool,
    cancel: AtomicBool,
}

fn b64url(b: &[u8]) -> String { base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b) }
fn random(n: usize) -> String { let mut b = vec![0u8; n]; getrandom::getrandom(&mut b).expect("random"); b64url(&b) }

pub fn enc(s: &str) -> String {
    s.bytes().map(|c| if c.is_ascii_alphanumeric() || b"-._~".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") }).collect()
}
fn query(items: &[(&str, &str)]) -> String { items.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&") }

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(30))).http_status_as_error(false).build().into()
}
fn offline(e: impl std::fmt::Display) -> String { format!("Couldn't reach Gmail. Is this computer online? ({e})") }

fn read_json(mut r: ureq::http::Response<ureq::Body>) -> (u16, Value) {
    let st = r.status().as_u16();
    let v = r.body_mut().with_config().limit(20 << 20).read_to_vec().ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({}));
    (st, v)
}

fn post(url: &str, form: &[(&str, &str)]) -> Result<(u16, Value), String> {
    let r = agent().post(url).header("Content-Type", "application/x-www-form-urlencoded").send(query(form)).map_err(offline)?;
    Ok(read_json(r))
}

impl Gmail {
    pub fn new() -> Gmail {
        let id = std::env::var("SWPER_GOOGLE_CLIENT_ID").ok().or(option_env!("SWPER_GOOGLE_CLIENT_ID").map(String::from)).unwrap_or_default();
        let secret = std::env::var("SWPER_GOOGLE_CLIENT_SECRET").ok().or(option_env!("SWPER_GOOGLE_CLIENT_SECRET").map(String::from)).unwrap_or_default();
        Gmail { client_id: id, client_secret: secret, access: Mutex::new(None), signing_in: AtomicBool::new(false), cancel: AtomicBool::new(false) }
    }

    pub fn configured(&self) -> bool { !self.client_id.is_empty() }
    pub fn connected(&self) -> bool { key_get("refresh_token").is_some() }
    pub fn status(&self) -> Value {
        json!({"configured": self.configured(), "connected": self.connected(), "email": crate::chats::pref_str("gmailEmail")})
    }

    /// Opens Google's sign-in page in the person's browser and waits (up to 5 minutes) for it to come back.
    pub fn connect(&self) -> Result<Value, String> {
        if !self.configured() {
            return Err("This copy of swper has no Google sign-in set up. Whoever built it needs to add a Google OAuth client (SWPER_GOOGLE_CLIENT_ID); see the README.".into());
        }
        if self.signing_in.swap(true, Ordering::SeqCst) { return Err("Google sign-in is already open in your browser.".into()); }
        self.cancel.store(false, Ordering::SeqCst);
        let r = self.sign_in();
        self.signing_in.store(false, Ordering::SeqCst);
        r
    }

    fn sign_in(&self) -> Result<Value, String> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|_| "Couldn't start Google sign-in on this computer.".to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let verifier = random(48);
        let challenge = b64url(&Sha256::digest(verifier.as_bytes()));
        let state = random(16);
        let redirect = format!("http://127.0.0.1:{port}");
        let url = format!("https://accounts.google.com/o/oauth2/v2/auth?{}", query(&[
            ("client_id", &self.client_id), ("redirect_uri", &redirect), ("response_type", "code"), ("scope", &scopes()),
            ("code_challenge", &challenge), ("code_challenge_method", "S256"), ("state", &state),
            ("access_type", "offline"), ("prompt", "consent"),
        ]));
        open_browser(&url);
        let q = self.wait_for_answer(&listener, Duration::from_secs(300))
            .ok_or("Gmail wasn't connected. The sign-in was closed or took too long.")?;
        if let Some(e) = q.get("error") { return Err(format!("Gmail wasn't connected. Google said: {e}.")); }
        let code = match (q.get("state"), q.get("code")) {
            (Some(s), Some(c)) if *s == state => c.clone(),
            _ => return Err("Gmail wasn't connected: the sign-in answer didn't match. Try again.".into()),
        };
        let mut form = vec![("code", code.as_str()), ("client_id", self.client_id.as_str()), ("redirect_uri", redirect.as_str()),
                            ("grant_type", "authorization_code"), ("code_verifier", verifier.as_str())];
        if !self.client_secret.is_empty() { form.push(("client_secret", &self.client_secret)); }
        let (st, j) = post("https://oauth2.googleapis.com/token", &form)?;
        let Some(access) = j["access_token"].as_str().filter(|_| st == 200) else {
            return Err(format!("Google didn't finish the sign-in: {}.", j["error_description"].as_str().or(j["error"].as_str()).map(String::from).unwrap_or(st.to_string())));
        };
        let refresh = j["refresh_token"].as_str().ok_or("Google didn't give swper lasting access. Try Connect Gmail again.")?;
        if !key_set("refresh_token", refresh) { return Err("swper couldn't save the Gmail sign-in in this computer's keyring.".into()); }
        *self.access.lock().unwrap() = Some((access.to_string(), Instant::now() + Duration::from_secs(j["expires_in"].as_u64().unwrap_or(3600))));
        if let Ok(p) = self.get("profile", &[]) {
            if let Some(e) = p["emailAddress"].as_str() { crate::chats::set_pref_str("gmailEmail", e); }
        }
        Ok(self.status())
    }

    /// Waits for Google to send the browser back to http://127.0.0.1:<port>/?code=…, answers with a
    /// short "you can close this tab" page, and returns the query. Listens on loopback only.
    fn wait_for_answer(&self, l: &TcpListener, timeout: Duration) -> Option<std::collections::HashMap<String, String>> {
        let until = Instant::now() + timeout;
        while Instant::now() < until && !self.cancel.load(Ordering::SeqCst) {
            let Ok((mut c, _)) = l.accept() else { std::thread::sleep(Duration::from_millis(100)); continue };
            let _ = c.set_nonblocking(false);
            let _ = c.set_read_timeout(Some(Duration::from_secs(5)));
            let mut buf = vec![0u8; 16384];
            let n = c.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let line = req.lines().next().unwrap_or("");
            let mut parts = line.split(' ');
            let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            let mut q = std::collections::HashMap::new();
            if method == "GET" && (target.starts_with("/?") || target == "/") {
                for kv in target.trim_start_matches("/?").split('&') {
                    let mut it = kv.splitn(2, '=');
                    if let (Some(k), v) = (it.next(), it.next()) { q.insert(unenc(k), unenc(v.unwrap_or(""))); }
                }
            }
            let ok = q.contains_key("code");
            let msg = if ok { "<h2>swper is connected to Gmail.</h2><p>You can close this tab and go back to swper.</p>" }
                      else { "<h2>Gmail wasn't connected.</h2><p>You can close this tab and try again in swper.</p>" };
            let body = format!("<!doctype html><meta charset=utf-8><title>swper</title><body style=\"font:16px system-ui,sans-serif;margin:4em;color:#222\">{msg}</body>");
            let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
            if ok || q.contains_key("error") { return Some(q); }
        }
        None
    }

    pub fn cancel_connect(&self) { self.cancel.store(true, Ordering::SeqCst); }

    /// Revokes the token at Google (best effort) and forgets it here.
    pub fn disconnect(&self) -> Value {
        if let Some(t) = key_get("refresh_token") { let _ = post("https://oauth2.googleapis.com/revoke", &[("token", &t)]); }
        key_delete("refresh_token");
        crate::chats::set_pref_str("gmailEmail", "");
        *self.access.lock().unwrap() = None;
        self.status()
    }

    fn token(&self) -> Result<String, String> {
        if let Some((t, exp)) = self.access.lock().unwrap().clone() { if exp > Instant::now() + Duration::from_secs(60) { return Ok(t); } }
        let refresh = key_get("refresh_token").ok_or("Gmail isn't connected. The person can connect it with the Connect Gmail button.")?;
        let mut form = vec![("refresh_token", refresh.as_str()), ("client_id", self.client_id.as_str()), ("grant_type", "refresh_token")];
        if !self.client_secret.is_empty() { form.push(("client_secret", &self.client_secret)); }
        let (st, j) = post("https://oauth2.googleapis.com/token", &form)?;
        if (st == 400 || st == 401) && j["error"] == "invalid_grant" {
            key_delete("refresh_token");
            return Err("swper's access to Gmail expired or was removed. The person can connect Gmail again with the Connect Gmail button.".into());
        }
        let t = j["access_token"].as_str().filter(|_| st == 200)
            .ok_or_else(|| format!("Gmail sign-in failed ({}).", j["error"].as_str().map(String::from).unwrap_or(st.to_string())))?.to_string();
        *self.access.lock().unwrap() = Some((t.clone(), Instant::now() + Duration::from_secs(j["expires_in"].as_u64().unwrap_or(3600))));
        Ok(t)
    }

    fn get(&self, path: &str, items: &[(&str, &str)]) -> Result<Value, String> { self.get_url(API, path, items) }

    fn get_url(&self, base: &str, path: &str, items: &[(&str, &str)]) -> Result<Value, String> {
        let url = if items.is_empty() { format!("{base}{path}") } else { format!("{base}{path}?{}", query(items)) };
        for attempt in 0..2 {
            let r = agent().get(&url).header("Authorization", &format!("Bearer {}", self.token()?)).call().map_err(offline)?;
            let (st, j) = read_json(r);
            if st == 200 { return Ok(j); }
            if st == 401 && attempt == 0 { *self.access.lock().unwrap() = None; continue; }
            if st == 404 { return Err("That message is no longer in Gmail.".into()); }
            if st == 403 && base != API {
                return Err("swper's Google sign-in doesn't include the calendar yet. The person can disconnect Gmail and connect it again to allow it.".into());
            }
            return Err(format!("Gmail answered with an error: {}", j["error"]["message"].as_str().map(String::from).unwrap_or(format!("HTTP {st}"))));
        }
        Err("Gmail sign-in failed.".into())
    }

    /// Newest first, like Apple Mail search. Spam and trash are left out (Gmail's default).
    pub fn search(&self, q: &str, limit: usize, days: u64) -> Result<Vec<Value>, String> {
        let mut ws = query_words(q);
        if days > 0 { ws.push(format!("newer_than:{}d", days.min(3650))); }
        if ws.is_empty() { return Err("Give one or two words to search for.".into()); }
        let max = limit.clamp(1, 30).to_string();
        let list = self.get("messages", &[("q", &ws.join(" ")), ("maxResults", &max)])?;
        let ids: Vec<String> = list["messages"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(String::from)).collect();
        let mut out: Vec<Value> = std::thread::scope(|s| {
            let hs: Vec<_> = ids.iter().map(|id| s.spawn(move || {
                let m = self.get(&format!("messages/{id}"), &[("format", "metadata"), ("metadataHeaders", "From"), ("metadataHeaders", "Subject")]).ok()?;
                let sent = m["labelIds"].as_array().map(|l| l.iter().any(|x| x == "SENT")).unwrap_or(false);
                Some(json!({"id": format!("g:{id}"), "from": header(&m, "From"), "subject": header(&m, "Subject"), "date": date(&m),
                            "mailbox": if sent { "Gmail Sent" } else { "Gmail" }}))
            })).collect();
            hs.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
        });
        out.sort_by(|a, b| b["date"].as_str().cmp(&a["date"].as_str()));
        Ok(out)
    }

    /// Google Calendar events from the start of `from` to the end of `to` (yyyy-MM-dd, local time;
    /// default the next 7 days), from every calendar the person shows, soonest first.
    pub fn calendar(&self, from: &str, to: &str) -> Result<Value, String> {
        use chrono::{Duration as D, Local, NaiveDate, TimeZone};
        let day = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok();
        let start = day(from).unwrap_or_else(|| Local::now().date_naive());
        let mut end = day(to).map(|d| d + D::days(1)).unwrap_or(start + D::days(7));
        if end <= start { end = start + D::days(1); }
        if end - start > D::days(400) { end = start + D::days(400); }
        let at = |d: NaiveDate| Local.from_local_datetime(&d.and_hms_opt(0, 0, 0).unwrap()).earliest().map(|t| t.to_rfc3339()).unwrap_or_default();
        let (t0, t1) = (at(start), at(end));
        const CAL: &str = "https://www.googleapis.com/calendar/v3/";
        let list = self.get_url(CAL, "users/me/calendarList", &[("minAccessRole", "reader")])?;
        let cals: Vec<(String, String)> = list["items"].as_array().into_iter().flatten()
            .filter(|c| c["selected"].as_bool().unwrap_or(false) || c["primary"].as_bool().unwrap_or(false))
            .filter_map(|c| Some((c["id"].as_str()?.to_string(), c["summary"].as_str().unwrap_or("").to_string()))).take(20).collect();
        let mut out = Vec::new();
        for (id, name) in cals {
            let Ok(ev) = self.get_url(CAL, &format!("calendars/{}/events", enc(&id)),
                &[("timeMin", &t0), ("timeMax", &t1), ("singleEvents", "true"), ("orderBy", "startTime"), ("maxResults", "250")]) else { continue };
            for e in ev["items"].as_array().into_iter().flatten() {
                let all_day = e["start"]["date"].is_string();
                let when = |k: &str| e[k]["dateTime"].as_str().map(|t| t.chars().take(16).collect::<String>())
                    .or_else(|| e[k]["date"].as_str().map(|d| format!("{d}T00:00"))).unwrap_or_default();
                out.push(json!({"title": e["summary"].as_str().unwrap_or("(no title)"), "start": when("start"), "end": when("end"),
                    "allDay": all_day, "calendar": name, "location": e["location"].as_str().unwrap_or(""),
                    "notes": e["description"].as_str().unwrap_or("").chars().take(300).collect::<String>()}));
            }
        }
        out.sort_by(|a, b| a["start"].as_str().cmp(&b["start"].as_str()));
        Ok(Value::Array(out))
    }

    pub fn read(&self, id: &str) -> Result<Value, String> {
        let m = self.get(&format!("messages/{id}"), &[("format", "full")])?;
        Ok(json!({"from": header(&m, "From"), "to": header(&m, "To"), "subject": header(&m, "Subject"), "date": date(&m),
                  "body": body_text(&m["payload"]).chars().take(30000).collect::<String>()}))
    }
}

fn unenc(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        match b[i] {
            b'+' => { out.push(b' '); i += 1; }
            b'%' if i + 2 < b.len() => match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                Ok(c) => { out.push(c); i += 3; }
                Err(_) => { out.push(b'%'); i += 1; }
            },
            c => { out.push(c); i += 1; }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

pub fn open_browser(url: &str) {
    let _ = if cfg!(target_os = "macos") { std::process::Command::new("open").arg(url).spawn() }   // gui-launch
        else if cfg!(windows) { std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn() }   // gui-launch
        else { std::process::Command::new("xdg-open").arg(url).spawn() };   // gui-launch
}

/// Gmail search words: letters, digits and the few marks Gmail's own operators use
/// (from:amazon, has:attachment). Search is read-only whatever the words are.
pub fn query_words(q: &str) -> Vec<String> {
    q.split_whitespace().map(|w| w.chars().filter(|c| c.is_alphanumeric() || "@.-_:".contains(*c)).collect::<String>())
        .filter(|w| !w.is_empty()).take(8).collect()
}

fn header(m: &Value, name: &str) -> String {
    m["payload"]["headers"].as_array().into_iter().flatten()
        .find(|h| h["name"].as_str().map(|n| n.eq_ignore_ascii_case(name)).unwrap_or(false))
        .and_then(|h| h["value"].as_str()).unwrap_or("").to_string()
}

fn date(m: &Value) -> String {
    let Some(ms) = m["internalDate"].as_str().and_then(|s| s.parse::<u64>().ok()) else { return String::new() };
    let t = std::time::UNIX_EPOCH + Duration::from_millis(ms);
    let secs = ms / 1000;
    format!("{}T{:02}:{:02}:{:02}Z", crate::personal::date(t), secs / 3600 % 24, secs / 60 % 60, secs % 60)
}

fn decode(s: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(s.trim_end_matches('='))
        .map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default()
}

/// The plain-text body, or the HTML body with tags taken out.
fn body_text(part: &Value) -> String {
    fn find(p: &Value, kind: &str) -> Option<String> {
        if p["mimeType"].as_str().map(|m| m.eq_ignore_ascii_case(kind)).unwrap_or(false) {
            if let Some(d) = p["body"]["data"].as_str() { return Some(decode(d)); }
        }
        p["parts"].as_array().into_iter().flatten().find_map(|c| find(c, kind))
    }
    if let Some(t) = find(part, "text/plain").filter(|t| !t.trim().is_empty()) { return t; }
    let Some(mut h) = find(part, "text/html") else { return String::new() };
    for (pat, rep) in [(r"(?is)<(script|style|head)[^>]*>.*?</(script|style|head)>", ""), (r"(?i)<br\s*/?>|</(p|div|tr|li|h[1-6])>", "\n"), (r"(?s)<[^>]+>", ""),
                       ("&nbsp;", " "), ("&amp;", "&"), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), (r"[ \t]+", " "), (r"\n\s*\n+", "\n\n")] {
        h = regex::Regex::new(pat).unwrap().replace_all(&h, rep).to_string();
    }
    h.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_bodies_and_encoding() {
        assert_eq!(query_words("from:amazon has:attachment \"refund\" (2024)"), vec!["from:amazon", "has:attachment", "refund", "2024"]);
        assert_eq!(enc("a b&c=d/é"), "a%20b%26c%3Dd%2F%C3%A9");
        assert_eq!(unenc("a+b%26c%3D"), "a b&c=");
        let html = json!({"mimeType": "multipart/alternative", "parts": [
            {"mimeType": "text/html", "body": {"data": b64url(b"<p>Hello&nbsp;there</p><script>x()</script><br>Bye")}}]});
        assert_eq!(body_text(&html), "Hello there\n\nBye");
        let m = json!({"internalDate": "1766188800000", "payload": {"headers": [{"name": "Subject", "value": "Hi"}]}});
        assert_eq!((header(&m, "subject"), date(&m)), ("Hi".to_string(), "2025-12-20T00:00:00Z".to_string()));
    }
}
