// The menu bar (macOS). Items that act on the chat hand off to the page through
// window.swperMenu, like the Mac app (AppDelegate.buildMenu in app/main.swift). Windows and
// Linux keep the window clean, as Claude Desktop does there: the page's own buttons and
// keyboard shortcuts (web/app.js) do the same things.

use tauri::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Manager, Runtime};

pub fn build<R: Runtime>(app: &AppHandle<R>, auto_update: bool) -> tauri::Result<Menu<R>> {
    let item = |id: &str, title: &str, key: Option<&str>| MenuItem::with_id(app, id, title, true, key);
    let sep = || PredefinedMenuItem::separator(app);
    let swper = Submenu::with_items(app, "swper", true, &[
        &PredefinedMenuItem::about(app, Some("About swper"), None)?,
        &item("checkUpdates", "Check for Updates…", None)?,
        &CheckMenuItem::with_id(app, "autoUpdate", "Update Automatically", true, auto_update, None::<&str>)?,
        &sep()?,
        &CheckMenuItem::with_id(app, "devMode", "Developer Mode", true, crate::custom::on(), None::<&str>)?,
        &sep()?,
        &PredefinedMenuItem::hide(app, Some("Hide swper"))?,
        &PredefinedMenuItem::hide_others(app, None)?,
        &PredefinedMenuItem::show_all(app, None)?,
        &sep()?,
        &PredefinedMenuItem::quit(app, Some("Quit swper"))?,
    ])?;
    let edit = Submenu::with_items(app, "Edit", true, &[
        &PredefinedMenuItem::undo(app, None)?, &PredefinedMenuItem::redo(app, None)?, &sep()?,
        &PredefinedMenuItem::cut(app, None)?, &PredefinedMenuItem::copy(app, None)?,
        &PredefinedMenuItem::paste(app, None)?, &PredefinedMenuItem::select_all(app, None)?,
    ])?;
    let chat = Submenu::with_items(app, "Chat", true, &[
        &item("new", "New Chat", Some("CmdOrCtrl+N"))?,
        &item("open", "Open Project Folder…", Some("CmdOrCtrl+O"))?,
        &sep()?,
        &item("export", "Export Chat…", Some("CmdOrCtrl+Shift+E"))?,
        &item("copyId", "Copy Chat ID", Some("CmdOrCtrl+Shift+I"))?,
        &item("panel", "Show or Hide Side Panel", Some("CmdOrCtrl+."))?,
        &item("connections", "Connections…", None)?,
    ])?;
    let window = Submenu::with_items(app, "Window", true, &[
        &PredefinedMenuItem::minimize(app, None)?, &PredefinedMenuItem::maximize(app, Some("Zoom"))?,
        &sep()?, &PredefinedMenuItem::close_window(app, None)?,
    ])?;
    let help = Submenu::with_items(app, "Help", true, &[&item("report", "Report a Problem…", None)?, &item("accessLog", "Show Access Log", None)?])?;
    Menu::with_items(app, &[&swper, &edit, &chat, &window, &help])
}

pub fn on_event(app: &AppHandle, e: MenuEvent) {
    let id = e.id().as_ref();
    match id {
        "checkUpdates" => { if let Some(u) = crate::UPDATER.get() { std::thread::spawn(move || u.check(true)); } }
        "autoUpdate" => { if let Some(u) = crate::UPDATER.get() { u.set_automatic(!u.automatic()); } }
        // Developer Mode (custom.rs). Turning it on goes through the page, which opens swper's copy
        // as the project. Turning it off works without the page, in case the person's copy can't start.
        "accessLog" => { let _ = crate::access::reveal(); }
        "devMode" if crate::custom::on() => {
            let _ = crate::customize(app, false);
            if let Some(w) = app.get_webview_window("main") { let _ = w.eval("window.swperBeforeReload && window.swperBeforeReload(); location.reload()"); }
        }
        "new" | "open" | "devMode" | "export" | "copyId" | "panel" | "connections" | "report" => {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.eval(format!("window.swperMenu && window.swperMenu('{id}')"));
            }
        }
        _ => {}
    }
}
