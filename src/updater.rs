use std::time::Duration;

use self_update::VersionStatus;

const REPO_OWNER: &str = "MobisKG";
const REPO_NAME: &str = "RoomsClient";

/// Checks the latest GitHub release and, if newer, replaces the running binary.
/// Returns the new version when an update was installed.
pub fn install_latest() -> anyhow::Result<Option<String>> {
    let status = self_update::backends::github::Update::configure()
        .repo_owner(REPO_OWNER)
        .repo_name(REPO_NAME)
        .bin_name("RoomsClient")
        .current_version(self_update::cargo_crate_version!())
        .unattended()
        .build()?
        .update()?;
    Ok(match status {
        VersionStatus::Updated(v) => Some(v),
        _ => None,
    })
}

/// Starts the freshly installed binary with the same arguments and exits this process.
pub fn restart() -> ! {
    let exe = std::env::current_exe();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match exe.and_then(|exe| {
        std::process::Command::new(exe)
            .args(&args)
            .env(crate::desktop::RESTARTED, "1")
            .spawn()
    }) {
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

/// Background loop: first check shortly after start, then every `interval`.
pub fn spawn(interval: Duration) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(30));
        loop {
            match install_latest() {
                Ok(Some(v)) => {
                    tracing::info!(version = %v, "update installed");
                    restart();
                }
                Ok(None) => tracing::debug!("no update available"),
                Err(e) => tracing::warn!("update check failed: {e}"),
            }
            std::thread::sleep(interval);
        }
    });
}
