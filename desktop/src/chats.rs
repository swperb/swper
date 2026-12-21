// Saved chats (current, history, transcripts) and the project folders the person picked.
// Same files as the Mac app: <chat dir>/current.json, history/<id>.json + .meta.json,
// transcripts/<id>.md, all readable only by this user.
use crate::paths;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// A chat id as a safe file name (letters, digits and dashes), or None.
pub fn chat_id(v: &str) -> Option<String> {
    let id: String = v.chars().filter(|c| c.is_alphanumeric() || *c == '-').collect();
    if id.is_empty() || id.len() > 80 { None } else { Some(id) }
}

/// A file name with no folders or odd characters in it.
pub fn safe_name(v: &str) -> String {
    let n: String = v.chars().map(|c| if c.is_alphanumeric() || "-_. ".contains(c) { c } else { '-' }).collect();
    let n = n.trim_start_matches('.').trim().to_string();
    if n.is_empty() { "swper-chat.md".into() } else { n }
}

fn history() -> PathBuf { paths::chat_dir().join("history") }
fn current() -> PathBuf { paths::chat_dir().join("current.json") }

/// `history_only`: the quick bar's chats go to history, never over the main window's current chat.
pub fn save_chat(data: &str, id: Option<&str>, meta: Option<&str>, history_only: bool) -> Result<Value, String> {
    if !history_only { paths::write_private(&current(), data).map_err(|e| e.to_string())?; }
    // Chat history: a chat with an exchange is also kept under its id, with a small summary file.
    if let (Some(id), Some(meta)) = (id.and_then(chat_id), meta) {
        paths::write_private(&history().join(format!("{id}.json")), data).map_err(|e| e.to_string())?;
        paths::write_private(&history().join(format!("{id}.meta.json")), meta).map_err(|e| e.to_string())?;
    }
    Ok(json!(true))
}

pub fn load_chat() -> Value {
    std::fs::read_to_string(current()).map(Value::String).unwrap_or(Value::Null)
}

pub fn list_chats() -> Value {
    let mut list: Vec<Value> = std::fs::read_dir(history()).map(|rd| rd.flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".meta.json"))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()))
        .collect()).unwrap_or_default();
    let key = |v: &Value| v.get("savedAt").and_then(|x| x.as_str()).unwrap_or("").to_string();
    list.sort_by(|a, b| key(b).cmp(&key(a)));
    list.truncate(300);
    Value::Array(list)
}

pub fn open_chat(id: &str) -> Value {
    chat_id(id).and_then(|id| std::fs::read_to_string(history().join(format!("{id}.json"))).ok()).map(Value::String).unwrap_or(Value::Null)
}

pub fn delete_chat(id: &str) -> Result<Value, String> {
    let id = chat_id(id).ok_or("no chat id")?;
    for f in [history().join(format!("{id}.json")), history().join(format!("{id}.meta.json")), paths::chat_dir().join("transcripts").join(format!("{id}.md"))] {
        let _ = std::fs::remove_file(f);
    }
    Ok(json!(true))
}

pub fn save_transcript(id: &str, content: &str) -> Result<Value, String> {
    let id = chat_id(id).ok_or("no chat id")?;
    let f = paths::chat_dir().join("transcripts").join(format!("{id}.md"));
    paths::write_private(&f, content).map_err(|e| e.to_string())?;
    Ok(json!(f.to_string_lossy()))
}

// ---- prefs: the folders the person picked ----
fn prefs_file() -> PathBuf { paths::data_dir().join("prefs.json") }
fn prefs() -> Value { std::fs::read_to_string(prefs_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({})) }
fn save_prefs(v: &Value) { let _ = paths::write_private(&prefs_file(), &v.to_string()); }

/// Remembers a folder the person picked (newest first, at most 50) as the last project.
/// A yes/no preference (for example "autoUpdate"); `default` when never set.
pub fn pref_bool(key: &str, default: bool) -> bool { prefs().get(key).and_then(|v| v.as_bool()).unwrap_or(default) }
pub fn pref_str(key: &str) -> String { prefs().get(key).and_then(|v| v.as_str()).unwrap_or("").to_string() }
pub fn set_pref_str(key: &str, v: &str) { let mut p = prefs(); p[key] = json!(v); save_prefs(&p); }
pub fn set_pref_bool(key: &str, on: bool) { let mut p = prefs(); p[key] = json!(on); save_prefs(&p); }

pub fn remember_project(p: &Path) {
    let path = p.to_string_lossy().to_string();
    let mut v = prefs();
    let mut list: Vec<String> = v.get("projects").and_then(|x| x.as_array())
        .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).filter(|s| *s != path).collect()).unwrap_or_default();
    list.insert(0, path.clone());
    list.truncate(50);
    v["projects"] = json!(list);
    v["lastProject"] = json!(path);
    save_prefs(&v);
}

pub fn forget_last_project() {
    let mut v = prefs();
    if let Some(o) = v.as_object_mut() { o.remove("lastProject"); }
    save_prefs(&v);
}

/// The folder, if the person picked it before and it is still a folder.
pub fn known_project(want: &str) -> Option<PathBuf> {
    if want.is_empty() { return None; }
    let v = prefs();
    let known = v.get("projects").and_then(|x| x.as_array()).map(|a| a.iter().any(|s| s.as_str() == Some(want))).unwrap_or(false)
        || v.get("lastProject").and_then(|x| x.as_str()) == Some(want);
    let p = PathBuf::from(want);
    if known && p.is_dir() { p.canonicalize().ok() } else { None }
}
