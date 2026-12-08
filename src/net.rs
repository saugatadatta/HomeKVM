//! Finding, pairing and staying connected with other HomeKVM PCs.
//!
//! - Every PC listens for encrypted QUIC connections (UDP, port 47820 if free).
//! - Every PC announces itself on the local network with mDNS and watches for others.
//! - Pairing: the user clicks Pair on both PCs, both show the same 6-digit code (from
//!   the TLS session and a random value from each PC, see tls.rs), and the user
//!   confirms on both. Each PC then remembers the other's ID.
//! - Paired PCs reconnect on their own: the PC with the smaller ID dials.
//! - Keyboard and mouse sharing: when the cursor reaches an edge with a paired PC
//!   placed there, this PC becomes the controller and sends its input to that PC
//!   (see input.rs). The target reports when the cursor is pushed past its own edges,
//!   so the mouse can move along the row of PCs or come home.
//! - Shared clipboard: a copy made on this PC goes to every connected paired PC
//!   (see clipboard.rs); copies from them replace this PC's clipboard.
//! - Files: only the list travels with a copy. When another PC pastes, it asks for
//!   each file on a new stream and this PC streams it from disk (see vfiles.rs).
//!
//! Runs on its own thread with a small single-threaded async runtime.

use crate::config::Layout;
use crate::identity::{self, Identity};
use crate::clipboard::{self, Clip};
use crate::input::{self, Landed, Local};
use crate::notice::{self, Notice};
use crate::peers::{self, Paired};
use crate::proto::{self, Edge, Msg};
use crate::state::{NetView, PairingView, PeerView, Shared};
use crate::tls;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::IntoFuture;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

/// Progress lines in the console, development builds only.
macro_rules! dlog {
    ($($arg:tt)*) => {
        if cfg!(debug_assertions) {
            eprintln!("[net] {}", format!($($arg)*));
        }
    };
}

const SERVICE: &str = "_homekvm._udp.local.";
const PORT: u16 = 47820;
const PAIRING_TIMEOUT: Duration = Duration::from_secs(120);
/// Unpaired connections are only for pairing; close them if nothing happens.
const UNPAIRED_IDLE: Duration = Duration::from_secs(90);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

// Limits on what PCs that aren't paired (anyone on the network) can make this PC do.
/// Connections from unpaired PCs at once, in total and from one address.
const MAX_UNPAIRED_LINKS: usize = 8;
const MAX_UNPAIRED_PER_IP: usize = 2;
/// Handshakes in progress; above `RETRY_AFTER`, unverified addresses must prove themselves first.
const MAX_HANDSHAKES: usize = 16;
const RETRY_AFTER: usize = 4;
/// Connections between the handshake and the link being set up.
const MAX_STARTING: usize = 16;
/// Messages an unpaired PC may send on one link (pairing needs a handful).
const UNPAIRED_MESSAGES: u32 = 64;
/// PCs seen on the network but not paired that are kept in the list.
const MAX_UNPAIRED_FOUND: usize = 64;
/// A paired PC that isn't seen on the network is still dialed now and then.
const DIAL_UNSEEN_EVERY: Duration = Duration::from_secs(30);

/// How long a file request or a piece of a file may take to arrive.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const DATA_TIMEOUT: Duration = Duration::from_secs(30);
/// How long one clipboard copy may take to arrive in full.
const CLIP_TIMEOUT: Duration = Duration::from_secs(120);
/// Messages waiting to go out on one link; a PC that stops reading is disconnected.
const SEND_QUEUE: usize = 4096;

static HANDSHAKES: AtomicUsize = AtomicUsize::new(0);
static STARTING: AtomicUsize = AtomicUsize::new(0);

/// Counts one use of a limited slot until dropped.
struct Slot(&'static AtomicUsize);

impl Slot {
    fn take(counter: &'static AtomicUsize, max: usize) -> Option<Slot> {
        if counter.fetch_add(1, SeqCst) >= max {
            counter.fetch_sub(1, SeqCst);
            return None;
        }
        Some(Slot(counter))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}

/// Requests from the window.
pub enum Cmd {
    Pair(String),
    /// The user compared the codes: true = they match, false = cancel.
    Confirm(String, bool),
    Forget(String),
    Rename(String),
    /// "Share my keyboard and mouse" is now on or off (told to paired PCs).
    SetSharing(bool),
    ClearNotice,
}

/// Pieces of a file fetched from another PC for a paste.
pub enum FetchMsg {
    Size(u64),
    Data(Vec<u8>),
    Done,
    Failed(String),
}

/// The running network side, for fetches started from the clipboard thread.
static RUNNING: std::sync::OnceLock<(Arc<Net>, tokio::runtime::Handle)> = std::sync::OnceLock::new();

/// Fetch file `index` of copy `offer` from the paired PC `from`. `size` is the size in
/// the copy's list: a file of any other size is refused. Read the pieces with
/// `blocking_recv` (from a normal thread).
pub fn fetch(from: &str, offer: u64, index: usize, size: u64) -> tokio::sync::mpsc::Receiver<FetchMsg> {
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    let Some((net, handle)) = RUNNING.get() else {
        let _ = tx.try_send(FetchMsg::Failed("not running".into()));
        return rx;
    };
    let conn = net.lock().peers.get(from).filter(|p| p.paired).and_then(|p| p.link.as_ref()).map(|l| l.conn.clone());
    match conn {
        Some(conn) => {
            handle.spawn(fetch_file(conn, offer, index as u32, size, tx));
        }
        None => {
            let _ = tx.try_send(FetchMsg::Failed("that PC isn't connected".into()));
        }
    }
    rx
}

/// Waits for `fut`, but gives up after `limit` (a PC that stops sending).
async fn within<T>(limit: Duration, fut: impl std::future::Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::time::timeout(limit, fut).await.map_err(|_| "the other PC stopped answering".to_string())?
}

async fn fetch_file(conn: quinn::Connection, offer: u64, index: u32, listed: u64, tx: tokio::sync::mpsc::Sender<FetchMsg>) {
    let result: Result<u64, String> = async {
        let (mut send, mut recv) = within(REQUEST_TIMEOUT, async { conn.open_bi().await.map_err(|e| e.to_string()) }).await?;
        within(REQUEST_TIMEOUT, proto::write_fetch(&mut send, &proto::FetchRequest { offer, index })).await?;
        let _ = send.finish();
        let mut size = [0u8; 8];
        within(DATA_TIMEOUT, async { recv.read_exact(&mut size).await.map_err(|e| e.to_string()) }).await?;
        let size = u64::from_be_bytes(size);
        if size == proto::NOT_OFFERED {
            return Err("those files are no longer on the clipboard".into());
        }
        // Never more (or less) than the list said: that's what was checked and allowed.
        if size != listed {
            return Err("the file changed after it was copied".into());
        }
        tx.send(FetchMsg::Size(size)).await.map_err(|e| e.to_string())?;
        let mut left = size;
        let mut buf = vec![0u8; 256 * 1024];
        while left > 0 {
            let want = buf.len().min(left as usize);
            let n = within(DATA_TIMEOUT, async { recv.read(&mut buf[..want]).await.map_err(|e| e.to_string()) })
                .await?
                .ok_or("file ended early")?;
            tx.send(FetchMsg::Data(buf[..n].to_vec())).await.map_err(|e| e.to_string())?;
            left -= n as u64;
        }
        Ok(size)
    }
    .await;
    let _ = tx.send(match result {
        Ok(size) => {
            crate::activity::file_got(size);
            FetchMsg::Done
        }
        Err(e) => {
            crate::activity::file_failed(&e);
            FetchMsg::Failed(e)
        }
    })
    .await;
}

/// Another PC is pasting files copied here: stream the requested file from disk.
async fn serve_file(net: Arc<Net>, id: String, mut send: quinn::SendStream, mut recv: quinn::RecvStream) {
    use tokio::io::AsyncReadExt;
    if net.shared.paused() || !net.lock().peers.get(&id).is_some_and(|p| p.paired) {
        let _ = recv.stop(0u32.into());
        let _ = send.reset(0u32.into());
        return;
    }
    let Ok(req) = within(REQUEST_TIMEOUT, proto::read_fetch(&mut recv)).await else { return };
    let trusted = net.lock().peers.get(&id).is_some_and(|p| p.paired);
    let path = if trusted { clipboard::offered_file(req.offer, req.index as usize) } else { None };
    let file = match path {
        Some(p) => tokio::fs::File::open(p).await.ok(),
        None => None,
    };
    let Some(mut file) = file else {
        let _ = send.write_all(&proto::NOT_OFFERED.to_be_bytes()).await;
        let _ = send.finish();
        return;
    };
    let size = file.metadata().await.map(|m| m.len()).unwrap_or(0);
    if send.write_all(&size.to_be_bytes()).await.is_err() {
        return;
    }
    let mut left = size;
    let mut buf = vec![0u8; 256 * 1024];
    while left > 0 {
        let want = buf.len().min(left as usize);
        match file.read(&mut buf[..want]).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if send.write_all(&buf[..n]).await.is_err() {
                    return;
                }
                left -= n as u64;
            }
        }
    }
    let _ = send.finish();
    let _ = tokio::time::timeout(Duration::from_secs(30), send.stopped()).await;
    if left == 0 {
        crate::activity::file_sent(size);
    }
    dlog!("served file {} of copy {} to {}", req.index, req.offer, identity::short(&id));
}

