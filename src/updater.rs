//! Self-update from GitHub releases: find the newest tag, download this platform's archive with
//! progress the window can show, unpack it next to the data, and swap the exe when told to.
//! Only github.com pages and release downloads are used, not the API, so its hourly limit never bites.
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

const RELEASES: &str = "https://github.com/MobisKG/RoomsClient/releases";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    #[default]
    Idle,
    Downloading {
        version: String,
        done: u64,
        total: Option<u64>,
    },
    /// Unpacked and waiting for a restart.
    Ready {
        version: String,
    },
    Failed {
        version: String,
        error: String,
    },
}

static STATUS: Mutex<Status> = Mutex::new(Status::Idle);
/// Set by the desktop service: a ready update waits for the person while the window is open.
static ASK_FIRST: AtomicBool = AtomicBool::new(false);
static APPLY: AtomicBool = AtomicBool::new(false);

pub fn status() -> Status {
    STATUS.lock().map(|s| s.clone()).unwrap_or_default()
}

fn set(s: Status) {
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = s;
}

/// The desktop service decides when a ready update goes in (the window's Restart button).
pub fn ask_first(window_open: fn() -> bool) {
    ASK_FIRST.store(true, Ordering::Relaxed);
    let _ = WINDOW_OPEN.set(window_open);
}
static WINDOW_OPEN: std::sync::OnceLock<fn() -> bool> = std::sync::OnceLock::new();

/// The Restart button: swap the exe and start the new one.
pub fn apply_now() {
    APPLY.store(true, Ordering::Relaxed);
}

