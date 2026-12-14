//! The background service: pairing, the agent, the devices and the tray icon, without any window.
//! The window is another process of this same exe, started on demand and gone when closed, so the
//! graphics stack costs memory only while someone is looking.
use std::path::PathBuf;
use std::process::Child;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::api::{self, AgentState, PairingState};
use crate::config::Config;
use crate::ipc::{self, Request, Snapshot, View};
use crate::link::{self, Server};
use crate::queue::Queue;
use crate::texts::{self, Lang};

static VIEW: Mutex<View> = Mutex::new(View::Starting);
static FOCUS: AtomicU64 = AtomicU64::new(0);
static WINDOW: Mutex<Option<Child>> = Mutex::new(None);
/// What the person at the desk answered to `View::Confirm`.
static ANSWER: Mutex<Option<bool>> = Mutex::new(None);

fn set_view(v: View) {
    *VIEW.lock().unwrap_or_else(|e| e.into_inner()) = v;
}

pub fn run(cfg: &'static Config, fake_camera: Option<PathBuf>) -> anyhow::Result<()> {
    let Some(listener) = crate::desktop::single_instance()? else {
        return Ok(());
    };
    if let Some(how) = std::env::var_os(crate::supervisor::LAST_EXIT) {
        tracing::error!("the previous run of the service ended badly: {how:?}");
    }
    crate::updater::startup();
    let token = ipc::issue_token(listener.local_addr()?.port())?;
    // Before anything slow: a second launch asks this copy to show itself.
    ipc::serve(listener, token, handle);
    crate::desktop::autostart();
    crate::updater::ask_first(window_open);
    crate::devices::start(crate::devices_file(cfg), fake_camera.is_some());

    link::on_revoked(show_window);
    let state = AgentState::load(&cfg.server.state_file);
    let paired = matches!(&state, Ok(Some(s)) if s.confirmed && !s.leaving);
    if matches!(state, Ok(None))
        && let Ok(queue) = Queue::open(&cfg.server.queue_dir, cfg.server.max_queue)
    {
        queue.settle(None);
    }
    crate::supervisor::worker("pairing", move || controller(cfg, fake_camera))?;
    // Nothing to do here until someone scans the QR: show it straight away. Also right after a
    // restart the person asked for from the window.
    if !paired || !tray::AVAILABLE || std::env::var_os(crate::desktop::SHOW_WINDOW).is_some() {
        show_window();
    }
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        "RoomsClient service started"
    );
    tray::run(texts::lang())
}

/// Nobody uploads without a pairing, so nobody else drops the passports that waited too long.
fn drop_old_scans(cfg: &Config) {
    let Ok(queue) = Queue::open(&cfg.server.queue_dir, cfg.server.max_queue) else {
        return;
    };
    let week_ago = chrono::Utc::now() - chrono::Duration::days(7);
    for old in queue.all().iter().filter(|p| p.taken_at < week_ago) {
        queue.remove(old);
    }
}

