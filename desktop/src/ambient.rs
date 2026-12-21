// swper anywhere on the computer: Option+Space brings up a small bar to ask in (the quick bar),
// and a menu-bar item (the tray on Windows and Linux) says calmly what swper is doing.
//
// The bar is a second window on the same page as the main one (web/index.html, in bar mode:
// web/bar.js), so it has the same agent, model, CSP and bridge, and none of the main window's
// chat. Its chats are saved to history only; "Open in swper" opens one in the main window.
// Where a shortcut or tray can't be had (taken by another app, Wayland, no tray on Linux) swper
// says so in its log and carries on without it: no dialog.

use serde_json::Value;
use std::sync::Mutex;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, LogicalSize, Manager, PhysicalPosition, Runtime, WebviewUrl, WebviewWindowBuilder};

pub const BAR: &str = "bar";
const BAR_WIDTH: f64 = 640.0;
const BAR_MIN: f64 = 60.0;
const BAR_MAX: f64 = 460.0;
const SHORTCUT: &str = "Alt+Space";

/// What the pages said they are doing, for the menu-bar item.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Activity { pub main_busy: bool, pub bar_busy: bool, pub helper: Option<String>, pub night: bool }

impl Activity {
    /// The one calm line the menu-bar item shows.
    pub fn label(&self) -> String {
        if self.night { return "Overnight job running".into(); }
        if self.main_busy { if let Some(h) = &self.helper { return format!("{h} is helping"); } }
        if self.main_busy || self.bar_busy { return "Thinking…".into(); }
        "Ready".into()
    }
}

pub struct Ambient<R: Runtime> {
    activity: Mutex<Activity>,
    status_item: Mutex<Option<MenuItem<R>>>,
    tray: Mutex<bool>,        // a menu-bar item / tray is up, so closing the window keeps swper running
    shortcut: Mutex<bool>,    // Option+Space is swper's
    came_from_other_app: Mutex<bool>,   // the bar was opened from another app: give it back on Esc
}

/// One line in swper's own log (Library/Logs/swper/swper.log on a Mac): no personal data.
pub fn note(line: &str) {
    use std::io::Write;
    eprintln!("swper: {line}");
    let dir = crate::paths::log_dir();
    let _ = std::fs::create_dir_all(&dir);
    let f = dir.join("swper.log");
    if std::fs::metadata(&f).map(|m| m.len() > 64_000).unwrap_or(false) { let _ = std::fs::remove_file(&f); }
    if let Ok(mut h) = std::fs::OpenOptions::new().create(true).append(true).open(&f) {
        let _ = writeln!(h, "{} {line}", crate::jobs::stamp());
    }
}

pub fn setup<R: Runtime>(app: &AppHandle<R>) {
    app.manage(Ambient::<R> { activity: Mutex::new(Activity::default()), status_item: Mutex::new(None),
        tray: Mutex::new(false), shortcut: Mutex::new(false), came_from_other_app: Mutex::new(false) });
    if let Err(e) = bar_window(app) { note(&format!("the quick bar couldn't be made: {e}")); }
    // Some Linux desktops have no tray library; tray-icon panics then. Without a tray swper is
    // still swper: the window and the shortcut.
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tray(app)));
    match built {
        Ok(Ok(())) => *app.state::<Ambient<R>>().tray.lock().unwrap() = true,
        Ok(Err(e)) => note(&format!("no menu-bar item: {e}")),
        Err(_) => note("no menu-bar item: this desktop has no tray"),
    }
    shortcut(app);
}

/// The bar, made hidden at start so Option+Space shows it at once.
fn bar_window<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let w = WebviewWindowBuilder::new(app, BAR, WebviewUrl::App("index.html".into()))
        .initialization_script("window.__SWPER_BAR = true;")
        .title("Ask swper")
        .inner_size(BAR_WIDTH, BAR_MIN)
        .resizable(false).maximizable(false).minimizable(false)
        .decorations(false).always_on_top(true).skip_taskbar(true)
        .visible_on_all_workspaces(true).shadow(true)
        .visible(false).focused(false)
        .build()?;
    let h = app.clone();
    w.on_window_event(move |e| match e {
        // Like Spotlight: clicking anywhere else puts it away.
        tauri::WindowEvent::Focused(false) => { if let Some(b) = h.get_webview_window(BAR) { let _ = b.hide(); } }
        tauri::WindowEvent::CloseRequested { api, .. } => { api.prevent_close(); hide_bar(&h); }
        _ => {}
    });
    Ok(())
}