#[derive(Clone)]
pub struct NetHandle {
    tx: UnboundedSender<Cmd>,
}

impl NetHandle {
    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }

    /// For tests: a handle that goes nowhere.
    #[cfg(test)]
    pub fn dummy() -> Self {
        Self { tx: unbounded_channel().0 }
    }
}

/// Start the network thread. `on_change` runs whenever the shared NetView changes.
pub fn start(shared: Arc<Shared>, name: String, on_change: Arc<dyn Fn() + Send + Sync>) -> NetHandle {
    let (tx, rx) = unbounded_channel();
    // Keyboard and mouse events from this PC's hooks.
    let (local_tx, local_rx) = unbounded_channel();
    input::start(local_tx);
    // Copies made on this PC.
    let (clip_tx, clip_rx) = unbounded_channel();
    clipboard::start(clip_tx);
    std::thread::Builder::new()
        .name("net".into())
        .spawn(move || {
            // Screen coordinates in physical pixels for replaying input.
            unsafe {
                windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(
                    windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                );
            }
            let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(r) => r,
                Err(e) => return fail(&shared, &on_change, e.to_string()),
            };
            let result = runtime.block_on(run(shared.clone(), name, rx, local_rx, clip_rx, on_change.clone()));
            if let Err(e) = result {
                fail(&shared, &on_change, e);
            }
        })
        .expect("start network thread");
    NetHandle { tx }
}

fn fail(shared: &Shared, on_change: &Arc<dyn Fn() + Send + Sync>, error: String) {
    let mut view = shared.net();
    view.notice = Some(format!("Networking couldn't start: {error}"));
    shared.set_net(view);
    on_change();
}

struct Net {
    me: String,
    endpoint: quinn::Endpoint,
    shared: Arc<Shared>,
    on_change: Arc<dyn Fn() + Send + Sync>,
    inner: Mutex<Inner>,
    /// The window and tray are told about changes at most every `PUBLISH_EVERY`.
    published: Mutex<Option<Instant>>,
    publish_pending: AtomicBool,
}

const PUBLISH_EVERY: Duration = Duration::from_millis(50);

#[derive(Default)]
struct Inner {
    name: String,
    name_changed: bool,
    /// This PC shares its keyboard and mouse.
    shares: bool,
    peers: BTreeMap<String, Peer>,
    pairing: Option<Pairing>,
    /// Waiting for a connection so pairing can start.
    pending_pair: Option<String>,
    /// PCs whose user clicked Pair for this PC: their first pairing step, waiting for
    /// this PC's user to click Pair too.
    invites: HashMap<String, Invite>,
    /// PCs whose pairing request recently ended without pairing: asked to wait a bit.
    quiet: HashMap<String, Instant>,
    /// PCs the user forgot here (saved in peers.toml): only they are told so.
    forgotten: Vec<String>,
    /// peers.toml couldn't be opened at start: it isn't written over this time.
    peers_read_only: bool,
    connecting: HashSet<String>,
    notice: Option<String>,
    /// mDNS full name -> peer ID, to handle "service removed".
    mdns_names: HashMap<String, String>,
    /// This PC's keyboard and mouse control another PC right now.
    control: Option<Control>,
    /// Another PC controls this one right now.
    controlled_by: Option<String>,
    /// While controlled: keys typed into administrator windows this visit, how many the
    /// controller was last told, and when.
    admin_keys: u32,
    admin_reported: u32,
    admin_sent: Option<Instant>,
    /// While controlling: a PC said keys went into an administrator window there (its ID
    /// and how many).
    admin_note: Option<(String, u32)>,
    /// The "can't move yet" notice was shown; again only after control has moved.
    blocked_noticed: bool,
}

/// The controller hears about keys going into an administrator window at most this often
/// (the count catches up with the next key).
const ADMIN_REPORT_EVERY: Duration = Duration::from_secs(1);

/// Which PC gets this PC's input, and where it sits in the row: 1 is next to this PC
/// on the right, -1 on the left, and so on outward.
struct Control {
    target: String,
    /// In the column above and below, rather than the row to the left and right.
    vertical: bool,
    /// The place in that row or column: -1 next to this PC on the left (or above), +1 on
    /// the right (or below), and so on outward.
    at: i32,
}

/// The paired PC at a place in the row (or with `vertical`, the column).
fn peer_at(layout: &Layout, vertical: bool, at: i32) -> Option<String> {
    let (before, after) = if vertical { (&layout.above, &layout.below) } else { (&layout.left, &layout.right) };
    match at {
        p if p > 0 => after.get(p as usize - 1).cloned(),
        p if p < 0 => before.get(p.unsigned_abs() as usize - 1).cloned(),
        _ => None,
    }
}

#[derive(Default)]
struct Peer {
    /// That PC shares its keyboard and mouse.
    shares: bool,
    name: String,
    paired: bool,
    found: bool,
    addrs: Vec<SocketAddr>,
    link: Option<Link>,
    /// When this PC last dialed it.
    dialed: Option<Instant>,
    /// Its protocol version (from Hello).
    version: u32,
    /// Paired here, but it says it doesn't trust this PC (it forgot it, or lost its list).
    untrusted_back: bool,
}

impl Peer {
    /// Trusted both ways: may control this PC, share the clipboard and fetch files.
    fn trusted(&self) -> bool {
        self.paired && !self.untrusted_back
    }
}

struct Link {
    conn: quinn::Connection,
    tx: tokio::sync::mpsc::Sender<Msg>,
    since: Instant,
}

struct Pairing {
    id: String,
    /// The connection the pairing runs on (`stable_id`): the code comes from it, so if
    /// that connection ends or is replaced, the pairing ends too.
    link: usize,
    step: Step,
    /// The other PC started.
    incoming: bool,
    local_ok: bool,
    remote_ok: bool,
    started: Instant,
}

/// Where a pairing is (see tls.rs for why the steps are in this order).
enum Step {
    /// This PC sent the hash of its random value; waiting for the other PC's value.
    Committed { nonce: tls::Nonce },
    /// This PC answered with its own value; waiting for the other PC to reveal its.
    Answered { commit: tls::Nonce, nonce: tls::Nonce },
    /// Both PCs show this code.
    Code(String),
}

impl Pairing {
    fn code(&self) -> Option<&String> {
        match &self.step {
            Step::Code(c) => Some(c),
            _ => None,
        }
    }
}

/// Another PC's first pairing step, waiting for this PC's user.
struct Invite {
    commit: tls::Nonce,
    at: Instant,
    /// The connection it came on.
    link: usize,
}

/// Why a pairing was turned down (`Msg::PairReject`).
mod reject {
    /// The user cancelled, or it timed out.
    pub const CANCELLED: u8 = 0;
    /// Busy pairing with another PC.
    pub const BUSY: u8 = 1;
    /// The other PC still has this one as paired: it has to Forget it first.
    pub const STILL_PAIRED: u8 = 2;
    /// Not taking pairing requests right now (too many, or one just ended unanswered).
    pub const NOT_NOW: u8 = 3;
}

