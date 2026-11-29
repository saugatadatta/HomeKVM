//! Finding, pairing and staying connected with other HomeKVM PCs.
//!
//! - Every PC listens for encrypted QUIC connections (UDP, port 47820 if free).
//! - Every PC announces itself on the local network with mDNS and watches for others.
//! - Pairing: one PC asks, both show the same 6-digit code (derived from the TLS
//!   session), and the user confirms on both. Each PC then remembers the other's ID.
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
use crate::input::{self, Local};
use crate::peers::{self, Paired};
use crate::proto::{self, Edge, Msg};
use crate::state::{NetView, PairingView, PeerView, Shared};
use crate::{tls, win};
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
    if !net.lock().peers.get(&id).is_some_and(|p| p.paired) {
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
    connecting: HashSet<String>,
    notice: Option<String>,
    /// mDNS full name -> peer ID, to handle "service removed".
    mdns_names: HashMap<String, String>,
    /// This PC's keyboard and mouse control another PC right now.
    control: Option<Control>,
    /// Another PC controls this one right now.
    controlled_by: Option<String>,
}

/// Which PC gets this PC's input, and where it sits in the row: 1 is next to this PC
/// on the right, -1 on the left, and so on outward.
struct Control {
    target: String,
    at: i32,
}

/// The paired PC at a place in the row.
fn peer_at(layout: &Layout, at: i32) -> Option<String> {
    match at {
        p if p > 0 => layout.right.get(p as usize - 1).cloned(),
        p if p < 0 => layout.left.get(p.unsigned_abs() as usize - 1).cloned(),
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
}

struct Link {
    conn: quinn::Connection,
    tx: tokio::sync::mpsc::Sender<Msg>,
    since: Instant,
}

struct Pairing {
    id: String,
    code: String,
    incoming: bool,
    local_ok: bool,
    remote_ok: bool,
    started: Instant,
}

impl Inner {
    fn online(&self, id: &str) -> bool {
        self.peers.get(id).is_some_and(|p| p.paired && p.link.is_some())
    }

    /// Input comes back to this PC; `place` puts the cursor at that edge.
    fn stop_control(&mut self, place: Option<(Edge, f32)>) {
        if let Some(c) = self.control.take() {
            self.send(&c.target, Msg::Leave);
            input::release(place);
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

    /// The addresses of connected PCs that aren't paired, for the limits.
    fn unpaired_links(&self) -> Vec<IpAddr> {
        self.peers
            .values()
            .filter(|p| !p.paired)
            .filter_map(|p| p.link.as_ref())
            .map(|l| l.conn.remote_address().ip())
            .collect()
    }

    /// Tell every connected PC this PC's name and sharing.
    fn say_hello_to_all(&self) {
        for (id, peer) in self.peers.iter().filter(|(_, p)| p.link.is_some()) {
            self.send(id, Msg::Hello { name: self.name.clone(), paired: peer.paired, shares: self.shares });
        }
    }

    fn name_of(&self, id: &str) -> String {
        self.peers.get(id).map(|p| p.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| "The other PC".into())
    }

    fn save_paired(&self) {
        let list: Vec<Paired> = self
            .peers
            .iter()
            .filter(|(_, p)| p.paired)
            .map(|(id, p)| Paired { id: id.clone(), name: p.name.clone() })
            .collect();
        if let Err(e) = peers::save(&list) {
            eprintln!("saving paired PCs: {e}");
        }
    }

    /// Both users confirmed: trust each other from now on.
    fn finish_pairing_if_done(&mut self) {
        let done = self.pairing.as_ref().is_some_and(|p| p.local_ok && p.remote_ok);
        if !done {
            return;
        }
        let id = self.pairing.take().map(|p| p.id).unwrap_or_default();
        dlog!("paired with {}", identity::short(&id));
        if let Some(peer) = self.peers.get_mut(&id) {
            peer.paired = true;
        }
        self.notice = None;
        self.save_paired();
        // Tell the other side we trust it now (it reached the same result).
        let name = self.name.clone();
        let shares = self.shares;
        self.send(&id, Msg::Hello { name, paired: true, shares });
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
                    })
                    .collect(),
                pairing: inner.pairing.as_ref().map(|p| PairingView {
                    id: p.id.clone(),
                    name: inner.name_of(&p.id),
                    code: p.code.clone(),
                    incoming: p.incoming,
                    confirmed: p.local_ok,
                }),
                connecting: inner.pending_pair.clone(),
                notice: inner.notice.clone(),
                controlling: inner.control.as_ref().map(|c| inner.name_of(&c.target)),
                controlled_by: inner.controlled_by.as_ref().map(|id| inner.name_of(id)),
                controlling_id: inner.control.as_ref().map(|c| c.target.clone()),
                controlled_by_id: inner.controlled_by.clone(),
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
    for p in peers::load() {
        inner.peers.insert(p.id, Peer { name: p.name, paired: true, ..Default::default() });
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
    let props = [("id", net.me.as_str()), ("name", name.as_str()), ("v", "1")];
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
                .filter(|ip| usable(ip))
                .map(|ip| SocketAddr::new(*ip, port))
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
            if inner.pairing.is_some() || inner.pending_pair.is_some() {
                return;
            }
            inner.notice = None;
            let conn = inner.peers.get(&id).and_then(|p| p.link.as_ref()).map(|l| l.conn.clone());
            match conn {
                Some(conn) => begin_pairing(net, &mut inner, &id, &conn),
                None => {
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
            if ok {
                if let Some(p) = inner.pairing.as_mut() {
                    p.local_ok = true;
                }
                inner.send(&id, Msg::PairAccept);
                inner.finish_pairing_if_done();
            } else {
                inner.send(&id, Msg::PairReject);
                inner.pairing = None;
            }
        }
        Cmd::Forget(id) => {
            let mut inner = net.lock();
            inner.send(&id, Msg::Unpair);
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

/// Show the code on this PC and ask the other PC to show it too.
fn begin_pairing(net: &Net, inner: &mut Inner, id: &str, conn: &quinn::Connection) {
    let Some(code) = tls::pairing_code(conn, &net.me, id) else {
        inner.notice = Some("Couldn't start pairing. Try again.".into());
        return;
    };
    inner.pairing =
        Some(Pairing { id: id.to_string(), code, incoming: false, local_ok: false, remote_ok: false, started: Instant::now() });
    inner.send(id, Msg::PairRequest);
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
    // Limits for PCs that aren't paired: a few links at once, and few from one address.
    let Some(starting) = Slot::take(&STARTING, MAX_STARTING) else {
        conn.close(0u32.into(), b"busy");
        return;
    };
    {
        let inner = net.lock();
        if !inner.peers.get(&id).is_some_and(|p| p.paired) {
            let unpaired = inner.unpaired_links();
            let ip = conn.remote_address().ip();
            if unpaired.len() >= MAX_UNPAIRED_LINKS || unpaired.iter().filter(|a| **a == ip).count() >= MAX_UNPAIRED_PER_IP {
                drop(inner);
                conn.close(0u32.into(), b"busy");
                return;
            }
        }
    }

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
        let my_name = inner.name.clone();
        let my_shares = inner.shares;
        let peer = inner.peers.entry(id.clone()).or_default();
        if let Some(old) = peer.link.as_ref().map(|l| l.conn.clone()) {
            // Two links to the same PC (both dialed at once): both sides keep the one
            // dialed by the PC with the smaller ID.
            let dialer = if dialed { &net.me } else { &id };
            if dialer != std::cmp::min(&net.me, &id) {
                drop(inner);
                writer.abort();
                conn.close(0u32.into(), b"duplicate");
                return;
            }
            old.close(0u32.into(), b"duplicate");
        }
        // The address that just worked is tried first next time.
        let at = conn.remote_address();
        peer.addrs.retain(|a| *a != at);
        peer.addrs.insert(0, at);
        peer.addrs.truncate(8);
        let paired = peer.paired;
        peer.link = Some(Link { conn: conn.clone(), tx: tx.clone(), since: Instant::now() });
        let _ = tx.try_send(Msg::Hello { name: my_name, paired, shares: my_shares });
        dlog!("link up with {} ({})", identity::short(&id), if dialed { "dialed" } else { "incoming" });

        if inner.pending_pair.as_deref() == Some(id.as_str()) {
            inner.pending_pair = None;
            begin_pairing(&net, &mut inner, &id, &conn);
        }
    }
    drop(starting);
    net.publish();

    let paired = |net: &Net, id: &str| net.lock().peers.get(id).is_some_and(|p| p.paired);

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
                    Ok(clip) if paired(&net, &id) => {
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
    let mut open_window = false;
    let mut changed = true;
    {
        let mut inner = net.lock();
        let pairing_with_it = inner.pairing.as_ref().is_some_and(|p| p.id == id);
        let Some(peer) = inner.peers.get_mut(id) else { return };
        match msg {
            Msg::Hello { name, paired, shares } => {
                let name = peers::clean_name(&name);
                let renamed = !name.is_empty() && peer.name != name;
                changed = renamed || peer.shares != shares || peer.paired != paired;
                peer.shares = shares;
                if renamed {
                    peer.name = name;
                }
                let we_trust = peer.paired;
                if we_trust && !paired {
                    // The other PC forgot us; trust has to be mutual.
                    peer.paired = false;
                    inner.notice =
                        Some(format!("{} no longer trusts this PC. Pair again to reconnect.", inner.name_of(id)));
                    inner.save_paired();
                } else if !we_trust && paired && inner.pairing.is_none() {
                    // It trusts us but we don't know it (we forgot it): tell it.
                    inner.send(id, Msg::Unpair);
                } else if we_trust && renamed {
                    inner.save_paired();
                }
            }
            Msg::PairRequest => {
                if inner.pairing.is_some() {
                    inner.send(id, Msg::PairReject);
                } else if let Some(code) = tls::pairing_code(conn, &net.me, id) {
                    inner.pairing = Some(Pairing {
                        id: id.to_string(),
                        code,
                        incoming: true,
                        local_ok: false,
                        remote_ok: false,
                        started: Instant::now(),
                    });
                    inner.notice = None;
                    open_window = true;
                }
            }
            Msg::PairAccept if pairing_with_it => {
                if let Some(p) = inner.pairing.as_mut() {
                    p.remote_ok = true;
                }
                inner.finish_pairing_if_done();
            }
            Msg::PairReject if pairing_with_it => {
                inner.pairing = None;
                inner.notice = Some(format!("{} cancelled pairing.", inner.name_of(id)));
            }
            Msg::Unpair if peer.paired => {
                peer.paired = false;
                inner.notice = Some(format!("{} removed this PC. Pair again to reconnect.", inner.name_of(id)));
                inner.save_paired();
            }
            // Keyboard and mouse messages were handled in on_input_message; anything else
            // (from a PC that isn't paired, or out of turn) changes nothing.
            _ => changed = false,
        }
    }
    if open_window {
        win::show_main_window();
    }
    if changed {
        net.publish();
    }
}

/// Keyboard and mouse sharing messages. Returns other messages untouched.
fn on_input_message(net: &Net, id: &str, msg: Msg) -> Option<Msg> {
    let mut inner = net.lock();
    // Only trusted PCs may move this PC's mouse or type on it.
    let trusted = inner.peers.get(id).is_some_and(|p| p.paired);
    let from_controller = inner.controlled_by.as_deref() == Some(id);
    let to_target = inner.control.as_ref().is_some_and(|c| c.target == id);
    let mut changed = false;

    match msg {
        Msg::Move { dx, dy } if from_controller => {
            if let Some((edge, y)) = input::inject_move(dx, dy) {
                // Pushed past this screen's left or right edge: tell the controller.
                inner.send(id, Msg::Overflow { dir: edge.dir() as i8, y, vertical: false });
            }
        }
        Msg::Button { b, down } if from_controller => input::inject_button(b, down),
        Msg::Wheel { d, h } if from_controller => input::inject_wheel(d, h),
        Msg::Key { vk, sc, ext, down } if from_controller => {
            input::diag::key_received();
            input::inject_key(vk, sc, ext, down)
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
        // Only one step left or right; top and bottom edges (older versions) lead nowhere.
        Msg::Overflow { dir, y, vertical } if to_target && !vertical && (dir == -1 || dir == 1) => {
            let p = inner.control.as_ref().map_or(0, |c| c.at);
            let pos = p + dir as i32;
            if pos == 0 {
                // Back home: the cursor appears at the edge facing that PC.
                let edge = if p > 0 { Edge::Right } else { Edge::Left };
                inner.stop_control(Some((edge, y)));
                changed = true;
            } else if let Some(next) = peer_at(&net.shared.layout(), pos).filter(|n| inner.online(n)) {
                // On along the row to the next PC.
                inner.send(id, Msg::Leave);
                let edge = if dir > 0 { Edge::Left } else { Edge::Right };
                inner.send(&next, Msg::Enter { edge, y });
                inner.control = Some(Control { target: next, at: pos });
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
    let conns: Vec<(String, quinn::Connection)> = net
        .lock()
        .peers
        .iter()
        .filter(|(_, p)| p.paired)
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
            let at = edge.dir();
            let next = peer_at(&net.shared.layout(), at).filter(|id| inner.online(id));
            if let (false, Some(id)) = (busy, next) {
                inner.control = Some(Control { target: id.clone(), at });
                input::capture();
                // Leaving through this screen's right edge arrives through the other's left.
                inner.send(&id, Msg::Enter { edge: edge.opposite(), y });
                changed = true;
            }
        }
        Local::Release => {
            if target.is_some() {
                inner.stop_control(None);
                changed = true;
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
            inner.send(&id, Msg::PairReject);
            inner.pairing = None;
            inner.notice = Some("Pairing timed out. Try again.".into());
            changed = true;
        }

        let pairing_with = inner.pairing.as_ref().map(|p| p.id.clone());
        for (id, peer) in inner.peers.iter_mut() {
            match &peer.link {
                Some(link) => {
                    let idle = !peer.paired && pairing_with.as_deref() != Some(id.as_str()) && link.since.elapsed() > UNPAIRED_IDLE;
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
