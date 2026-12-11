//! What the window shows about the connection, written by the agent threads.
use std::sync::Mutex;

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Server {
    #[default]
    Connecting,
    Online,
    Offline(String),
    /// The server no longer accepts this agent: it was replaced or removed in the hotel.
    Revoked,
}

#[derive(Debug, Clone, Default)]
pub struct Link {
    pub server: Server,
    pub camera: String,
    pub queue: usize,
}

static LINK: Mutex<Option<Link>> = Mutex::new(None);

pub fn get() -> Link {
    LINK.lock().ok().and_then(|l| l.clone()).unwrap_or_default()
}

pub fn update(f: impl FnOnce(&mut Link)) {
    if let Ok(mut l) = LINK.lock() {
        f(l.get_or_insert_with(Link::default));
    }
}

pub fn server(s: Server) {
    update(|l| l.server = s);
}