/// Pairs by QR when there is no identity yet, then runs the agent for good.
fn controller(cfg: &'static Config, fake_camera: Option<PathBuf>) {
    let state = loop {
        match AgentState::load(&cfg.server.state_file) {
            // The program was closed or updated in the middle of signing out.
            Ok(Some(state)) if state.leaving => {
                set_view(View::SigningOut);
                if leave(cfg, state) {
                    continue;
                }
            }
            Ok(Some(state)) if state.confirmed => break state,
            // Also after a restart in the middle of the question.
            Ok(Some(state)) => match confirm(cfg, state) {
                Some(state) => break state,
                None => continue,
            },
            Ok(None) => {}
            Err(e) => tracing::error!("agent state unreadable, pairing anew: {e:#}"),
        }
        drop_old_scans(cfg);
        let offer = match api::start_pairing(&cfg.server.url) {
            Ok(o) => o,
            Err(e) => {
                tracing::warn!("cannot start pairing: {e}");
                set_view(View::NoServer {
                    error: e.to_string(),
                });
                std::thread::sleep(Duration::from_secs(10));
                continue;
            }
        };
        let qr = View::Qr {
            qr: offer.qr.clone(),
            code: offer.code.clone(),
            link: offer.link.clone().filter(|l| web_link(l)),
        };
        set_view(qr.clone());
        let mut failures = 0;
        let paired = loop {
            std::thread::sleep(Duration::from_secs(2));
            match api::poll_pairing(&cfg.server.url, &offer) {
                Ok(PairingState::Pending) => {
                    failures = 0;
                    set_view(qr.clone());
                }
                Ok(PairingState::Expired) => break None,
                Ok(PairingState::Paired(state)) => break Some(state),
                // The server is there and the code still works.
                Err(api::ApiError::Busy(wait)) => {
                    std::thread::sleep(wait.min(Duration::from_secs(15)));
                }
                // Scanning a code the server cannot be asked about leads nowhere, but one failure may be a blink.
                Err(e) => {
                    tracing::warn!("pairing poll failed: {e}");
                    failures += 1;
                    if failures >= 3 {
                        set_view(View::NoServer {
                            error: e.to_string(),
                        });
                    }
                }
            }
        };
        if let Some(state) = paired {
            if let Err(e) = state.save(&cfg.server.state_file) {
                tracing::error!("cannot save agent state: {e:#}");
            }
            // Any phone that saw the code could have scanned it: whose passports go where is for this desk to say.
            if let Some(state) = confirm(cfg, state) {
                tracing::info!(agent_id = state.agent_id, "paired by QR");
                break state;
            }
        }
    };

    let api = api::Api::new(&cfg.server.url, &state.token);
    loop {
        let started = crate::agent::start(cfg, api.clone(), state.property_id, fake_camera.clone());
        match started {
            Ok(()) => break,
            Err(e) => {
                tracing::error!("agent failed to start: {e:#}");
                set_view(View::Broken {
                    error: format!("{e:#}"),
                });
                std::thread::sleep(Duration::from_secs(30));
            }
        }
    }
    set_view(View::Paired {
        property: property_title(&state),
        computer: state.name,
    });
}

/// The system opens whatever it is given, so only a web address gets to the window.
fn web_link(link: &str) -> bool {
    link.starts_with("https://") || link.starts_with("http://")
}

fn property_title(state: &AgentState) -> String {
    state
        .property_name
        .clone()
        .unwrap_or_else(|| format!("#{}", state.property_id))
}

/// Asks at this computer whether the property is the right one; on "no" the server forgets the pairing.
fn confirm(cfg: &Config, mut state: AgentState) -> Option<AgentState> {
    *ANSWER.lock().unwrap_or_else(|e| e.into_inner()) = None;
    set_view(View::Confirm {
        property: property_title(&state),
    });
    show_window();
    let yes = loop {
        if let Some(a) = ANSWER.lock().unwrap_or_else(|e| e.into_inner()).take() {
            break a;
        }
        std::thread::sleep(Duration::from_millis(300));
    };
    set_view(View::Starting);
    if yes {
        state.confirmed = true;
        // Not "paired" until it is on disk: after a restart nobody would remember it. The token exists only here,
        // so it is kept and saved as soon as the disk allows.
        while let Err(e) = state.save(&cfg.server.state_file) {
            tracing::error!("cannot save agent state: {e:#}");
            set_view(View::Broken {
                error: format!("{e:#}"),
            });
            std::thread::sleep(Duration::from_secs(5));
        }
        set_view(View::Starting);
        return Some(state);
    }
    tracing::warn!(
        property_id = state.property_id,
        "pairing declined at this computer"
    );
    if let Err(e) = api::Api::new(&cfg.server.url, &state.token).unpair() {
        tracing::warn!("unpair failed, forgetting the token anyway: {e}");
    }
    if let Err(e) = AgentState::forget(&cfg.server.state_file) {
        tracing::error!("cannot remove agent state: {e}");
    }
    None
}

