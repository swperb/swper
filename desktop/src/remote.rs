// Your phone as a remote, with no app to install. The person's iPhone (or iPad, or any phone) on
// their own Tailscale opens http://<this Mac's name>:47823/remote in Safari and sees what swper is
// doing, answers the cards that are waiting, sends a message, or stops a reply. See "Your phone" in
// CONTRIBUTING.md.
//
// Who can reach it: the same Tailscale listener as "Your other computers" (peers.rs), so only the
// owner's own devices (Tailscale's UserID), on this machine's Tailscale address. A device someone
// else shared into the tailnet is refused, and nothing new listens on the plain Wi-Fi or the
// internet. Because a phone's browser also visits other websites, the remote's doors also check
// the Host header (no DNS rebinding) and a custom header no other site can send without asking
// first (no cross-site requests), and send no CORS headers.
//
// The page in the main window stays the source of truth (an approval is a Promise in app.js).
// This file is only a mailbox between the two:
//   state   : the page pushes a small snapshot when it changes ("remoteState"); the phone
//             long-polls /remote/api/state for it.
//   actions : the phone posts send / answer / stop to /remote/api/act; they are checked against
//             the snapshot (only a card that is waiting can be answered, only with its own
//             buttons), queued here, and the page drains them ("remoteTake").
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

const PAGE: &str = include_str!("../../web/remote/index.html");
const JS: &str = include_str!("../../web/remote/remote.js");
const CSS: &str = include_str!("../../web/remote/remote.css");
const ICON: &str = include_str!("../../web/remote/icon.svg");

const MAX_TEXT: usize = 8000;       // a message from the phone, in characters
const MAX_ANSWER: usize = 2000;     // a typed answer to a question
const MAX_QUEUE: usize = 20;
const MAX_STATE: usize = 256 << 10; // the page's snapshot, as JSON
/// The page pushes at least this often while it is open; older means swper isn't open on the Mac.
const STALE: Duration = Duration::from_secs(30);
/// The phone counts as "here" this long after its last look: the page drains actions every second then.
const SEEN: Duration = Duration::from_secs(60);

struct Inner { state: Value, version: u64, pushed: Option<Instant>, seen: Option<Instant>, actions: VecDeque<Value>, next: u64 }

pub struct Mailbox { inner: Mutex<Inner>, changed: Condvar }

pub static MAILBOX: Mailbox = Mailbox::new();

impl Mailbox {
    pub const fn new() -> Mailbox {
        Mailbox { inner: Mutex::new(Inner { state: Value::Null, version: 0, pushed: None, seen: None, actions: VecDeque::new(), next: 1 }), changed: Condvar::new() }
    }

    /// From the page: what swper is doing now. Too big is cut to what the phone needs.
    pub fn put_state(&self, mut v: Value) {
        if v.to_string().len() > MAX_STATE { v = json!({"busy": v["busy"], "status": v["status"], "cards": v["cards"], "cut": true}); }
        let mut i = self.inner.lock().unwrap();
        let same = i.state == v;
        i.pushed = Some(Instant::now());
        if same { return; }
        i.state = v; i.version += 1;
        self.changed.notify_all();
    }

    /// For the phone: the snapshot, once it is newer than `since` or after `wait`.
    pub fn state_after(&self, since: u64, wait: Duration) -> Value {
        let until = Instant::now() + wait;
        let mut i = self.inner.lock().unwrap();
        i.seen = Some(Instant::now());
        while i.version == since {
            let now = Instant::now();
            if now >= until { break; }
            i = self.changed.wait_timeout(i, until - now).unwrap().0;
        }
        let away = i.pushed.map_or(true, |t| t.elapsed() > STALE);
        json!({"version": i.version, "away": away, "state": if away { Value::Null } else { i.state.clone() }})
    }

    /// The phone looked in the last minute.
    pub fn seen_recently(&self) -> bool { self.inner.lock().unwrap().seen.is_some_and(|t| t.elapsed() < SEEN) }