/// After a pairing request ends without pairing, that PC's next request waits this long.
const QUIET: Duration = Duration::from_secs(60);
/// At most this many PCs can be waiting for this PC's user at once.
const MAX_INVITES: usize = 8;

impl Inner {
    fn online(&self, id: &str) -> bool {
        self.peers.get(id).is_some_and(|p| p.trusted() && p.link.is_some())
    }

    /// Online, and for a place above or below, on a version that knows those edges.
    fn can_enter(&self, id: &str, vertical: bool) -> bool {
        self.online(id) && (!vertical || self.peers.get(id).is_some_and(|p| p.version >= proto::ABOVE_BELOW))
    }

    /// Turn down a pairing step from `id`. Versions before 0.11 only know a plain reject.
    fn reject(&self, id: &str, reason: u8) {
        let reason = if self.peers.get(id).is_some_and(|p| p.version >= proto::PAIRING) { reason } else { reject::CANCELLED };
        self.send(id, Msg::PairReject { reason });
    }

    /// The connection with stable ID `link` to `id` ended or was replaced: a pairing or
    /// a request on it can't go on.
    fn link_gone(&mut self, id: &str, link: usize) {
        if self.pairing.as_ref().is_some_and(|p| p.id == id && p.link == link) {
            self.pairing = None;
            self.notice = Some(format!("The connection to {} changed while pairing. Try again.", self.name_of(id)));
        }
        if self.invites.get(id).is_some_and(|i| i.link == link) {
            self.invites.remove(id);
        }
    }

    /// Input comes back to this PC; `place` puts the cursor at that edge.
    fn stop_control(&mut self, place: Option<(Edge, f32)>) {
        if let Some(c) = self.control.take() {
            self.send(&c.target, Msg::Leave);
            input::release(place);
        }
    }

    /// `id` is no longer trusted: end any control between it and this PC right away.
    fn release_control_with(&mut self, id: &str) {
        if self.control.as_ref().is_some_and(|c| c.target == id) {
            self.stop_control(None);
        }
        if self.controlled_by.as_deref() == Some(id) {
            self.end_controlled();
        }
    }

    /// A key or click from `id` was replayed here. Windows drops it in a window with more
    /// rights than HomeKVM (one that runs as administrator, say): show the notice (once per window each visit) and tell `id`.
    fn landed(&mut self, id: &str, landed: Landed, key_down: bool) {
        match landed {
            Landed::Here => {
                if key_down && self.admin_reported > 0 {
                    self.admin_keys = 0;
                    self.admin_reported = 0;
                    self.send(id, Msg::AdminWindow { keys: 0 });
                }
            }
            Landed::Higher { window, admin } => {
                if let Some(window) = window {
                    notice::show(Notice::typing(&window, admin, &self.name_of(id)));
                }
                if key_down {
                    self.admin_keys += 1;
                    let due = self.admin_sent.is_none_or(|t| t.elapsed() >= ADMIN_REPORT_EVERY);
                    if self.admin_reported == 0 || due {
                        self.send(id, Msg::AdminWindow { keys: self.admin_keys });
                        self.admin_reported = self.admin_keys;
                        self.admin_sent = Some(Instant::now());
                    }
                }
            }
        }
    }

    /// This PC's keyboard and mouse now control `id`: a new visit there, and the notices
    /// may show again.
    fn new_visit(&mut self, id: &str) {
        self.blocked_noticed = false;
        if self.admin_note.as_ref().is_some_and(|(n, _)| n == id) {
            self.admin_note = None;
        }
    }

    /// Another PC stops controlling this one.
    fn end_controlled(&mut self) {
        if self.controlled_by.take().is_some() {
            input::inject_release_all();
            input::set_controlled(false);
        }
    }

    fn send(&self, id: &str, msg: Msg) {
        if let Some(link) = self.peers.get(id).and_then(|p| p.link.as_ref()) {
            if let Err(tokio::sync::mpsc::error::TrySendError::Full(_)) = link.tx.try_send(msg) {
                // That PC has stopped reading: don't pile up messages for it.
                link.conn.close(0u32.into(), b"not reading");
            }
        }
    }

    /// A new link from `id` at `ip` (not paired) would go over the limits for PCs that
    /// aren't paired. A link it already has doesn't count (it would be replaced).
    fn over_unpaired_limits(&self, id: &str, ip: IpAddr) -> bool {
        let others: Vec<IpAddr> = self
            .peers
            .iter()
            .filter(|(pid, p)| !p.paired && pid.as_str() != id)
            .filter_map(|(_, p)| p.link.as_ref())
            .map(|l| l.conn.remote_address().ip())
            .collect();
        others.len() >= MAX_UNPAIRED_LINKS || others.iter().filter(|a| **a == ip).count() >= MAX_UNPAIRED_PER_IP
    }

    /// Tell every connected PC this PC's name and sharing.
    fn say_hello_to_all(&self) {
        for (id, peer) in self.peers.iter().filter(|(_, p)| p.link.is_some()) {
            self.send(id, Msg::Hello { name: self.name.clone(), paired: peer.paired, shares: self.shares, v: proto::VERSION });
        }
    }

    fn name_of(&self, id: &str) -> String {
        self.peers.get(id).map(|p| p.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| "The other PC".into())
    }

    fn save_paired(&self) {
        if self.peers_read_only {
            return;
        }
        let list: Vec<Paired> = self
            .peers
            .iter()
            .filter(|(_, p)| p.paired)
            .map(|(id, p)| Paired { id: id.clone(), name: p.name.clone() })
            .collect();
        if let Err(e) = peers::save(&list, &self.forgotten) {
            eprintln!("saving paired PCs: {e}");
        }
    }

    /// Stop pairing with `id` (if this PC is): tell it, and show `notice`.
    fn cancel_pairing(&mut self, id: &str, notice: Option<String>) {
        if self.pairing.as_ref().is_some_and(|p| p.id == id) {
            self.reject(id, reject::CANCELLED);
            self.pairing = None;
            if notice.is_some() {
                self.notice = notice;
            }
        }
    }

    /// Both users confirmed: trust each other from now on.
    fn finish_pairing_if_done(&mut self) {
        let done = self.pairing.as_ref().is_some_and(|p| p.code().is_some() && p.local_ok && p.remote_ok);
        if !done {
            return;
        }
        let id = self.pairing.take().map(|p| p.id).unwrap_or_default();
        dlog!("paired with {}", identity::short(&id));
        if let Some(peer) = self.peers.get_mut(&id) {
            peer.paired = true;
            peer.untrusted_back = false;
        }
        self.forgotten.retain(|f| *f != id);
        self.notice = None;
        self.save_paired();
        // Tell the other side we trust it now (it reached the same result).
        let name = self.name.clone();
        let shares = self.shares;
        self.send(&id, Msg::Hello { name, paired: true, shares, v: proto::VERSION });
    }

    /// Forget a PC that's neither trusted, connected nor visible.
    fn prune(&mut self, id: &str) {
        if self.peers.get(id).is_some_and(|p| !p.paired && !p.found && p.link.is_none()) {
            self.peers.remove(id);
        }
    }
}