/// Whether the advice about a failed scan has served its time. The readiness check does not try the lamp, the queue
/// or the disk, so a working scanner alone says nothing about those.
fn old_news(advice: &str, age: chrono::Duration, works: bool, replugged: bool) -> bool {
    match advice {
        "err_queue" | "err_disk" => false,
        "err_lamp" => works && replugged,
        _ => works && (replugged || age > chrono::Duration::minutes(10)),
    }
}

fn snapshot() -> Snapshot {
    let mut l = link::get();
    if let Some(s) = l.last_scan.as_mut()
        && let Some(e) = &s.error
    {
        let works = crate::devices::list().iter().any(|d| d.paired && d.ready);
        let replugged = crate::devices::hardware() > s.hardware;
        // Both times are the server's: the window has only this computer's clock, which may be wrong.
        if old_news(
            crate::capture::advice(e),
            link::now() - s.at,
            works,
            replugged,
        ) {
            s.error = None;
        }
    }
    Snapshot {
        view: VIEW.lock().map(|v| v.clone()).unwrap_or_default(),
        server: match l.server {
            Server::Connecting => "connecting",
            Server::Online => "online",
            Server::Offline(_) => "offline",
            Server::Revoked => "revoked",
        }
        .into(),
        queue: l.queue,
        last_scan: l.last_scan,
        clock_off: link::clock_off(),
        devices: crate::devices::list()
            .into_iter()
            .map(|d| ipc::Device {
                uid: d.uid,
                kind: d.kind.into(),
                model: d.model.into(),
                name: d.name,
                status: d.status,
                error: d.error,
                busy_with: d.busy_with,
                ready: d.ready,
                paired: d.paired,
                download: d.download.map(String::from),
                key: d.key,
            })
            .collect(),
        update: crate::updater::status(),
        focus: FOCUS.load(Ordering::Relaxed),
    }
}

fn handle(request: Request) -> serde_json::Value {
    let ok = serde_json::json!({ "ok": true });
    match request {
        Request::State => serde_json::to_value(snapshot()).unwrap_or_default(),
        Request::Show => {
            show_window();
            ok
        }
        Request::PairDevice { model, key } => {
            crate::devices::pair(&model, &key);
            ok
        }
        Request::Forget { uid } => {
            let in_use = crate::devices::scanner_paired();
            crate::devices::forget(&uid);
            // Windows lets go of the scanner's camera only when the process ends.
            if cfg!(windows) && in_use && !crate::devices::scanner_paired() {
                std::thread::spawn(|| crate::supervisor::restart("scanner forgotten", true));
            }
            ok
        }
        Request::SignOut => {
            sign_out(true);
            ok
        }
        Request::Reset => {
            sign_out(false);
            ok
        }
        Request::ConfirmPairing { yes } => {
            *ANSWER.lock().unwrap_or_else(|e| e.into_inner()) = Some(yes);
            ok
        }
        Request::Reload => {
            std::thread::spawn(|| {
                // After the answer has gone out.
                std::thread::sleep(Duration::from_millis(300));
                crate::supervisor::restart("paired anew", true);
            });
            ok
        }
        Request::ApplyUpdate => {
            crate::updater::apply_now();
            ok
        }
        Request::Quit => quit(),
    }
}

/// Unpairs (or only forgets a token the server already dropped) and starts over with a new QR.
fn sign_out(tell_server: bool) {
    set_view(View::SigningOut);
    let Some(cfg) = Config::current() else {
        return;
    };
    std::thread::spawn(move || {
        let state = AgentState::load(&cfg.server.state_file).ok().flatten();
        let state = state.filter(|_| tell_server).map(|mut s| {
            s.leaving = true;
            if let Err(e) = s.save(&cfg.server.state_file) {
                tracing::warn!("an interrupted sign-out will not be finished: {e:#}");
            }
            s
        });
        // No page may land in the queue after it was emptied.
        crate::agent::stop_camera();
        match state {
            Some(state) => _ = leave(cfg, state),
            None => _ = forget_hotel(cfg),
        }
        // A fresh process is the simplest way to stop every agent thread and show a new QR.
        crate::supervisor::restart("sign out", false);
        std::process::exit(1);
    });
}

