// Where swper keeps its files on each system. The Mac paths match the Swift app's, so both
// hosts share models, chats and prefs.
use std::path::PathBuf;

pub fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// swper's data folder: models, chats, servers, reports, prefs.
pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("SWPER_TEST_DATA_DIR") { return PathBuf::from(d); }   // tests only
    if cfg!(target_os = "macos") {
        home().join("Library/Application Support/swper")
    } else if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home().join("AppData/Roaming")).join("swper")
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/share")).join("swper")
    }
}

/// Logs (the model server's output).
pub fn log_dir() -> PathBuf {
    if cfg!(target_os = "macos") { home().join("Library/Logs/swper") } else { data_dir().join("logs") }
}

/// The current chat, history and transcripts. SWPER_CHAT_DIR overrides it, as in the Mac app.
pub fn chat_dir() -> PathBuf {
    std::env::var_os("SWPER_CHAT_DIR").map(PathBuf::from).unwrap_or_else(|| data_dir().join("chat"))
}

/// Writes a file readable only by this user (on Unix).
pub fn write_private(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
    let tmp = path.with_extension("tmp-swper");
    std::fs::write(&tmp, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path)
}