impl Net {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Let the window and tray know the state changed: right away, or within
    /// `PUBLISH_EVERY` when changes come quickly (so a flood of messages can't keep them busy).
    fn publish(&self) {
        let mut last = self.published.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| t.elapsed() < PUBLISH_EVERY) {
            self.publish_pending.store(true, SeqCst);
            return;
        }
        *last = Some(Instant::now());
        drop(last);
        self.publish_pending.store(false, SeqCst);
        self.publish_now();
    }

    /// A change that waited in `publish`.
    fn publish_if_pending(&self) {
        if self.publish_pending.load(SeqCst) {
            self.publish();
        }
    }

    /// Copy the current state into the shared view and let the window and tray know.
    fn publish_now(&self) {
        let view = {
            let inner = self.lock();
            NetView {
                my_id: identity::short(&self.me),
                peers: inner
                    .peers
                    .iter()
                    .map(|(id, p)| PeerView {
                        id: id.clone(),
                        name: if p.name.is_empty() { "Unnamed PC".into() } else { p.name.clone() },
                        paired: p.paired,
                        connected: p.link.is_some(),
                        found: p.found,
                        shares: p.shares,
                        addr: p
                            .link
                            .as_ref()
                            .map(|l| l.conn.remote_address().ip().to_string())
                            .or_else(|| p.addrs.first().map(|a| a.ip().to_string())),
                        wants_to_pair: inner.invites.contains_key(id),
                        untrusted_back: p.untrusted_back,
                        // Unknown (0) while not connected: don't warn about it then.
                        old_for_above_below: (1..proto::ABOVE_BELOW).contains(&p.version),
                    })
                    .collect(),
                pairing: inner.pairing.as_ref().map(|p| PairingView {
                    id: p.id.clone(),
                    name: inner.name_of(&p.id),
                    short_id: identity::grouped(&p.id),
                    code: p.code().cloned(),
                    incoming: p.incoming,
                    confirmed: p.local_ok,
                }),
                connecting: inner.pending_pair.clone(),
                notice: inner.notice.clone(),
                controlling: inner.control.as_ref().map(|c| inner.name_of(&c.target)),
                controlled_by: inner.controlled_by.as_ref().map(|id| inner.name_of(id)),
                controlling_id: inner.control.as_ref().map(|c| c.target.clone()),
                controlled_by_id: inner.controlled_by.clone(),
                admin_window: inner.admin_note.as_ref().map(|(id, keys)| (inner.name_of(id), *keys)),
            }
        };
        self.shared.set_net(view);
        (self.on_change)();
    }
}

async fn run(
    shared: Arc<Shared>,
    name: String,
    mut cmds: UnboundedReceiver<Cmd>,
    mut local: UnboundedReceiver<Local>,
    mut clips: UnboundedReceiver<Clip>,
    on_change: Arc<dyn Fn() + Send + Sync>,
) -> Result<(), String> {
    let me: Identity = identity::load_or_create()?;

    // Fixed port when free (easier firewall rules), any port otherwise (e.g. a dev second copy).
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT))
        .or_else(|_| UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)))
        .map_err(|e| e.to_string())?;
    let port = socket.local_addr().map_err(|e| e.to_string())?.port();
    let mut endpoint = quinn::Endpoint::new(
        quinn::EndpointConfig::default(),
        Some(tls::server(&me)?),
        socket,
        Arc::new(quinn::TokioRuntime),
    )
    .map_err(|e| e.to_string())?;
    endpoint.set_default_client_config(tls::client(&me)?);
    dlog!("this PC {} listening on UDP {port}", identity::short(&me.id));

    let mut inner = Inner { name, ..Default::default() };
    let saved = peers::load();
    for p in saved.paired {
        inner.peers.insert(p.id, Peer { name: p.name, paired: true, ..Default::default() });
    }
    inner.forgotten = saved.forgotten;
    inner.peers_read_only = saved.read_only;
    if saved.problem.is_some() {
        inner.notice = saved.problem;
    }
    let net = Arc::new(Net {
        me: me.id.clone(),
        endpoint,
        shared,
        on_change,
        inner: Mutex::new(inner),
        published: Mutex::new(None),
        publish_pending: AtomicBool::new(false),
    });
    let _ = RUNNING.set((net.clone(), tokio::runtime::Handle::current()));
    net.publish();

    // Announce this PC and watch for others.
    let mdns = ServiceDaemon::new().map_err(|e| e.to_string())?;
    announce(&mdns, &net, port)?;
    let browse = mdns.browse(SERVICE).map_err(|e| e.to_string())?;
    let (found_tx, mut found_rx) = unbounded_channel();
    std::thread::Builder::new()
        .name("mdns-events".into())
        .spawn(move || {
            while let Ok(event) = browse.recv() {
                if found_tx.send(event).is_err() {
                    break;
                }
            }
        })
        .map_err(|e| e.to_string())?;

    // Incoming connections.
    {
        let net = net.clone();
        tokio::spawn(async move {
            while let Some(incoming) = net.endpoint.accept().await {
                // Many handshakes at once: ask unverified addresses to prove they're real
                // (a spoofed address never answers), and turn the rest away when full.
                let busy = HANDSHAKES.load(SeqCst);
                if !incoming.remote_address_validated() && busy >= RETRY_AFTER && incoming.may_retry() {
                    let _ = incoming.retry();
                    continue;
                }
                let Some(slot) = Slot::take(&HANDSHAKES, MAX_HANDSHAKES) else {
                    incoming.refuse();
                    continue;
                };
                let net = net.clone();
                tokio::spawn(async move {
                    let result = tokio::time::timeout(2 * CONNECT_TIMEOUT, incoming.into_future()).await;
                    drop(slot);
                    if let Ok(Ok(conn)) = result {
                        run_link(net, conn, false).await;
                    }
                });
            }
        });
    }

    let mut tick = tokio::time::interval(Duration::from_secs(3));
    let mut flush = tokio::time::interval(PUBLISH_EVERY * 2);
    loop {
        tokio::select! {
            Some(event) = local.recv() => on_local(&net, event),
            Some(clip) = clips.recv() => share_clip(&net, clip),
            Some(cmd) = cmds.recv() => on_command(&net, cmd),
            Some(event) = found_rx.recv() => on_discovery(&net, event),
            _ = tick.tick() => maintain(&net, &mdns, port),
            _ = flush.tick() => net.publish_if_pending(),
        }
    }
}

fn announce(mdns: &ServiceDaemon, net: &Net, port: u16) -> Result<(), String> {
    let instance = format!("homekvm-{}", &net.me[..16]);
    let host = format!("{instance}.local.");
    let name = net.lock().name.clone();
    let props = [("id", net.me.as_str()), ("name", name.as_str()), ("v", "2")];
    let info = ServiceInfo::new(SERVICE, &instance, &host, "", port, &props[..])
        .map_err(|e| e.to_string())?
        .enable_addr_auto();
    mdns.register(info).map_err(|e| e.to_string())
}

fn on_discovery(net: &Arc<Net>, event: ServiceEvent) {
    match event {
        // mDNS isn't authenticated: anyone on the network can announce anything. So it
        // only ever adds addresses to try, names unpaired PCs, and is capped; a paired PC's
        // name comes from its own encrypted link.
        ServiceEvent::ServiceResolved(info) => {
            let Some(id) = info.get_property_val_str("id").map(str::to_string) else { return };
            if id == net.me || !identity::is_id(&id) {
                return;
            }
            let name = peers::clean_name(info.get_property_val_str("name").unwrap_or(""));
            let port = info.get_port();
            let mut addrs: Vec<SocketAddr> = info
                .get_addresses()
                .iter()
                .map(|ip| ip.to_ip_addr())
                .filter(usable)
                .map(|ip| SocketAddr::new(ip, port))
                .collect();
            addrs.sort_by_key(preference);
            addrs.truncate(4);
            if addrs.is_empty() {
                return;
            }
            {
                let mut inner = net.lock();
                let unpaired_seen = inner.peers.values().filter(|p| !p.paired && p.found).count();
                if !inner.peers.contains_key(&id) && unpaired_seen >= MAX_UNPAIRED_FOUND {
                    return;
                }
                let fullname = info.get_fullname().to_string();
                if !inner.mdns_names.contains_key(&fullname) && inner.mdns_names.len() >= 4 * MAX_UNPAIRED_FOUND {
                    return;
                }
                inner.mdns_names.insert(fullname, id.clone());
                let peer = inner.peers.entry(id.clone()).or_default();
                peer.found = true;
                if peer.paired {
                    // Keep the addresses that worked before, so a false announcement can't
                    // stop this PC from reconnecting.
                    let old = std::mem::take(&mut peer.addrs);
                    peer.addrs = addrs;
                    for a in old {
                        if !peer.addrs.contains(&a) && peer.addrs.len() < 8 {
                            peer.addrs.push(a);
                        }
                    }
                } else {
                    peer.addrs = addrs;
                    if !name.is_empty() {
                        peer.name = name;
                    }
                }
                dlog!("found {} at {:?}", identity::short(&id), peer.addrs);
            }
            net.publish();
        }
        ServiceEvent::ServiceRemoved(_, fullname) => {
            {
                let mut inner = net.lock();
                if let Some(id) = inner.mdns_names.remove(&fullname) {
                    if let Some(peer) = inner.peers.get_mut(&id) {
                        peer.found = false;
                    }
                    inner.prune(&id);
                }
            }
            net.publish();
        }
        _ => {}
    }
}