    /// From the phone: checked against what the page last said, then queued for it. Only what the
    /// person could do at the Mac's chat: send a message, answer a card that is waiting (with one
    /// of its own buttons, or typed text where the card has a box for it), or stop.
    pub fn act(&self, a: &Value, from: &str) -> Result<Value, String> {
        let mut i = self.inner.lock().unwrap();
        if i.pushed.map_or(true, |t| t.elapsed() > STALE) { return Err("swper isn't open on the Mac right now.".into()); }
        if i.actions.len() >= MAX_QUEUE { return Err("The Mac hasn't caught up yet. Try again in a moment.".into()); }
        let id = i.next;
        let out = match a["kind"].as_str() {
            Some("send") => {
                let text = a["text"].as_str().unwrap_or("").trim();
                if text.is_empty() { return Err("Type a message first.".into()); }
                if text.chars().count() > MAX_TEXT { return Err("That message is too long.".into()); }
                json!({"id": id, "kind": "send", "text": text, "from": from})
            }
            Some("stop") => {
                if i.state["busy"].as_bool() != Some(true) { return Err("swper isn't working on anything.".into()); }
                json!({"id": id, "kind": "stop", "from": from})
            }
            Some("answer") => {
                let card = a["card"].as_str().unwrap_or("");
                let cards = i.state["cards"].as_array().cloned().unwrap_or_default();
                let Some(pos) = cards.iter().position(|c| c["id"].as_str() == Some(card) && !card.is_empty()) else {
                    return Err("That question was already answered.".into());
                };
                let c = &cards[pos];
                let n = c["options"].as_array().map_or(0, |o| o.len());
                let out = if let Some(k) = a["choice"].as_u64().filter(|k| (*k as usize) < n) {
                    json!({"id": id, "kind": "answer", "card": card, "choice": k, "from": from})
                } else if let (Some(t), true) = (a["text"].as_str().map(str::trim).filter(|t| !t.is_empty()), c["free"].as_bool() == Some(true)) {
                    if t.chars().count() > MAX_ANSWER { return Err("That answer is too long.".into()); }
                    json!({"id": id, "kind": "answer", "card": card, "text": t, "from": from})
                } else { return Err("That isn't one of the answers.".into()); };
                // Answered once: a second tap (or a second phone) finds it gone.
                if let Some(arr) = i.state["cards"].as_array_mut() { arr.remove(pos); }
                i.version += 1;
                self.changed.notify_all();
                out
            }
            _ => return Err("The phone can send a message, answer a question or stop.".into()),
        };
        i.next += 1;
        i.actions.push_back(out.clone());
        Ok(out)
    }

    /// For the page: what the phone asked for since the last time.
    pub fn take(&self) -> Vec<Value> { self.inner.lock().unwrap().actions.drain(..).collect() }
}

/// What the phone is called in the chat ("From your iPhone: …"), from Tailscale's OS and name.
pub fn device_label(os: &str, name: &str) -> String {
    let n = name.to_ascii_lowercase();
    match os.to_ascii_lowercase().as_str() {
        "ios" if n.contains("ipad") => "iPad".into(),
        "ios" => "iPhone".into(),
        "android" => "phone".into(),
        _ if name.trim().is_empty() => "other device".into(),
        _ => name.chars().take(40).collect(),
    }
}

/// A reply: status, content type, body. The caller adds the remote's own headers (see `HEADERS`).
pub struct Answer { pub status: &'static str, pub ctype: &'static str, pub body: Vec<u8> }
fn ans(status: &'static str, ctype: &'static str, body: impl Into<Vec<u8>>) -> Answer { Answer { status, ctype, body: body.into() } }

/// Sent with every /remote reply: no CORS, not framed, not cached, nothing loaded from elsewhere.
pub const HEADERS: &str = "Cache-Control: no-store\r\nX-Frame-Options: DENY\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'self'; frame-ancestors 'none'; form-action 'none'; base-uri 'none'\r\n";

/// The Host header names this machine: its Tailscale names or addresses, with or without the port.
pub fn host_ok(host: Option<&str>, names: &[String]) -> bool {
    let Some(h) = host else { return false };
    let h = h.trim().to_ascii_lowercase();
    let bare = if let Some(rest) = h.strip_prefix('[') { rest.split(']').next().unwrap_or("").to_string() }
        else { match h.rsplit_once(':') { Some((a, p)) if p.chars().all(|c| c.is_ascii_digit()) && !a.contains(':') => a.to_string(), _ => h.clone() } };
    let bare = bare.trim_end_matches('.');
    !bare.is_empty() && names.iter().any(|n| n.eq_ignore_ascii_case(bare))
}