/// A small monochrome mark for the menu bar, drawn here (no image file): a rounded box with a
/// text cursor in it, swper's ▍. macOS tints it (a template image) for light and dark menu bars.
fn template_icon() -> tauri::image::Image<'static> {
    const N: usize = 44;
    let mut px = vec![0u8; N * N * 4];
    let (c, half, r, stroke) = (N as f32 / 2.0, 17.0f32, 6.0f32, 3.2f32);
    for y in 0..N {
        for x in 0..N {
            let (px_, py_) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
            // Distance to a rounded square's edge, for the outline.
            let qx = px_.abs() - (half - r); let qy = py_.abs() - (half - r);
            let out = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
            let ring = (stroke / 2.0 - out.abs() + 0.5).clamp(0.0, 1.0);
            // The cursor: a bar left of the middle.
            let bx = (2.6 - (px_ + 5.0).abs() + 0.5).clamp(0.0, 1.0) * (8.5 - py_.abs() + 0.5).clamp(0.0, 1.0);
            let a = ring.max(bx);
            let i = (y * N + x) * 4;
            px[i + 3] = (a * 255.0) as u8;
        }
    }
    tauri::image::Image::new_owned(px, N as u32, N as u32)
}

fn tray<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let status = MenuItem::with_id(app, "trayStatus", "Ready", false, None::<&str>)?;
    let menu = Menu::with_items(app, &[
        &status,
        &PredefinedMenuItem::separator(app)?,
        &MenuItem::with_id(app, "trayOpen", "Open swper", true, None::<&str>)?,
        &MenuItem::with_id(app, "trayAsk", "Ask…", true, None::<&str>)?,
        &PredefinedMenuItem::separator(app)?,
        &MenuItem::with_id(app, "trayQuit", "Quit swper", true, None::<&str>)?,
    ])?;
    let mac = cfg!(target_os = "macos");
    let icon = if mac { Some(template_icon()) } else { app.default_window_icon().cloned() };
    let mut b = TrayIconBuilder::with_id("swper").menu(&menu).tooltip("swper").show_menu_on_left_click(true);
    if let Some(i) = icon { b = if mac { b.icon_templated(i) } else { b.icon(i) }; }
    b.build(app)?;
    *app.state::<Ambient<R>>().status_item.lock().unwrap() = Some(status);
    Ok(())
}

fn shortcut<R: Runtime>(app: &AppHandle<R>) {
    use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
    if let Err(e) = app.plugin(tauri_plugin_global_shortcut::Builder::new().build()) { note(&format!("no Option+Space: {e}")); return; }
    let r = app.global_shortcut().on_shortcut(SHORTCUT, |app, _, e| { if e.state == ShortcutState::Pressed { toggle_bar(app); } });
    match r {
        Ok(()) => *app.state::<Ambient<R>>().shortcut.lock().unwrap() = true,
        // Usually another app has Option+Space. The menu-bar item's "Ask…" still opens the bar.
        Err(e) => note(&format!("Option+Space is taken, so the quick bar opens from the menu-bar item only ({e})")),
    }
}

/// Menu-bar item clicks (they arrive with the app menu's, menu::on_event).
pub fn on_menu<R: Runtime>(app: &AppHandle<R>, id: &str) -> bool {
    match id {
        "trayOpen" => show_main(app),
        "trayAsk" => show_bar(app),
        "trayQuit" => app.exit(0),
        _ => return false,
    }
    true
}

/// Closing the main window keeps swper running when there's a way back to it (the menu-bar item,
/// the Dock): the model stays warm, so Option+Space answers right away.
pub fn keeps_running<R: Runtime>(app: &AppHandle<R>) -> bool {
    cfg!(target_os = "macos") || app.try_state::<Ambient<R>>().is_some_and(|a| *a.tray.lock().unwrap())
}

pub fn show_main<R: Runtime>(app: &AppHandle<R>) {
    if let Some(w) = app.get_webview_window("main") { let _ = w.unminimize(); let _ = w.show(); let _ = w.set_focus(); }
}

fn toggle_bar<R: Runtime>(app: &AppHandle<R>) {
    let open = app.get_webview_window(BAR).is_some_and(|w| w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false));
    if open { hide_bar(app) } else { show_bar(app) }
}