/// Addresses worth dialing: home and office network ranges only (the socket is IPv4).
/// mDNS never crosses the internet, so anything else is a false announcement.
fn usable(ip: &IpAddr) -> bool {
    match ip {
        // 10/8, 172.16/12, 192.168/16, and 100.64/10 (carrier-grade NAT, some VPNs).
        IpAddr::V4(v4) => v4.is_private() || matches!(v4.octets(), [100, b, ..] if (64..128).contains(&b)),
        IpAddr::V6(_) => false,
    }
}

/// Try typical home-network addresses first; 172.16/12 is often a virtual adapter
/// (WSL, Hyper-V, Docker) that another PC can't reach.
fn preference(addr: &SocketAddr) -> u8 {
    match addr.ip() {
        IpAddr::V4(v4) => match v4.octets() {
            [192, 168, ..] => 0,
            [10, ..] => 1,
            [172, b, ..] if (16..32).contains(&b) => 3,
            _ => 2,
        },
        IpAddr::V6(_) => 4,
    }
}

fn on_command(net: &Arc<Net>, cmd: Cmd) {
    match cmd {
        Cmd::Pair(id) => {
            let mut inner = net.lock();
            if inner.pairing.is_some() || inner.pending_pair.is_some() || inner.peers.get(&id).is_none_or(|p| p.paired) {
                return;
            }
            inner.notice = None;
            let linked = inner.peers.get(&id).is_some_and(|p| p.link.is_some());
            match linked {
                true => begin_pairing(&mut inner, &id),
                false => {
                    let addrs = inner.peers.get(&id).map(|p| p.addrs.clone()).unwrap_or_default();
                    inner.pending_pair = Some(id.clone());
                    drop(inner);
                    spawn_connect(net.clone(), id, addrs);
                }
            }
        }
        Cmd::Confirm(id, ok) => {
            let mut inner = net.lock();
            if inner.pairing.as_ref().is_none_or(|p| p.id != id) {
                return;
            }
            // "Codes match" counts only once both PCs show the code.
            let shown = inner.pairing.as_ref().is_some_and(|p| p.code().is_some());
            if ok && shown {
                if let Some(p) = inner.pairing.as_mut() {
                    p.local_ok = true;
                }
                inner.send(&id, Msg::PairAccept);
                inner.finish_pairing_if_done();
            } else if !ok {
                inner.cancel_pairing(&id, None);
            }
        }
        Cmd::Forget(id) => {
            let mut inner = net.lock();
            inner.release_control_with(&id);
            inner.send(&id, Msg::Unpair);
            inner.forgotten.retain(|f| *f != id);
            inner.forgotten.push(id.clone());
            if let Some(peer) = inner.peers.get_mut(&id) {
                peer.paired = false;
                // Give the Unpair message a moment to go out, then hang up.
                if let Some(link) = &peer.link {
                    let conn = link.conn.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        conn.close(0u32.into(), b"forgotten");
                    });
                }
            }
            inner.save_paired();
            inner.prune(&id);
        }
        Cmd::Rename(name) => {
            let mut inner = net.lock();
            if inner.name != name {
                inner.name = name;
                inner.name_changed = true;
            }
        }
        Cmd::SetSharing(shares) => {
            let mut inner = net.lock();
            if inner.shares != shares {
                inner.shares = shares;
                inner.say_hello_to_all();
            }
        }
        Cmd::ClearNotice => net.lock().notice = None,
    }
    net.publish();
}

/// The user clicked Pair for `id` (now connected): answer its request if it sent one,
/// or take the first step. Never replaces a pairing in progress.
fn begin_pairing(inner: &mut Inner, id: &str) {
    if inner.pairing.is_some() {
        return;
    }
    let Some(link) = inner.peers.get(id).and_then(|p| p.link.as_ref()).map(|l| l.conn.stable_id()) else { return };
    if inner.peers.get(id).is_some_and(|p| (1..proto::PAIRING).contains(&p.version)) {
        inner.notice = Some(old_version_notice(&inner.name_of(id)));
        return;
    }
    let Some(mine) = tls::new_nonce() else {
        inner.notice = Some("Couldn't start pairing. Try again.".into());
        return;
    };
    // A request that came on an earlier connection can't be answered on this one.
    let invite = inner.invites.remove(id).filter(|i| i.link == link);
    let (step, incoming) = match invite {
        Some(invite) => {
            inner.send(id, Msg::PairNonce { nonce: tls::to_hex(&mine) });
            (Step::Answered { commit: invite.commit, nonce: mine }, true)
        }
        None => {
            inner.send(id, Msg::PairStart { commit: tls::to_hex(&tls::commit(&mine)) });
            (Step::Committed { nonce: mine }, false)
        }
    };
    inner.quiet.remove(id);
    inner.pairing =
        Some(Pairing { id: id.to_string(), link, step, incoming, local_ok: false, remote_ok: false, started: Instant::now() });
}

/// The notice for a pairing the other PC turned down.
fn rejected_notice(name: &str, reason: u8) -> String {
    match reason {
        reject::BUSY => format!("{name} is pairing with another PC. Try again in a moment."),
        reject::STILL_PAIRED => format!("{name} still has this PC as paired. Forget this PC on {name}, then pair again."),
        reject::NOT_NOW => format!("{name} isn't taking pairing requests right now. Try again in a minute."),
        _ => format!("{name} cancelled pairing."),
    }
}

fn old_version_notice(name: &str) -> String {
    format!("{name} runs an older HomeKVM. Update it to 0.11 or later on both PCs, then pair.")
}

/// Another PC's first pairing step (its user clicked Pair for this PC).
fn on_pair_start(net: &Net, inner: &mut Inner, conn: &quinn::Connection, id: &str, commit: &str) {
    let Some(commit) = tls::from_hex(commit) else { return };
    let link = conn.stable_id();
    if inner.peers.get(id).is_some_and(|p| p.paired) {
        // It lost or forgot this PC, but this PC still trusts it: Forget comes first.
        inner.reject(id, reject::STILL_PAIRED);
        inner.notice = Some(format!(
            "{} wants to pair again, but it's still paired here. Forget it here first, then pair.",
            inner.name_of(id)
        ));
        return;
    }
    match inner.pairing.as_ref() {
        Some(p) if p.id == id => {
            if matches!(p.step, Step::Committed { .. }) && !p.incoming && p.link == link {
                // Both users clicked Pair at the same moment: the PC with the larger ID
                // answers; the other keeps its first step.
                if net.me.as_str() > id {
                    let Some(mine) = tls::new_nonce() else { return };
                    inner.send(id, Msg::PairNonce { nonce: tls::to_hex(&mine) });
                    if let Some(p) = inner.pairing.as_mut() {
                        p.step = Step::Answered { commit, nonce: mine };
                        p.incoming = true;
                    }
                }
            } else {
                inner.cancel_pairing(id, Some("Pairing failed. Try again.".into()));
            }
        }
        Some(_) => inner.reject(id, reject::BUSY),
        None => {
            let quiet = inner.quiet.get(id).is_some_and(|t| t.elapsed() < QUIET);
            let full = inner.invites.len() >= MAX_INVITES && !inner.invites.contains_key(id);
            if quiet || full {
                inner.reject(id, reject::NOT_NOW);
            } else {
                // Shown in the list and the tray; nothing more until this PC's user clicks Pair.
                inner.invites.insert(id.to_string(), Invite { commit, at: Instant::now(), link });
            }
        }
    }
}