/// One request under /remote, already known to come from one of the owner's own devices.
/// `header` reads a request header; `names` are this machine's own names (for the Host check);
/// `from` is what the device is called in the chat.
pub fn route(mb: &Mailbox, method: &str, path: &str, header: &dyn Fn(&str) -> Option<String>, body: &[u8], names: &[String], from: &str) -> Answer {
    if !host_ok(header("host").as_deref(), names) { return ans("421 Misdirected Request", "text/plain", "open this page by the Mac's own name"); }
    let (p, query) = path.split_once('?').unwrap_or((path, ""));
    match (method, p) {
        ("GET", "/remote") | ("GET", "/remote/") => return ans("200 OK", "text/html; charset=utf-8", PAGE),
        ("GET", "/remote/remote.js") => return ans("200 OK", "text/javascript; charset=utf-8", JS),
        ("GET", "/remote/remote.css") => return ans("200 OK", "text/css; charset=utf-8", CSS),
        ("GET", "/remote/icon.svg") => return ans("200 OK", "image/svg+xml", ICON),
        _ => {}
    }
    if !p.starts_with("/remote/api/") { return ans("404 Not Found", "text/plain", "no"); }
    // Only the remote page itself: another website open on the phone can't add this header without
    // asking first (a CORS preflight, which is refused), and the browser marks cross-site requests.
    if header("x-swper").as_deref() != Some("1") { return ans("403 Forbidden", "text/plain", "no"); }
    if let Some(site) = header("sec-fetch-site") { if site != "same-origin" && site != "none" { return ans("403 Forbidden", "text/plain", "no"); } }
    match (method, p) {
        ("GET", "/remote/api/state") => {
            let since = query.split('&').find_map(|kv| kv.strip_prefix("since=")).and_then(|v| v.parse().ok()).unwrap_or(u64::MAX);
            let wait = if since == u64::MAX { Duration::ZERO } else { Duration::from_secs(20) };
            ans("200 OK", "application/json", mb.state_after(since, wait).to_string())
        }
        ("POST", "/remote/api/act") => {
            let Ok(a) = serde_json::from_slice::<Value>(body) else { return ans("400 Bad Request", "application/json", json!({"error": "not JSON"}).to_string()) };
            match mb.act(&a, from) {
                Ok(_) => ans("200 OK", "application/json", json!({"ok": true}).to_string()),
                Err(e) => ans("409 Conflict", "application/json", json!({"error": e}).to_string()),
            }
        }
        _ => ans("404 Not Found", "text/plain", "no"),
    }
}