/// Where Spotlight puts its field: centred, a fifth of the way down the screen the pointer is on.
fn place<R: Runtime>(app: &AppHandle<R>, w: &tauri::WebviewWindow<R>) {
    let m = app.cursor_position().ok().and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    let Some(m) = m else { let _ = w.center(); return };
    let (pos, size, scale) = (m.position(), m.size(), m.scale_factor());
    let x = pos.x as f64 + (size.width as f64 - BAR_WIDTH * scale) / 2.0;
    let y = pos.y as f64 + size.height as f64 / 5.0;
    let _ = w.set_position(PhysicalPosition::new(x.round() as i32, y.round() as i32));
}

pub fn show_bar<R: Runtime>(app: &AppHandle<R>) {
    let Some(w) = app.get_webview_window(BAR) else { return };
    let ours = app.webview_windows().values().any(|x| x.is_focused().unwrap_or(false));
    *app.state::<Ambient<R>>().came_from_other_app.lock().unwrap() = !ours;
    place(app, &w);
    let _ = w.show();
    let _ = w.set_focus();
    let _ = w.eval("window.swperBarShown && window.swperBarShown()");
}

/// Esc: put the bar away and give the keyboard back to whatever the person was in.
pub fn hide_bar<R: Runtime>(app: &AppHandle<R>) {
    if let Some(w) = app.get_webview_window(BAR) { let _ = w.hide(); }
    #[cfg(target_os = "macos")]
    if *app.state::<Ambient<R>>().came_from_other_app.lock().unwrap() { let _ = app.hide(); }
}

/// The bar's page asks for the height its content needs (one line, or the answer too).
pub fn size_bar<R: Runtime>(app: &AppHandle<R>, height: f64) {
    if let Some(w) = app.get_webview_window(BAR) { let _ = w.set_size(LogicalSize::new(BAR_WIDTH, height.clamp(BAR_MIN, BAR_MAX))); }
}

/// "Open in swper": the bar's chat continues in the main window.
pub fn open_in_main<R: Runtime>(app: &AppHandle<R>, id: &str) {
    if let Some(w) = app.get_webview_window(BAR) { let _ = w.hide(); }
    show_main(app);
    let Some(id) = crate::chats::chat_id(id) else { return };
    if let Some(w) = app.get_webview_window("main") { let _ = w.eval(format!("window.swperOpenChat && window.swperOpenChat('{id}')")); }
}

/// A page says what it's doing: {who: "main"|"bar", busy, helper, night}.
pub fn activity<R: Runtime>(app: &AppHandle<R>, a: &Value) {
    let Some(st) = app.try_state::<Ambient<R>>() else { return };
    let busy = a.get("busy").and_then(|v| v.as_bool()).unwrap_or(false);
    let label = {
        let mut cur = st.activity.lock().unwrap();
        if a.get("who").and_then(|v| v.as_str()) == Some("bar") { cur.bar_busy = busy; } else {
            cur.main_busy = busy;
            cur.helper = a.get("helper").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(String::from);
            cur.night = a.get("night").and_then(|v| v.as_bool()).unwrap_or(false);
        }
        cur.label()
    };
    if let Some(item) = st.status_item.lock().unwrap().as_ref() { let _ = item.set_text(&label); }
    if let Some(t) = app.tray_by_id("swper") { let _ = t.set_tooltip(Some(if label == "Ready" { "swper".to_string() } else { format!("swper: {label}") })); }
}

/// For the page: whether Option+Space is swper's (the bar's hint says so only when it is).
pub fn has_shortcut<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<Ambient<R>>().is_some_and(|a| *a.shortcut.lock().unwrap())
}

#[cfg(test)]
mod tests {
    use super::Activity;
    #[test]
    fn the_menu_bar_says_one_calm_thing() {
        let mut a = Activity::default();
        assert_eq!(a.label(), "Ready");
        a.bar_busy = true;
        assert_eq!(a.label(), "Thinking…");
        a.bar_busy = false; a.main_busy = true;
        assert_eq!(a.label(), "Thinking…");
        a.helper = Some("BIGRIG".into());
        assert_eq!(a.label(), "BIGRIG is helping");
        a.main_busy = false;   // BIGRIG stays the helper between turns, but isn't helping right now
        assert_eq!(a.label(), "Ready");
        a.night = true;
        assert_eq!(a.label(), "Overnight job running");
    }
    #[test]
    fn the_icon_is_a_mark_not_a_blank() {
        let i = super::template_icon();
        let alpha: Vec<u8> = i.rgba().chunks(4).map(|p| p[3]).collect();
        assert!(alpha.iter().filter(|&&a| a > 200).count() > 150);
        assert_eq!(alpha[0], 0, "the corners stay clear");
        assert!(i.rgba().chunks(4).all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0), "monochrome");
    }
}