/// The other PC answered this PC's first step with its random value: reveal ours, and
/// both PCs show the code.
fn on_pair_nonce(net: &Net, inner: &mut Inner, conn: &quinn::Connection, id: &str, nonce: &str) {
    let link = conn.stable_id();
    let mine = match inner.pairing.as_ref() {
        Some(Pairing { id: pid, step: Step::Committed { nonce }, link: l, .. }) if pid == id && *l == link => *nonce,
        Some(p) if p.id == id => return inner.cancel_pairing(id, Some("Pairing failed. Try again.".into())),
        _ => return,
    };
    let code = tls::from_hex(nonce).and_then(|theirs| tls::pairing_code(conn, &net.me, id, &mine, &theirs));
    match code {
        Some(code) => {
            inner.send(id, Msg::PairReveal { nonce: tls::to_hex(&mine) });
            if let Some(p) = inner.pairing.as_mut() {
                p.step = Step::Code(code);
            }
        }
        None => inner.cancel_pairing(id, Some("Pairing failed. Try again.".into())),
    }
}

/// The other PC revealed the value it committed to: check it, and show the code.
fn on_pair_reveal(net: &Net, inner: &mut Inner, conn: &quinn::Connection, id: &str, nonce: &str) {
    let link = conn.stable_id();
    let (commit, mine) = match inner.pairing.as_ref() {
        Some(Pairing { id: pid, step: Step::Answered { commit, nonce }, link: l, .. }) if pid == id && *l == link => {
            (*commit, *nonce)
        }
        Some(p) if p.id == id => return inner.cancel_pairing(id, Some("Pairing failed. Try again.".into())),
        _ => return,
    };
    let theirs = tls::from_hex(nonce).filter(|n| tls::commit(n) == commit);
    match theirs.and_then(|theirs| tls::pairing_code(conn, &net.me, id, &theirs, &mine)) {
        Some(code) => {
            if let Some(p) = inner.pairing.as_mut() {
                p.step = Step::Code(code);
            }
        }
        None => {
            let name = inner.name_of(id);
            inner.cancel_pairing(id, Some(format!("Pairing with {name} failed: its answer didn't match. Try again.")));
        }
    }
}

fn spawn_connect(net: Arc<Net>, id: String, addrs: Vec<SocketAddr>) {
    if !net.lock().connecting.insert(id.clone()) {
        return;
    }
    tokio::spawn(async move {
        let mut connected = false;
        for addr in addrs {
            let Ok(connecting) = net.endpoint.connect(addr, "homekvm") else { continue };
            match tokio::time::timeout(CONNECT_TIMEOUT, connecting).await {
                Ok(Ok(conn)) if tls::peer_id(&conn).as_deref() == Some(id.as_str()) => {
                    connected = true;
                    net.lock().connecting.remove(&id);
                    run_link(net.clone(), conn, true).await;
                    // The link never got as far as pairing (it was turned away, say).
                    let mut inner = net.lock();
                    if inner.pending_pair.as_deref() == Some(id.as_str()) {
                        inner.pending_pair = None;
                        inner.notice = Some(format!("Couldn't connect to {}. Try again.", inner.name_of(&id)));
                        drop(inner);
                        net.publish();
                    }
                    break;
                }
                // Someone else answered at that address: not the PC we wanted.
                Ok(Ok(conn)) => conn.close(0u32.into(), b"wrong peer"),
                _ => {}
            }
        }
        if !connected {
            let mut inner = net.lock();
            inner.connecting.remove(&id);
            if inner.pending_pair.as_deref() == Some(id.as_str()) {
                inner.pending_pair = None;
                inner.notice = Some(format!(
                    "Couldn't reach {}. Check that both PCs are on the same network and HomeKVM is allowed through the firewall.",
                    inner.name_of(&id)
                ));
                drop(inner);
                net.publish();
            }
        }
    });
}

/// One connection to another PC, from handshake to hang-up.
async fn run_link(net: Arc<Net>, conn: quinn::Connection, dialed: bool) {
    let Some(id) = tls::peer_id(&conn) else {
        conn.close(0u32.into(), b"no identity");
        return;
    };
    if id == net.me {
        conn.close(0u32.into(), b"self");
        return;
    }
    // Limits for PCs that aren't paired, coming in: a few links at once, and few from one
    // address. Paired PCs and PCs this PC dialed (it checked who answered) never wait.
    let paired_now = net.lock().peers.get(&id).is_some_and(|p| p.paired);
    let starting = if dialed || paired_now {
        None
    } else {
        let Some(slot) = Slot::take(&STARTING, MAX_STARTING) else {
            conn.close(0u32.into(), b"busy");
            return;
        };
        if net.lock().over_unpaired_limits(&id, conn.remote_address().ip()) {
            conn.close(0u32.into(), b"busy");
            return;
        }
        Some(slot)
    };

    // The dialing side opens the control stream (it appears once Hello is written).
    let streams = if dialed {
        tokio::time::timeout(CONNECT_TIMEOUT, conn.open_bi()).await
    } else {
        tokio::time::timeout(CONNECT_TIMEOUT, conn.accept_bi()).await
    };
    let Ok(Ok((mut send, mut recv))) = streams else {
        conn.close(0u32.into(), b"no stream");
        return;
    };

    let (tx, mut rx) = tokio::sync::mpsc::channel::<Msg>(SEND_QUEUE);
    let writer = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if proto::write(&mut send, &msg).await.is_err() {
                break;
            }
        }
    });

    let link_id = conn.stable_id();
    {
        let mut inner = net.lock();
        // Checked again now the link is ready: others may have arrived meanwhile.
        if !dialed && !paired_now && inner.over_unpaired_limits(&id, conn.remote_address().ip()) {
            drop(inner);
            writer.abort();
            conn.close(0u32.into(), b"busy");
            return;
        }
        let my_name = inner.name.clone();
        let my_shares = inner.shares;
        let replaced = inner.peers.get(&id).and_then(|p| p.link.as_ref()).map(|l| l.conn.clone());
        if let Some(old) = replaced {
            // Two links to the same PC (both dialed at once): both sides keep the one
            // dialed by the PC with the smaller ID.
            let dialer = if dialed { &net.me } else { &id };
            if dialer != std::cmp::min(&net.me, &id) {
                drop(inner);
                writer.abort();
                conn.close(0u32.into(), b"duplicate");
                return;
            }
            inner.link_gone(&id, old.stable_id());
            old.close(0u32.into(), b"duplicate");
        }
        let peer = inner.peers.entry(id.clone()).or_default();
        // The address that just worked is tried first next time.
        let at = conn.remote_address();
        peer.addrs.retain(|a| *a != at);
        peer.addrs.insert(0, at);
        peer.addrs.truncate(8);
        let paired = peer.paired;
        peer.link = Some(Link { conn: conn.clone(), tx: tx.clone(), since: Instant::now() });
        let _ = tx.try_send(Msg::Hello { name: my_name, paired, shares: my_shares, v: proto::VERSION });
        dlog!("link up with {} ({})", identity::short(&id), if dialed { "dialed" } else { "incoming" });

        // Pairing starts once this PC knows the other's version (from its Hello), so a
        // version before 0.11 gets a clear message instead of steps it doesn't know.
        let version_known = inner.peers.get(&id).is_some_and(|p| p.version != 0);
        if inner.pending_pair.as_deref() == Some(id.as_str()) && version_known {
            inner.pending_pair = None;
            begin_pairing(&mut inner, &id);
        }
    }
    drop(starting);
    net.publish();

    let paired = |net: &Net, id: &str| net.lock().peers.get(id).is_some_and(|p| p.trusted());

    // Clipboard copies from that PC arrive on their own streams (paired PCs only).
    let clip_reader = {
        let (net, conn, id) = (net.clone(), conn.clone(), id.clone());
        tokio::spawn(async move {
            while let Ok(mut stream) = conn.accept_uni().await {
                if !paired(&net, &id) {
                    let _ = stream.stop(0u32.into());
                    continue;
                }
                let result = within(CLIP_TIMEOUT, proto::read_clip(&mut stream)).await;
                match result {
                    Ok(clip) if paired(&net, &id) && !net.shared.paused() => {
                        dlog!(
                            "clipboard from {}: text {}, image {} bytes, {} files",
                            identity::short(&id),
                            clip.text.as_ref().map_or(0, |t| t.len()),
                            clip.image.as_ref().map_or(0, |i| i.len()),
                            clip.files.as_ref().map_or(0, |f| f.entries.len())
                        );
                        clipboard::apply(clip, id.clone());
                    }
                    Ok(_) => {}
                    Err(e) => {
                        let _ = stream.stop(0u32.into());
                        dlog!("clipboard from {}: {e}", identity::short(&id));
                    }
                }
            }
        })
    };

    // File requests (pastes on that PC) arrive on new two-way streams. Every request's
    // task belongs to this link and ends with it.
    let file_server = {
        let (net, conn, id) = (net.clone(), conn.clone(), id.clone());
        tokio::spawn(async move {
            let mut requests = tokio::task::JoinSet::new();
            while let Ok((send, recv)) = conn.accept_bi().await {
                while requests.try_join_next().is_some() {}
                requests.spawn(serve_file(net.clone(), id.clone(), send, recv));
            }
        })
    };

    // An unpaired PC only gets a few messages: enough to pair.
    let mut unpaired_left = UNPAIRED_MESSAGES;
    while let Ok(msg) = proto::read(&mut recv).await {
        if !paired(&net, &id) {
            if unpaired_left == 0 {
                break;
            }
            unpaired_left -= 1;
        }
        if let Some(msg) = msg {
            on_message(&net, &id, &conn, msg);
        }
    }

    file_server.abort();
    clip_reader.abort();
    writer.abort();
    conn.close(0u32.into(), b"bye");
    dlog!("link down with {}", identity::short(&id));
    {
        let mut inner = net.lock();
        let mine = inner.peers.get(&id).and_then(|p| p.link.as_ref()).is_some_and(|l| l.conn.stable_id() == link_id);
        if mine {
            if let Some(peer) = inner.peers.get_mut(&id) {
                peer.link = None;
            }
            // A dropped connection never leaves the keyboard or mouse stuck elsewhere.
            if inner.control.as_ref().is_some_and(|c| c.target == id) {
                inner.control = None;
                input::release(None);
            }
            if inner.controlled_by.as_deref() == Some(id.as_str()) {
                inner.end_controlled();
            }
            if inner.pairing.as_ref().is_some_and(|p| p.id == id) {
                inner.pairing = None;
                inner.notice = Some(format!("Lost the connection to {} while pairing. Try again.", inner.name_of(&id)));
            }
            inner.invites.remove(&id);
        } else {
            inner.link_gone(&id, link_id);
        }
        inner.prune(&id);
    }
    net.publish();
}

