use crate::config::Layout;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// What the tray dot and the status pill show.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    /// At least one paired PC is connected; the mouse is here.
    Connected,
    /// The mouse and keyboard are on another PC right now.
    Away,
    /// No paired PC is online.
    NotConnected,
    /// Sharing is paused.
    Paused,
    /// Another PC asks to pair: its user is waiting for this PC's user.
    Attention,
}

impl Status {
    pub fn title(self) -> &'static str {
        match self {
            Status::Connected => "Connected",
            Status::Away => "Using another PC",
            Status::NotConnected => "Not connected",
            Status::Paused => "Paused",
            Status::Attention => "Pairing request",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Status::Connected => "mouse is here",
            Status::Away => "mouse and keys are on another PC",
            Status::NotConnected => "no paired PC online yet",
            Status::Paused => "sharing is off until you resume",
            Status::Attention => "another PC wants to pair: open HomeKVM",
        }
    }

    pub fn rgb(self) -> [u8; 3] {
        match self {
            Status::Connected => [46, 160, 67],
            Status::Away => [31, 111, 235],
            Status::NotConnected => [140, 149, 159],
            Status::Paused => [210, 153, 34],
            Status::Attention => [218, 54, 51],
        }
    }
}

/// Another PC as the window and tray show it.
#[derive(Clone, Debug, Default)]
pub struct PeerView {
    pub id: String,
    pub name: String,
    /// Trusted (paired) PC.
    pub paired: bool,
    /// Connected right now.
    pub connected: bool,
    /// Seen on the local network.
    pub found: bool,
    /// Shares its keyboard and mouse (can act as the "server").
    pub shares: bool,
    pub addr: Option<String>,
    /// Its user clicked Pair for this PC; this PC's user can click Pair to go on.
    pub wants_to_pair: bool,
    /// Paired here, but it says it doesn't trust this PC.
    pub untrusted_back: bool,
    /// Connected, on a version before 0.13: it can't sit above or below.
    pub old_for_above_below: bool,
}

/// A pairing waiting for the user to compare codes.
#[derive(Clone, Debug)]
pub struct PairingView {
    pub id: String,
    pub name: String,
    /// The other PC's ID in four groups ("7F3A 9C21 04BE 77D2"), to tell PCs apart.
    pub short_id: String,
    /// "482 913", once both PCs have taken part (None while waiting for the other PC).
    pub code: Option<String>,
    /// The other PC asked.
    pub incoming: bool,
    /// This PC already confirmed; waiting for the other one.
    pub confirmed: bool,
}

/// What the network side reports.
#[derive(Clone, Debug, Default)]
pub struct NetView {
    /// This PC's ID, shortened for display.
    pub my_id: String,
    pub peers: Vec<PeerView>,
    pub pairing: Option<PairingView>,
    /// Connecting to this PC to pair with it.
    pub connecting: Option<String>,
    /// Something to tell the user (pairing declined, PC unreachable, ...).
    pub notice: Option<String>,
    /// This PC's keyboard and mouse are on this PC (by name) right now.
    pub controlling: Option<String>,
    /// This PC is controlled by that PC (by name) right now.
    pub controlled_by: Option<String>,
    /// The same two, by ID.
    pub controlling_id: Option<String>,
    pub controlled_by_id: Option<String>,
    /// A PC this one controlled said keys went into a window there that runs as
    /// administrator, and weren't typed: its name and how many.
    pub admin_window: Option<(String, u32)>,
}

impl NetView {
    pub fn peer(&self, id: &str) -> Option<&PeerView> {
        self.peers.iter().find(|p| p.id == id)
    }
}

/// State shared by the window, the tray thread and the network thread.
#[derive(Default)]
pub struct Shared {
    paused: AtomicBool,
    net: Mutex<NetView>,
    layout: Mutex<Layout>,
    /// What the updater is doing, for the Updates panel.
    update: Mutex<UpdateState>,
}

/// Where an update is, step by step. The GitHub and Microsoft Store versions go through
/// the same steps: checking, downloading, ready (waiting until the user restarts), and
/// installing.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum UpdateState {
    /// Not checked yet.
    #[default]
    Idle,
    Checking,
    UpToDate,
    /// A newer version is in the Store, and the Store needs the user's OK to download it.
    Available(String),
    Downloading { version: String, percent: u8 },
    /// Downloaded and verified: installs when the user clicks "Restart to update".
    Ready(String),
    Installing(String),
    Failed(String),
}

impl Shared {
    pub fn net(&self) -> NetView {
        self.net.lock().map(|v| v.clone()).unwrap_or_default()
    }

    pub fn set_net(&self, view: NetView) {
        if let Ok(mut v) = self.net.lock() {
            *v = view;
        }
    }

    pub fn update(&self) -> UpdateState {
        self.update.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn set_update(&self, state: UpdateState) {
        if let Ok(mut s) = self.update.lock() {
            *s = state;
        }
    }

    pub fn layout(&self) -> Layout {
        self.layout.lock().map(|l| l.clone()).unwrap_or_default()
    }

    pub fn set_layout(&self, layout: &Layout) {
        if let Ok(mut l) = self.layout.lock() {
            *l = layout.clone();
        }
    }

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
        if paused {
            // Pausing always brings the keyboard and mouse back here.
            crate::input::request_release();
        }
    }

    pub fn status(&self) -> Status {
        let net = self.net();
        if self.paused() {
            Status::Paused
        } else if net.controlling.is_some() {
            Status::Away
        } else if net.peers.iter().any(|p| p.wants_to_pair) {
            Status::Attention
        } else if net.peers.iter().any(|p| p.paired && p.connected) {
            Status::Connected
        } else {
            Status::NotConnected
        }
    }
}
