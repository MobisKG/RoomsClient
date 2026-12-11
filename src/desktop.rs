//! Desktop chores of the windowed mode: one instance, a home folder, start at login.
use std::net::TcpListener;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Set on a restart the person asked for from the window: the new process opens it again.
pub const SHOW_WINDOW: &str = "ROOMSCLIENT_SHOW_WINDOW";
pub const RESTARTED: &str = "ROOMSCLIENT_RESTARTED";

/// Where state, queue and logs live: started at login the working directory is not ours.
pub fn home() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    };
    base.unwrap_or_else(std::env::temp_dir).join("RoomsClient")
}

/// Moves into the home folder, bringing a config that sat next to the program.
pub fn enter_home() -> std::io::Result<()> {
    let home = home();
    std::fs::create_dir_all(&home)?;
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(PathBuf::from))
    {
        let side = dir.join("RoomsClient.toml");
        let ours = home.join("RoomsClient.toml");
        if side.exists() && !ours.exists() {
            let _ = std::fs::copy(side, ours);
        }
    }
    std::env::set_current_dir(home)
}

/// Some(listener) for the one running copy; None when another copy is up (it has been asked to show itself).
pub fn single_instance() -> Option<TcpListener> {
    // Right after a restart the old process may still hold the port for a moment.
    let wait = if std::env::var_os(RESTARTED).is_some() {
        10
    } else {
        0
    };
    let until = Instant::now() + Duration::from_secs(wait);
    loop {
        if let Ok(l) = TcpListener::bind(("127.0.0.1", crate::ipc::PORT)) {
            return Some(l);
        }
        if Instant::now() >= until {
            if let Err(e) = crate::ipc::call(crate::ipc::Request::Show) {
                tracing::warn!("another copy holds the port but did not answer: {e:#}");
            }
            return None;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// Starts at login for the signed-in person: Run key on Windows, a LaunchAgent on macOS, XDG autostart on Linux.
/// Rewritten on every start, so a program moved to another folder is still the one that starts.
pub fn autostart() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    if let Some(home) = &home {
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>kg.rooms.RoomsClient</string>
  <key>ProgramArguments</key><array><string>{}</string></array>
  <key>RunAtLoad</key><true/>
  <key>ProcessType</key><string>Interactive</string>
</dict>
</plist>
"#,
            xml_escape(&exe.display().to_string())
        );
        write_if_changed(
            &home.join("Library/LaunchAgents/kg.rooms.RoomsClient.plist"),
            &plist,
        );
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(home) = &home {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=RoomsClient\nExec=\"{}\"\nX-GNOME-Autostart-enabled=true\n",
            exe.display()
        );
        write_if_changed(&base.join("autostart/RoomsClient.desktop"), &entry);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let value = format!("\"{}\"", exe.display());
        let res = std::process::Command::new("reg")
            .args([
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "RoomsClient",
                "/t",
                "REG_SZ",
                "/d",
                &value,
                "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        if let Err(e) = res {
            tracing::warn!("cannot register autostart: {e}");
        }
    }
}

/// A GUI-subsystem exe has no console; borrow the parent's so CLI commands still print.
pub fn attach_console() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(windows))]
fn write_if_changed(path: &std::path::Path, text: &str) {
    if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return;
    }
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(path, text));
    if let Err(e) = written {
        tracing::warn!("cannot register autostart at {}: {e}", path.display());
    }
}

#[cfg(target_os = "macos")]
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