fn on_message(net: &Net, id: &str, conn: &quinn::Connection, msg: Msg) {
    // Mouse moves, keys and buttons arrive hundreds of times a second: handle them
    // without redrawing the window.
    let msg = match on_input_message(net, id, msg) {
        Some(other) => other,
        None => return,
    };
    let mut changed = true;
    {
        let mut inner = net.lock();
        let pairing_with_it = inner.pairing.as_ref().is_some_and(|p| p.id == id);
        let code_shown = pairing_with_it && inner.pairing.as_ref().is_some_and(|p| p.code().is_some());
        let invited = inner.invites.contains_key(id);
        let Some(peer) = inner.peers.get_mut(id) else { return };
        match msg {
            Msg::Hello { name, paired, shares, v } => {
                let name = peers::clean_name(&name);
                let renamed = !name.is_empty() && peer.name != name;
                changed = renamed || peer.shares != shares || peer.paired != paired || peer.version != v;
                peer.shares = shares;
                peer.version = v;
                if renamed {
                    peer.name = name;
                }
                let we_trust = peer.paired;
                // A paired PC that says it doesn't trust this one (any more). Only an
                // explicit Unpair ends trust here, so one PC losing its list never spreads.
                let was_untrusted = peer.untrusted_back;
                if we_trust {
                    peer.untrusted_back = !paired;
                }
                // The user clicked Pair while connecting: now the version is known.
                if inner.pending_pair.as_deref() == Some(id) {
                    inner.pending_pair = None;
                    begin_pairing(&mut inner, id);
                    changed = true;
                }
                if pairing_with_it && v < proto::PAIRING {
                    let notice = old_version_notice(&inner.name_of(id));
                    inner.cancel_pairing(id, Some(notice));
                    changed = true;
                } else if we_trust && !paired {
                    inner.release_control_with(id);
                    if !was_untrusted {
                        inner.notice = Some(format!(
                            "{} doesn't trust this PC. Forget it here, then pair again.",
                            inner.name_of(id)
                        ));
                    }
                } else if we_trust && paired {
                    if renamed {
                        inner.save_paired();
                    }
                } else if !we_trust && paired && inner.pairing.is_none() && inner.forgotten.iter().any(|f| f == id) {
                    // It trusts us, but the user forgot it here: tell it.
                    inner.send(id, Msg::Unpair);
                } else if !we_trust && !paired && inner.forgotten.iter().any(|f| f == id) {
                    // It has forgotten this PC too: nothing more to tell it.
                    inner.forgotten.retain(|f| f != id);
                    inner.save_paired();
                }
            }
            // An older version asking to pair: it can't do the new steps.
            Msg::PairRequest => {
                inner.reject(id, reject::CANCELLED);
                inner.notice = Some(old_version_notice(&inner.name_of(id)));
            }
            Msg::PairStart { commit } => on_pair_start(net, &mut inner, conn, id, &commit),
            Msg::PairNonce { nonce } => on_pair_nonce(net, &mut inner, conn, id, &nonce),
            Msg::PairReveal { nonce } => on_pair_reveal(net, &mut inner, conn, id, &nonce),
            // Counts only once this PC shows the code too (the steps arrive in order).
            Msg::PairAccept if code_shown => {
                if let Some(p) = inner.pairing.as_mut() {
                    p.remote_ok = true;
                }
                inner.finish_pairing_if_done();
            }
            Msg::PairReject { reason } if pairing_with_it => {
                inner.pairing = None;
                inner.notice = Some(rejected_notice(&inner.name_of(id), reason));
            }
            // It withdrew its request before this PC's user answered.
            Msg::PairReject { .. } if invited => {
                inner.invites.remove(id);
            }
            Msg::Unpair if peer.paired => {
                peer.paired = false;
                inner.release_control_with(id);
                inner.notice = Some(format!("{} removed this PC. Pair again to reconnect.", inner.name_of(id)));
                inner.save_paired();
            }
            // Keyboard and mouse messages were handled in on_input_message; anything else
            // (from a PC that isn't paired, or out of turn) changes nothing.
            _ => changed = false,
        }
    }
    if changed {
        net.publish();
    }
}

/// Keyboard and mouse sharing messages. Returns other messages untouched.
fn on_input_message(net: &Net, id: &str, msg: Msg) -> Option<Msg> {
    let mut inner = net.lock();
    // Only trusted PCs may move this PC's mouse or type on it.
    let trusted = inner.peers.get(id).is_some_and(|p| p.trusted());
    let from_controller = trusted && inner.controlled_by.as_deref() == Some(id);
    let to_target = inner.control.as_ref().is_some_and(|c| c.target == id);
    let mut changed = false;

    match msg {
        Msg::Move { dx, dy } if from_controller => {
            if let Some((edge, y)) = input::inject_move(dx, dy) {
                // Pushed past an edge of this screen: tell the controller.
                inner.send(id, Msg::Overflow { dir: edge.dir() as i8, y, vertical: edge.vertical() });
            }
        }
        Msg::Button { b, down } if from_controller => {
            let landed = input::inject_button(b, down);
            inner.landed(id, landed, false);
        }
        Msg::Wheel { d, h } if from_controller => input::inject_wheel(d, h),
        Msg::Key { vk, sc, ext, down } if from_controller => {
            input::diag::key_received();
            let landed = input::inject_key(vk, sc, ext, down);
            inner.landed(id, landed, down);
        }
        Msg::Key { .. } => input::diag::key_ignored(),
        Msg::Move { .. } | Msg::Button { .. } | Msg::Wheel { .. } => {}

        // A PC that isn't paired gets no answer at all.
        Msg::Enter { .. } if !trusted => {}
        Msg::Enter { edge, y } => {
            if !input::available() || net.shared.paused() {
                // Can't or won't be controlled right now: send the mouse back.
                inner.send(id, Msg::TakeOver);
            } else {
                // Someone else's mouse arriving here wins over our own outgoing control.
                inner.stop_control(None);
                if inner.controlled_by.as_deref() != Some(id) {
                    inner.end_controlled();
                }
                inner.controlled_by = Some(id.to_string());
                (inner.admin_keys, inner.admin_reported, inner.admin_sent) = (0, 0, None);
                input::set_controlled(true);
                input::inject_enter(edge, y);
                changed = true;
            }
        }
        Msg::Leave => {
            if from_controller {
                inner.end_controlled();
                changed = true;
            }
        }
        // One step along the row (or column) the controlled PC sits in. A push the other
        // way leads nowhere: there are no PCs at the corners.
        Msg::Overflow { dir, y, vertical }
            if to_target && (dir == -1 || dir == 1) && inner.control.as_ref().is_some_and(|c| c.vertical == vertical) =>
        {
            let p = inner.control.as_ref().map_or(0, |c| c.at);
            let pos = p + dir as i32;
            if pos == 0 {
                // Back home: the cursor appears at the edge facing that PC.
                inner.stop_control(Some((Edge::toward(vertical, p), y)));
                changed = true;
            } else if let Some(next) = peer_at(&net.shared.layout(), vertical, pos).filter(|n| inner.can_enter(n, vertical)) {
                // On along the row (or column) to the next PC, through the edge facing back.
                inner.send(id, Msg::Leave);
                inner.send(&next, Msg::Enter { edge: Edge::toward(vertical, -(dir as i32)), y });
                inner.new_visit(&next);
                inner.control = Some(Control { target: next, vertical, at: pos });
                changed = true;
            }
        }
        Msg::Overflow { .. } => {}
        Msg::TakeOver => {
            if to_target {
                inner.stop_control(None);
                changed = true;
            }
        }
        Msg::AdminWindow { keys } if trusted => {
            let note = (keys > 0).then(|| (id.to_string(), keys));
            if note.is_some() || inner.admin_note.as_ref().is_some_and(|(n, _)| n == id) {
                inner.admin_note = note;
                changed = true;
            }
        }
        Msg::AdminWindow { .. } => {}
        other => return Some(other),
    }
    drop(inner);
    if changed {
        net.publish();
    }
    None
}