/// Sends what is left, unpairs and forgets the hotel; false when its token could not be removed.
fn leave(cfg: &Config, state: AgentState) -> bool {
    let api = api::Api::new(&cfg.server.url, &state.token);
    last_send(cfg, &api, state.property_id);
    if let Err(e) = api.unpair() {
        tracing::warn!("unpair failed, forgetting the token anyway: {e}");
    }
    forget_hotel(cfg)
}

fn forget_hotel(cfg: &Config) -> bool {
    // The next hotel starts with its own list of devices.
    crate::devices::forget_all();
    let gone = AgentState::forget(&cfg.server.state_file);
    if let Err(e) = &gone {
        tracing::error!("cannot remove agent state: {e}");
    }
    gone.is_ok()
}

/// Passports still waiting belong to the hotel being left: sent now if the server takes them, deleted otherwise.
fn last_send(cfg: &Config, api: &api::Api, property_id: u64) {
    let Ok(queue) = Queue::open(&cfg.server.queue_dir, cfg.server.max_queue) else {
        return;
    };
    let until = std::time::Instant::now() + Duration::from_secs(30);
    let ours = |p: &crate::queue::Pending| p.property_id.is_none_or(|id| id == property_id);
    // Round after round while there is time: one failure says nothing about the next scan or the next try.
    'rounds: while std::time::Instant::now() < until && queue.all().iter().any(ours) {
        let mut pause = Duration::from_secs(1);
        for item in queue.all().iter().filter(|p| ours(p)) {
            if std::time::Instant::now() >= until {
                break;
            }
            match crate::agent::send_queued(api, &queue, item) {
                Ok(()) => {
                    queue.remove(item);
                }
                // The hotel dropped this computer: no scan will be taken any more.
                Err(api::ApiError::Unauthorized) => break 'rounds,
                Err(api::ApiError::Busy(wait)) => {
                    pause = wait;
                    break;
                }
                Err(_) => {}
            }
        }
        // Asked to come back later than there is time for.
        if std::time::Instant::now() + pause >= until {
            break;
        }
        std::thread::sleep(pause);
    }
    let left = queue.len();
    if left > 0 {
        tracing::warn!(left, "signing out with unsent scans, deleting them");
    }
    queue.clear();
}

/// For the uninstaller: the hotel forgets this computer and the waiting scans go.
pub fn wipe(cfg: &Config) -> anyhow::Result<()> {
    if let Some(state) = AgentState::load(&cfg.server.state_file)? {
        let api = api::Api::new(&cfg.server.url, &state.token);
        last_send(cfg, &api, state.property_id);
        if let Err(e) = api.unpair() {
            tracing::warn!("unpair failed: {e}");
        }
        AgentState::forget(&cfg.server.state_file)?;
    }
    Queue::open(&cfg.server.queue_dir, cfg.server.max_queue)?.clear();
    Ok(())
}