fn client() -> anyhow::Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .user_agent(concat!("RoomsClient/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .build()?)
}

/// The newest release tag, read from where github.com redirects /releases/latest.
fn latest_tag(http: &reqwest::blocking::Client) -> anyhow::Result<String> {
    let res = http
        .head(format!("{RELEASES}/latest"))
        .send()?
        .error_for_status()?;
    let url = res.url().as_str();
    url.rsplit_once("/tag/")
        .map(|(_, t)| t.to_string())
        .filter(|t| t.starts_with('v'))
        .ok_or_else(|| anyhow::anyhow!("no release tag in {url}"))
}

fn archive_name(tag: &str) -> String {
    let target = self_update::get_target();
    let ext = if cfg!(windows) { "zip" } else { "tar.gz" };
    format!("RoomsClient-{tag}-{target}.{ext}")
}

fn dir() -> PathBuf {
    crate::desktop::home().join("update")
}

fn staged_exe() -> PathBuf {
    dir().join(if cfg!(windows) {
        "RoomsClient.exe"
    } else {
        "RoomsClient"
    })
}

/// Some(version) when a newer release exists.
fn newer(http: &reqwest::blocking::Client) -> anyhow::Result<Option<String>> {
    let tag = latest_tag(http)?;
    let version = tag.trim_start_matches('v').to_string();
    Ok(
        self_update::version::bump_is_greater(env!("CARGO_PKG_VERSION"), &version)?
            .then_some(version),
    )
}

/// Downloads and unpacks `version`; the window watches the progress through `status()`.
fn download(http: &reqwest::blocking::Client, version: &str) -> anyhow::Result<()> {
    let tag = format!("v{version}");
    let name = archive_name(&tag);
    let mut res = http
        .get(format!("{RELEASES}/download/{tag}/{name}"))
        .timeout(Duration::from_secs(600))
        .send()?
        .error_for_status()?;
    let total = res.content_length();
    let _ = std::fs::remove_dir_all(dir());
    std::fs::create_dir_all(dir())?;
    let archive = dir().join(&name);
    let mut file = std::fs::File::create(&archive)?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    loop {
        let n = res.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        done += n as u64;
        set(Status::Downloading {
            version: version.into(),
            done,
            total,
        });
    }
    file.sync_all()?;
    drop(file);
    let kind = if cfg!(windows) {
        self_update::ArchiveKind::Zip
    } else {
        self_update::ArchiveKind::Tar(Some(self_update::Compression::Gz))
    };
    let exe = staged_exe();
    self_update::Extract::from_source(&archive)
        .archive(kind)
        .extract_file(dir(), exe.file_name().unwrap_or_default())?;
    let _ = std::fs::remove_file(&archive);
    if !exe.is_file() {
        anyhow::bail!("{} has no {}", name, exe.display());
    }
    Ok(())
}

/// Puts the staged exe in place of the running one and starts it; on failure keeps the current version
/// running and the next check downloads the update again.
fn install_staged() {
    APPLY.store(false, Ordering::Relaxed);
    match self_replace::self_replace(staged_exe()) {
        Ok(()) => {
            let _ = std::fs::remove_dir_all(dir());
            tracing::info!("update installed");
            restart();
        }
        Err(e) => {
            tracing::error!("cannot install the update: {e}");
            let version = match status() {
                Status::Ready { version } => version,
                _ => String::new(),
            };
            set(Status::Failed {
                version,
                error: e.to_string(),
            });
        }
    }
}

/// One full check: download a newer release if there is one, and install it straight away.
/// Returns the new version when it was installed (the caller restarts).
pub fn install_latest() -> anyhow::Result<Option<String>> {
    let http = client()?;
    let Some(version) = newer(&http)? else {
        return Ok(None);
    };
    download(&http, &version)?;
    self_replace::self_replace(staged_exe())?;
    let _ = std::fs::remove_dir_all(dir());
    Ok(Some(version))
}

/// Starts the freshly installed binary with the same arguments and exits this process.
pub fn restart() -> ! {
    let exe = std::env::current_exe();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut cmd = match exe {
        Ok(exe) => std::process::Command::new(exe),
        Err(e) => {
            tracing::error!("cannot restart: {e}");
            std::process::exit(1);
        }
    };
    cmd.args(&args).env(crate::desktop::RESTARTED, "1");
    // The window was open when the person pressed Restart: open it again in the new version.
    if APPLY.load(Ordering::Relaxed) {
        cmd.env(crate::desktop::SHOW_WINDOW, "1");
    }
    match cmd.spawn() {
        Ok(child) => {
            tracing::info!(pid = child.id(), "restarted after update");
            std::process::exit(0);
        }
        Err(e) => {
            // The new binary is already in place; a supervisor or the next login starts it.
            tracing::error!("cannot restart after update: {e}");
            std::process::exit(1);
        }
    }
}

/// Background loop: first check shortly after start, then every `interval`. A downloaded update
/// goes in at once unless the desktop window is open; then it waits for the Restart button.
pub fn spawn(interval: Duration) {
    std::thread::Builder::new()
        .name("update".into())
        .spawn(move || {
            std::thread::sleep(Duration::from_secs(20));
            loop {
                check_once();
                // Short ticks, so a press of Restart or a closed window is acted on quickly.
                let mut waited = Duration::ZERO;
                while waited < interval {
                    if matches!(status(), Status::Ready { .. })
                        && (APPLY.load(Ordering::Relaxed) || !waits_for_person())
                    {
                        install_staged();
                    }
                    std::thread::sleep(Duration::from_secs(1));
                    waited += Duration::from_secs(1);
                }
            }
        })
        .ok();
}

fn waits_for_person() -> bool {
    ASK_FIRST.load(Ordering::Relaxed) && WINDOW_OPEN.get().is_some_and(|open| open())
}

fn check_once() {
    if matches!(status(), Status::Ready { .. }) {
        return;
    }
    let result = client().and_then(|http| match newer(&http)? {
        Some(v) => {
            tracing::info!(version = %v, "downloading update");
            set(Status::Downloading {
                version: v.clone(),
                done: 0,
                total: None,
            });
            match download(&http, &v) {
                Ok(()) => {
                    set(Status::Ready { version: v });
                    Ok(())
                }
                Err(e) => {
                    set(Status::Failed {
                        version: v,
                        error: e.to_string(),
                    });
                    Err(e)
                }
            }
        }
        None => Ok(()),
    });
    if let Err(e) = result {
        tracing::warn!("update check failed: {e:#}");
    }
}