/// A copy made on this PC: send it to every connected paired PC. Last copy wins.
fn share_clip(net: &Arc<Net>, clip: Clip) {
    // Paused: nothing is shared, the clipboard and files included.
    if net.shared.paused() {
        return;
    }
    let conns: Vec<(String, quinn::Connection)> = net
        .lock()
        .peers
        .iter()
        .filter(|(_, p)| p.trusted())
        .filter_map(|(id, p)| p.link.as_ref().map(|l| (id.clone(), l.conn.clone())))
        .collect();
    crate::activity::clip_sent(&clip, conns.len());
    let clip = Arc::new(clip);
    for (id, conn) in conns {
        let clip = clip.clone();
        tokio::spawn(async move {
            if let Err(e) = proto::send_clip(&conn, &clip).await {
                dlog!("clipboard to {}: {e}", identity::short(&id));
            }
        });
    }
}

/// Events from this PC's own keyboard and mouse hooks.
fn on_local(net: &Arc<Net>, event: Local) {
    let mut inner = net.lock();
    let target = inner.control.as_ref().map(|c| c.target.clone());
    let mut changed = false;
    match event {
        Local::Move { dx, dy } => {
            if let Some(t) = &target {
                inner.send(t, Msg::Move { dx, dy });
            }
        }
        Local::Button { b, down } => {
            if let Some(t) = &target {
                inner.send(t, Msg::Button { b, down });
            }
        }
        Local::Wheel { d, h } => {
            if let Some(t) = &target {
                inner.send(t, Msg::Wheel { d, h });
            }
        }
        Local::Key { vk, sc, ext, down } => {
            if let Some(t) = &target {
                inner.send(t, Msg::Key { vk, sc, ext, down });
                input::diag::key_sent();
            }
        }
        Local::EdgePush { edge, y } => {
            let busy = target.is_some() || inner.controlled_by.is_some() || net.shared.paused();
            let (vertical, at) = (edge.vertical(), edge.dir());
            let next = peer_at(&net.shared.layout(), vertical, at).filter(|id| inner.can_enter(id, vertical));
            if let (false, Some(id)) = (busy, next) {
                inner.new_visit(&id);
                inner.control = Some(Control { target: id.clone(), vertical, at });
                input::capture();
                // Leaving through this screen's right edge arrives through the other's left.
                inner.send(&id, Msg::Enter { edge: edge.opposite(), y });
                changed = true;
            }
        }
        // Ctrl+Alt+Home, "Bring mouse back here", Pause, locking this PC: the keyboard and
        // mouse come back here, whichever way they went.
        Local::Release => {
            if target.is_some() {
                inner.stop_control(None);
                changed = true;
            }
            if let Some(id) = inner.controlled_by.clone() {
                inner.send(&id, Msg::TakeOver);
                inner.end_controlled();
                changed = true;
            }
        }
        Local::Blocked { edge } => {
            // A window with more rights has the keyboard here, so control can't move: say
            // so once (until control has moved), if a PC is there to move to.
            let to = match edge {
                Some(edge) => peer_at(&net.shared.layout(), edge.vertical(), edge.dir()).filter(|id| inner.can_enter(id, edge.vertical())),
                None => target.clone(),
            };
            if let (Some(to), false) = (to, inner.blocked_noticed) {
                inner.blocked_noticed = true;
                let (window, admin) = input::blocked_window();
                notice::show(Notice::moving(&window, admin, &inner.name_of(&to)));
            }
        }
        Local::Activity => {
            // Someone is using this PC's own keyboard or mouse: they take over.
            if let Some(id) = inner.controlled_by.clone() {
                inner.send(&id, Msg::TakeOver);
                inner.end_controlled();
                changed = true;
            }
        }
    }
    drop(inner);
    if changed {
        net.publish();
    }
}

/// Every few seconds: timeouts, reconnecting paired PCs, and name changes.
fn maintain(net: &Arc<Net>, mdns: &ServiceDaemon, port: u16) {
    let mut dial = Vec::new();
    let mut announce_again = false;
    let mut changed = false;
    {
        let mut inner = net.lock();

        if let Some(p) = inner.pairing.as_ref().filter(|p| p.started.elapsed() > PAIRING_TIMEOUT) {
            let id = p.id.clone();
            inner.cancel_pairing(&id, Some("Pairing timed out. Try again.".into()));
            changed = true;
        }
        // Requests this PC's user didn't answer in time.
        let expired: Vec<String> =
            inner.invites.iter().filter(|(_, i)| i.at.elapsed() > PAIRING_TIMEOUT).map(|(id, _)| id.clone()).collect();
        for id in expired {
            inner.invites.remove(&id);
            inner.reject(&id, reject::CANCELLED);
            inner.quiet.insert(id, Instant::now());
            changed = true;
        }
        inner.quiet.retain(|_, t| t.elapsed() < QUIET);

        let pairing_with = inner.pairing.as_ref().map(|p| p.id.clone());
        let invited: HashSet<String> = inner.invites.keys().cloned().collect();
        for (id, peer) in inner.peers.iter_mut() {
            match &peer.link {
                Some(link) => {
                    let busy = pairing_with.as_deref() == Some(id.as_str()) || invited.contains(id);
                    let idle = !peer.paired && !busy && link.since.elapsed() > UNPAIRED_IDLE;
                    if idle {
                        link.conn.close(0u32.into(), b"idle");
                    }
                }
                None => {
                    // Paired PCs are dialed while seen on the network, and now and then
                    // when not (a false "gone" announcement can't keep them apart).
                    let due = peer.found || peer.dialed.is_none_or(|t| t.elapsed() >= DIAL_UNSEEN_EVERY);
                    if peer.paired && due && net.me < *id && !peer.addrs.is_empty() {
                        peer.dialed = Some(Instant::now());
                        dial.push((id.clone(), peer.addrs.clone()));
                    }
                }
            }
        }

        if inner.name_changed {
            inner.name_changed = false;
            announce_again = true;
            inner.say_hello_to_all();
        }
    }
    if announce_again {
        if let Err(e) = announce(mdns, net, port) {
            eprintln!("mDNS announce: {e}");
        }
    }
    for (id, addrs) in dial {
        spawn_connect(net.clone(), id, addrs);
    }
    if changed {
        net.publish();
    }
}