/// Opens the window process, or brings the open one forward.
pub fn show_window() {
    let mut window = WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(child) = window.as_mut()
        && matches!(child.try_wait(), Ok(None))
    {
        FOCUS.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let spawned = std::process::Command::new(crate::desktop::exe())
        .arg("window")
        .spawn();
    match spawned {
        Ok(child) => *window = Some(child),
        Err(e) => tracing::error!("cannot open the window: {e}"),
    }
}

fn window_open() -> bool {
    WINDOW
        .lock()
        .ok()
        .and_then(|mut w| w.as_mut().map(|c| matches!(c.try_wait(), Ok(None))))
        .unwrap_or(false)
}

pub fn close_window() {
    if let Some(mut child) = WINDOW.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn quit() -> ! {
    close_window();
    // A scan cut short would leave the scanner's lamp on.
    crate::agent::stop_camera();
    crate::updater::uncount_start();
    std::process::exit(0)
}

#[cfg(any(windows, target_os = "macos"))]
mod tray {
    use super::{Lang, texts::t};
    use tray_icon::menu::{Menu, MenuEvent, MenuItem};
    use tray_icon::{MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};
    use winit::application::ApplicationHandler;
    use winit::event::{StartCause, WindowEvent};
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::window::WindowId;

    pub const AVAILABLE: bool = true;

    fn icon() -> Option<tray_icon::Icon> {
        // macOS draws menu-bar icons as one-colour templates it tints itself; Windows shows the colour logo.
        #[cfg(target_os = "macos")]
        let bytes: &[u8] = include_bytes!("../assets/tray-mac.png");
        #[cfg(not(target_os = "macos"))]
        let bytes: &[u8] = include_bytes!("../assets/tray.png");
        let img = image::load_from_memory(bytes).ok()?.to_rgba8();
        let (w, h) = img.dimensions();
        tray_icon::Icon::from_rgba(img.into_raw(), w, h).ok()
    }

    fn build(lang: Lang) -> Option<TrayIcon> {
        let open = MenuItem::new(t(lang, "open"), true, None);
        let quit = MenuItem::new(t(lang, "quit"), true, None);
        let menu = Menu::new();
        menu.append(&open).ok()?;
        menu.append(&quit).ok()?;
        let (open_id, quit_id) = (open.id().clone(), quit.id().clone());
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
            if e.id == open_id {
                super::show_window();
            } else if e.id == quit_id {
                super::quit();
            }
        })));
        TrayIconEvent::set_event_handler(Some(|e: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                ..
            }
            | TrayIconEvent::DoubleClick { .. } = e
            {
                super::show_window();
            }
        }));
        let builder = TrayIconBuilder::new()
            .with_tooltip("RoomsClient")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false);
        let icon = icon()?;
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(icon);
        #[cfg(not(target_os = "macos"))]
        let builder = builder.with_icon(icon);
        match builder.build() {
            Ok(t) => Some(t),
            Err(e) => {
                tracing::warn!("tray icon unavailable: {e}");
                None
            }
        }
    }

    struct App {
        lang: Lang,
        tray: Option<TrayIcon>,
    }

    impl ApplicationHandler for App {
        fn new_events(&mut self, _: &ActiveEventLoop, cause: StartCause) {
            // The tray must be made once the platform's event loop runs (macOS insists).
            if cause == StartCause::Init && self.tray.is_none() {
                self.tray = build(self.lang);
            }
        }
        fn resumed(&mut self, _: &ActiveEventLoop) {}
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
    }

    /// The tray needs the platform's message loop on the main thread; nothing else runs here.
    pub fn run(lang: Lang) -> anyhow::Result<()> {
        let mut builder = EventLoop::builder();
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
            // A menu-bar app: no Dock icon for the service.
            builder.with_activation_policy(ActivationPolicy::Accessory);
        }
        let event_loop = builder.build()?;
        event_loop.set_control_flow(ControlFlow::Wait);
        event_loop.run_app(&mut App { lang, tray: None })?;
        Ok(())
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod tray {
    use super::Lang;
    pub const AVAILABLE: bool = false;

    /// No tray here: the service just keeps working; a second launch opens the window.
    pub fn run(_: Lang) -> anyhow::Result<()> {
        loop {
            std::thread::park();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::old_news;
    use chrono::Duration;

    #[test]
    fn advice_stays_until_it_is_read_or_followed() {
        let (now, later) = (Duration::seconds(5), Duration::minutes(11));
        assert!(!old_news("err_silent", now, true, false));
        assert!(old_news("err_silent", later, true, false));
        assert!(old_news("err_silent", now, true, true));
        assert!(!old_news("err_silent", later, false, true));
        assert!(!old_news("err_lamp", later, true, false));
        assert!(old_news("err_lamp", now, true, true));
        assert!(!old_news("err_disk", later, true, true));
    }
}