/// Tells the main window there is something to take, so a tap on the phone shows at once.
pub fn nudge(app: &tauri::AppHandle) {
    use tauri::Manager;
    if let Some(w) = app.get_webview_window("main") { let _ = w.eval("window.swperRemote && window.swperRemote()"); }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn names() -> Vec<String> { vec!["100.64.0.10".into(), "my-mac".into(), "my-mac.tail1234.ts.net".into()] }
    fn hdr<'a>(h: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k: &str| h.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.to_string())
    }
    fn live(mb: &Mailbox) {
        mb.put_state(json!({"busy": true, "status": "Running tests", "cards": [
            {"id": "c1", "kind": "run", "title": "swper wants to run this:", "body": "npm test", "options": ["Run it", "Don't run"]},
            {"id": "c2", "kind": "ask", "title": "Which branch?", "options": ["main"], "free": true}]}));
    }

    #[test]
    fn host_must_name_this_machine() {
        let n = names();
        for ok in ["my-mac:47823", "MY-MAC", "my-mac.tail1234.ts.net.:47823", "100.64.0.10:47823", "100.64.0.10"] { assert!(host_ok(Some(ok), &n), "{ok}"); }
        for bad in ["evil.example:47823", "my-mac.evil.example", "localhost:47823", "", "100.64.0.11"] { assert!(!host_ok(Some(bad), &n), "{bad}"); }
        assert!(!host_ok(None, &n));
    }

    #[test]
    fn the_page_and_its_doors() {
        let mb = Mailbox::new();
        let n = names();
        let good = [("Host", "my-mac:47823"), ("X-Swper", "1"), ("Sec-Fetch-Site", "same-origin")];
        let page = route(&mb, "GET", "/remote", &hdr(&good[..1]), b"", &n, "iPhone");
        assert_eq!(page.status, "200 OK");
        assert!(String::from_utf8_lossy(&page.body).contains("remote.js"));
        assert_eq!(route(&mb, "GET", "/remote/remote.css", &hdr(&good[..1]), b"", &n, "iPhone").status, "200 OK");
        // DNS rebinding: another site's name pointing at this address.
        assert_eq!(route(&mb, "GET", "/remote", &hdr(&[("Host", "evil.example:47823")]), b"", &n, "iPhone").status, "421 Misdirected Request");
        // Another website open on the phone: no custom header, or the browser says cross-site.
        assert_eq!(route(&mb, "GET", "/remote/api/state", &hdr(&good[..1]), b"", &n, "iPhone").status, "403 Forbidden");
        let cross = [("Host", "my-mac:47823"), ("X-Swper", "1"), ("Sec-Fetch-Site", "cross-site")];
        assert_eq!(route(&mb, "POST", "/remote/api/act", &hdr(&cross), br#"{"kind":"stop"}"#, &n, "iPhone").status, "403 Forbidden");
        // Nothing else: no files, no settings, no other paths.
        for p in ["/remote/api/read?path=/etc/passwd", "/remote/api/settings", "/remote/../swper/hello", "/remote/app.js"] {
            assert_eq!(route(&mb, "GET", p, &hdr(&good), b"", &n, "iPhone").status, "404 Not Found", "{p}");
        }
        // Before the Mac's page has said anything: away.
        let st: Value = serde_json::from_slice(&route(&mb, "GET", "/remote/api/state", &hdr(&good), b"", &n, "iPhone").body).unwrap();
        assert_eq!(st["away"], true);
        assert_eq!(route(&mb, "POST", "/remote/api/act", &hdr(&good), br#"{"kind":"send","text":"hi"}"#, &n, "iPhone").status, "409 Conflict");
        live(&mb);
        let st: Value = serde_json::from_slice(&route(&mb, "GET", "/remote/api/state", &hdr(&good), b"", &n, "iPhone").body).unwrap();
        assert_eq!(st["away"], false);
        assert_eq!(st["state"]["status"], "Running tests");
        assert!(mb.seen_recently());
        assert_eq!(route(&mb, "POST", "/remote/api/act", &hdr(&good), br#"{"kind":"send","text":"also fix the README"}"#, &n, "iPhone").status, "200 OK");
        let got = mb.take();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0]["text"], "also fix the README");
        assert_eq!(got[0]["from"], "iPhone");
        assert!(mb.take().is_empty(), "taken once");
    }

    #[test]
    fn only_a_waiting_card_with_its_own_answers() {
        let mb = Mailbox::new();
        live(&mb);
        assert!(mb.act(&json!({"kind": "answer", "card": "nope", "choice": 0}), "iPhone").is_err(), "not waiting");
        assert!(mb.act(&json!({"kind": "answer", "card": "c1", "choice": 2}), "iPhone").is_err(), "not one of its buttons");
        assert!(mb.act(&json!({"kind": "answer", "card": "c1", "text": "rm -rf /"}), "iPhone").is_err(), "no typed answer on a run card");
        assert!(mb.act(&json!({"kind": "answer", "card": "c1", "choice": 0}), "iPhone").is_ok());
        assert!(mb.act(&json!({"kind": "answer", "card": "c1", "choice": 0}), "iPhone").is_err(), "answered once");
        assert!(mb.act(&json!({"kind": "answer", "card": "c2", "text": "  release  "}), "iPhone").is_ok());
        let got = mb.take();
        assert_eq!(got[0]["choice"], 0);
        assert_eq!(got[1]["text"], "release");
        // Nothing the Mac's chat can't do.
        for bad in [json!({"kind": "setting", "autoRun": true}), json!({"kind": "read", "path": "/etc"}), json!({"kind": "send", "text": "   "}), json!({})] {
            assert!(mb.act(&bad, "iPhone").is_err(), "{bad}");
        }
        assert!(mb.act(&json!({"kind": "send", "text": "x".repeat(MAX_TEXT + 1)}), "iPhone").is_err());
        assert!(mb.act(&json!({"kind": "stop"}), "iPhone").is_ok());
        mb.put_state(json!({"busy": false, "cards": []}));
        assert!(mb.act(&json!({"kind": "stop"}), "iPhone").is_err(), "nothing to stop");
        for _ in 0..MAX_QUEUE { let _ = mb.act(&json!({"kind": "send", "text": "hi"}), "iPhone"); }
        assert!(mb.act(&json!({"kind": "send", "text": "one more"}), "iPhone").is_err(), "the queue is capped");
    }

    #[test]
    fn the_phone_hears_a_change_at_once() {
        static MB: Mailbox = Mailbox::new();
        MB.put_state(json!({"busy": false}));
        let v = MB.state_after(u64::MAX, Duration::ZERO)["version"].as_u64().unwrap();
        let t = std::thread::spawn(move || { let s = Instant::now(); let r = MB.state_after(v, Duration::from_secs(5)); (s.elapsed(), r) });
        std::thread::sleep(Duration::from_millis(100));
        MB.put_state(json!({"busy": false})); // the same: no wake-up
        MB.put_state(json!({"busy": true}));
        let (took, r) = t.join().unwrap();
        assert!(took < Duration::from_secs(2), "{took:?}");
        assert_eq!(r["state"]["busy"], true);
    }

    #[test]
    fn what_the_phone_is_called() {
        assert_eq!(device_label("iOS", "steves-iphone"), "iPhone");
        assert_eq!(device_label("iOS", "iPad-Pro"), "iPad");
        assert_eq!(device_label("android", "pixel-9"), "phone");
        assert_eq!(device_label("macOS", "studio"), "studio");
    }
}
