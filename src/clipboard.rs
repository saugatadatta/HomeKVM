//! The shared clipboard: one clipboard across all paired PCs, last copy wins.
//!
//! A hidden window listens for clipboard changes (`AddClipboardFormatListener`).
//! When you copy text or an image, it is handed to the network side, which sends it
//! to every connected paired PC. A PC that receives a copy puts it on its own
//! clipboard, replacing what was there, and remembers that change as its own so it
//! isn't sent back (no ping-pong).
//!
//! Never sent: anything a password manager marks as private, i.e. the clipboard
//! history opt-outs `ExcludeClipboardContentFromMonitorProcessing`,
//! `CanIncludeInClipboardHistory = 0` and `CanUploadToCloudClipboard = 0`.
//!
//! Files: copying files or folders sends only the list (names and sizes). This PC
//! keeps the "offer" (the real paths) and serves file data when another PC pastes.
//! The receiving PC puts a data object on its clipboard (see vfiles.rs) that fetches
//! the data at paste time: as real files in a private cache for small copies, or as
//! virtual files streamed straight into place for big ones.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::Mutex;
use tokio::sync::mpsc::UnboundedSender;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::Shell::DragQueryFileW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, PostMessageW, RegisterClassW, TranslateMessage,
    HWND_MESSAGE, MSG, WM_APP, WM_CLIPBOARDUPDATE, WNDCLASSW,
};

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
/// Progress lines in the console, development builds only.
macro_rules! dlog {
    ($($arg:tt)*) => {
        if cfg!(debug_assertions) {
            eprintln!("[clipboard] {}", format!($($arg)*));
        }
    };
}

/// Name of a marker format on everything HomeKVM puts on the clipboard, so no copy of
/// HomeKVM ever shares again what came from another PC.
pub const MARKER: &str = "HomeKVM.FromAnotherPC";
/// A copied folder tree with more entries than this isn't offered.
const MAX_ENTRIES: usize = 10_000;
/// Bigger images aren't shared (a 4K screenshot is about 33 MB).
pub const MAX_IMAGE: usize = 64 * 1024 * 1024;
pub const MAX_TEXT: usize = 16 * 1024 * 1024;
const WM_APPLY: u32 = WM_APP + 1;

/// One clipboard copy: text, an image (a Windows DIB), files, or a mix.
#[derive(Clone, Debug, Default)]
pub struct Clip {
    pub text: Option<String>,
    pub image: Option<Vec<u8>>,
    pub files: Option<FileList>,
}

/// Copied files and folders: just the list. The data stays on the PC that copied them
/// until another PC pastes.
#[derive(Clone, Debug, Serialize, Deserialize, Hash, PartialEq)]
pub struct FileList {
    /// Identifies this copy, so a paste can't fetch from an older one.
    pub offer: u64,
    pub entries: Vec<FileEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Hash, PartialEq)]
pub struct FileEntry {
    /// Relative path such as `Photos\2026\beach.jpg`; top-level items have no `\`.
    pub path: String,
    pub size: u64,
    pub dir: bool,
    /// The file came from the internet (Windows' "Mark of the Web", zone 3 or 4): the
    /// pasted copy gets the same mark, so Office's Protected View and SmartScreen still
    /// treat it with care. Versions before 0.11 don't send it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<u8>,
}

impl FileList {
    pub fn total(&self) -> u64 {
        self.entries.iter().fold(0u64, |sum, e| sum.saturating_add(e.size))
    }

    /// A list from another PC is accepted only if every entry is a plain relative name
    /// inside the copy: no drive, no `..`, no network path, nothing Windows treats
    /// specially, and every folder listed before what's inside it. One bad entry
    /// rejects the whole list.
    pub fn check(&self) -> Result<(), String> {
        if self.entries.is_empty() || self.entries.len() > MAX_ENTRIES {
            return Err("bad number of entries".into());
        }
        let mut folders = std::collections::HashSet::new();
        let mut seen = std::collections::HashSet::new();
        for entry in &self.entries {
            check_relative_path(&entry.path)?;
            if entry.dir && entry.size != 0 {
                return Err("a folder with a size".into());
            }
            let key = entry.path.to_lowercase();
            if !seen.insert(key.clone()) {
                return Err("the same name twice".into());
            }
            if let Some((parent, _)) = key.rsplit_once('\\') {
                if !folders.contains(parent) {
                    return Err("an entry before its folder".into());
                }
            }
            if entry.dir {
                folders.insert(key);
            }
        }
        Ok(())
    }

    /// The entries at the top of the copy (no folder above them).
    pub fn is_top_level(entry: &FileEntry) -> bool {
        !entry.path.contains(['\\', '/'])
    }

    /// Some file in the copy came from the internet.
    pub fn has_internet_files(&self) -> bool {
        self.entries.iter().any(|e| e.zone.is_some_and(|z| z >= 3))
    }
}

/// The internet zone of a file (its Zone.Identifier stream), when it's 3 (internet) or
/// 4 (restricted).
pub fn zone_of(path: &Path) -> Option<u8> {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let text = std::fs::read(&stream).ok()?;
    let text = String::from_utf8_lossy(&text[..text.len().min(4096)]).into_owned();
    let zone: u8 = text.lines().find_map(|l| l.trim().strip_prefix("ZoneId=")).and_then(|z| z.trim().parse().ok())?;
    (3..=4).contains(&zone).then_some(zone)
}

/// A Windows DIB (bitmap) that's safe to put on the clipboard: a known header, sane
/// dimensions, and as many bytes as the header says.
pub fn dib_ok(bytes: &[u8]) -> bool {
    let u32_at = |i: usize| bytes.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let i32_at = |i: usize| u32_at(i).map(|v| v as i32);
    let u16_at = |i: usize| bytes.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let (Some(header), Some(w), Some(h), Some(planes), Some(bits), Some(compression)) =
        (u32_at(0), i32_at(4), i32_at(8), u16_at(12), u16_at(14), u32_at(16))
    else {
        return false;
    };
    if !matches!(header, 40 | 52 | 56 | 108 | 124) || planes != 1 || !matches!(bits, 1 | 4 | 8 | 16 | 24 | 32) {
        return false;
    }
    if w <= 0 || h == 0 || w > 32_768 || h.unsigned_abs() > 32_768 {
        return false;
    }
    // BI_RGB and BI_BITFIELDS only (what screenshots and image apps put there).
    let masks = match compression {
        0 => 0,
        3 if header == 40 => 12,
        3 => 0,
        _ => return false,
    };
    let colors = match u32_at(32) {
        Some(n) if n > 256 => return false,
        Some(0) | None if bits <= 8 => 1usize << bits,
        Some(n) => n as usize,
        None => 0,
    };
    let row = (w as usize * bits as usize).div_ceil(32) * 4;
    let pixels = row.saturating_mul(h.unsigned_abs() as usize);
    let needed = (header as usize).saturating_add(masks).saturating_add(colors * 4).saturating_add(pixels);
    needed <= bytes.len()
}

/// A relative path with `\` between names, each name valid on Windows.
pub fn check_relative_path(path: &str) -> Result<(), String> {
    // The same limit the sending side uses: pasted names must fit Windows' 260 characters.
    if path.is_empty() || path.encode_utf16().count() >= 259 {
        return Err("bad name length".into());
    }
    if path.contains('/') {
        return Err("a / in a name".into());
    }
    for part in path.split('\\') {
        check_name(part)?;
    }
    Ok(())
}

/// One file or folder name: what Explorer itself would accept.
fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name == "." || name == ".." {
        return Err("an empty or dot name".into());
    }
    if name.encode_utf16().count() > 255 {
        return Err("a name too long".into());
    }
    if name.chars().any(|c| (c as u32) < 0x20 || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')) {
        return Err("a character Windows doesn't allow in names".into());
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err("a name ending in a dot or space".into());
    }
    // CON, NUL, COM1 and so on are devices, with or without an extension.
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.chars().count() == 4
            && stem.chars().nth(3).is_some_and(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³')));
    if reserved {
        return Err("a device name".into());
    }
    Ok(())
}

impl Clip {
    pub fn is_empty(&self) -> bool {
        self.text.is_none() && self.image.is_none() && self.files.is_none()
    }

    fn fingerprint(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.text.hash(&mut h);
        self.image.hash(&mut h);
        self.files.hash(&mut h);
        h.finish()
    }
}

/// The last copy this PC sent or received. The same content is never sent or
/// written twice, which also stops two copies of HomeKVM that share one clipboard
/// (the dev setup) from echoing each other.
static LAST: AtomicU64 = AtomicU64::new(0);

static TX: std::sync::OnceLock<UnboundedSender<Clip>> = std::sync::OnceLock::new();
static WINDOW: AtomicUsize = AtomicUsize::new(0);
static SHARE_TEXT: AtomicBool = AtomicBool::new(true);
static SHARE_IMAGES: AtomicBool = AtomicBool::new(true);
static SHARE_FILES: AtomicBool = AtomicBool::new(true);
/// Copies up to this many bytes paste as real files; bigger ones as virtual files.
static REAL_FILE_LIMIT: AtomicU64 = AtomicU64::new(50 * 1024 * 1024);
/// Files copied on this PC: the offer ID, each entry's real path (None for folders), and
/// when it was made.
static OFFER: Mutex<Option<Offer>> = Mutex::new(None);

struct Offer {
    id: u64,
    paths: Vec<Option<PathBuf>>,
    made: std::time::Instant,
}
/// Clipboard sequence number of the change we made ourselves.
static OUR_CHANGE: AtomicU32 = AtomicU32::new(0);
/// Counts copies made on this PC; a folder walk still running for an older copy is
/// dropped when a newer copy comes.
static COPY_COUNT: AtomicU64 = AtomicU64::new(0);
/// A file copy can be fetched by other PCs for this long.
const OFFER_LIFETIME: std::time::Duration = std::time::Duration::from_secs(60 * 60);
/// Walking a copied folder tree stops after this long (it would only offer part of it).
const WALK_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);
/// Clipboard sequence number when a copy from another PC was accepted. If the local
/// "clipboard changed" note for that same state is handled afterwards, it isn't a new
/// copy made here (two copies of HomeKVM watching one clipboard see the same change).
static APPLIED_AT: AtomicU32 = AtomicU32::new(0);
/// Copies from other PCs waiting to be written, with the ID of the PC they came from.
static INCOMING: Mutex<VecDeque<(Clip, String)>> = Mutex::new(VecDeque::new());

/// Start watching the clipboard; copies made on this PC go to `tx`.
pub fn start(tx: UnboundedSender<Clip>) {
    let _ = TX.set(tx);
    crate::vfiles::clear_cache();
    std::thread::Builder::new().name("clipboard".into()).spawn(run).ok();
}

/// Which kinds to share (Settings). Applies to sending and receiving.
pub fn set_options(text: bool, images: bool, files: bool, real_file_limit_mb: u32) {
    SHARE_TEXT.store(text, SeqCst);
    SHARE_IMAGES.store(images, SeqCst);
    SHARE_FILES.store(files, SeqCst);
    REAL_FILE_LIMIT.store(real_file_limit_mb as u64 * 1024 * 1024, SeqCst);
}

/// The real path of an entry in the current file copy on this PC, if `offer` is still
/// the latest copy (last copy wins: older offers can't be fetched).
pub fn offered_file(offer: u64, index: usize) -> Option<PathBuf> {
    let mut guard = OFFER.lock().ok()?;
    let current = guard.as_mut()?;
    if current.id != offer || current.made.elapsed() > OFFER_LIFETIME {
        return None;
    }
    // A paste in progress keeps the copy available (the hour counts from the last fetch).
    current.made = std::time::Instant::now();
    current.paths.get(index)?.clone()
}

/// A copy arrived from the PC with ID `from`: put it on this PC's clipboard.
pub fn apply(mut clip: Clip, from: String) {
    if !SHARE_TEXT.load(SeqCst) {
        clip.text = None;
    }
    if !SHARE_IMAGES.load(SeqCst) {
        clip.image = None;
    }
    if !SHARE_FILES.load(SeqCst) {
        clip.files = None;
    }
    // Two file copies crossing on the way (made at almost the same moment): the newer
    // one wins on both PCs, so exactly one PC keeps its files on offer.
    let ours_is_newer = match (&clip.files, OFFER.lock().ok().and_then(|o| o.as_ref().map(|o| o.id))) {
        (Some(theirs), Some(ours)) => ours > theirs.offer,
        _ => false,
    };
    if ours_is_newer {
        dlog!("ignored files from {}: this PC's copy is newer", crate::identity::short(&from));
        return;
    }
    // An image that isn't a well-formed bitmap never reaches the clipboard (other apps
    // would have to make sense of it).
    if clip.image.as_ref().is_some_and(|i| !dib_ok(i)) {
        clip.image = None;
    }
    if clip.is_empty() || LAST.swap(clip.fingerprint(), SeqCst) == clip.fingerprint() {
        return;
    }
    dlog!("applying copy from {}: {}", crate::identity::short(&from), describe(&clip));
    crate::activity::clip_got(&clip);
    APPLIED_AT.store(unsafe { GetClipboardSequenceNumber() }, SeqCst);
    // Another PC's copy is now the latest: files copied here can no longer be pasted, and
    // a folder still being listed here for an older copy is dropped.
    if let Ok(mut offer) = OFFER.lock() {
        *offer = None;
        COPY_COUNT.fetch_add(1, SeqCst);
    }
    if let Ok(mut q) = INCOMING.lock() {
        q.push_back((clip, from));
    }
    let hwnd = WINDOW.load(SeqCst);
    if hwnd != 0 {
        unsafe {
            PostMessageW(hwnd as HWND, WM_APPLY, 0, 0);
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn run() {
    unsafe {
        // The clipboard thread is an OLE apartment: the data object for pasted files
        // lives here (vfiles.rs).
        crate::vfiles::init_thread();
        let module = GetModuleHandleW(std::ptr::null());
        let class = wide("HomeKVM.Clipboard");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: module,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        // A message-only window: never shown, just receives clipboard notifications.
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            module,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return;
        }
        WINDOW.store(hwnd as usize, SeqCst);
        AddClipboardFormatListener(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CLIPBOARDUPDATE => {
            on_local_copy(hwnd);
            0
        }
        WM_APPLY => {
            loop {
                let next = INCOMING.lock().ok().and_then(|mut q| q.pop_front());
                match next {
                    Some((clip, from)) => write(hwnd, &clip, from),
                    None => break,
                }
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Someone copied something on this PC.
unsafe fn on_local_copy(hwnd: HWND) {
    let seq = GetClipboardSequenceNumber();
    if seq == OUR_CHANGE.load(SeqCst) {
        return; // our own write of a copy from another PC
    }
    if seq == APPLIED_AT.load(SeqCst) {
        dlog!("not sharing: a copy from another PC already replaced this clipboard state");
        return;
    }
    if IsClipboardFormatAvailable(RegisterClipboardFormatW(wide(MARKER).as_ptr())) != 0 {
        return; // came from another PC through HomeKVM (possibly another copy of it)
    }
    let (text, images, files) = (SHARE_TEXT.load(SeqCst), SHARE_IMAGES.load(SeqCst), SHARE_FILES.load(SeqCst));
    if !open(hwnd) {
        return;
    }
    let (clip, paths) = if is_private() {
        (Clip::default(), Vec::new())
    } else {
        let paths = if files { read_file_paths() } else { Vec::new() };
        let clip = Clip {
            text: if text { read_text() } else { None },
            image: if images { read_bytes(CF_DIB, MAX_IMAGE) } else { None },
            files: None,
        };
        (clip, paths)
    };
    CloseClipboard();
    let count = match OFFER.lock() {
        Ok(_guard) => COPY_COUNT.fetch_add(1, SeqCst) + 1,
        Err(_) => return,
    };
    if paths.is_empty() {
        finish_local_copy(clip, None, count);
        return;
    }
    // Walking a big or slow folder tree happens on its own thread, so the clipboard
    // (and copies from other PCs) never wait for it.
    std::thread::Builder::new()
        .name("copied-files".into())
        .spawn(move || {
            let offer = list_files(&paths, std::time::Instant::now() + WALK_LIMIT);
            if offer.is_none() {
                crate::activity::file_failed(
                    "not shared: the copy is too big or slow to list, or has names other PCs can't take",
                );
            }
            finish_local_copy(clip, offer, count);
        })
        .ok();
}

/// Share a copy made here once its file list (if any) is ready.
fn finish_local_copy(mut clip: Clip, mut offer: Option<(FileList, Vec<Option<PathBuf>>)>, count: u64) {
    // Everything below happens under the offer lock, so a newer copy (made here or
    // arriving from another PC, both of which count up COPY_COUNT under this lock) can't
    // slip in between the check and the sending.
    let Ok(mut current) = OFFER.lock() else { return };
    if COPY_COUNT.load(SeqCst) != count {
        return; // a newer copy was made meanwhile
    }
    // Any new copy here replaces the previous file offer (last copy wins). The same
    // files announced again (some apps set the clipboard several times) keep their offer.
    if let (Some((list, real)), Some(cur)) = (offer.as_mut(), current.as_ref()) {
        if *real == cur.paths {
            list.offer = cur.id;
        }
    }
    *current = offer.as_ref().map(|(list, real)| Offer { id: list.offer, paths: real.clone(), made: std::time::Instant::now() });
    clip.files = offer.map(|(list, _)| list);
    if !clip.is_empty() && LAST.swap(clip.fingerprint(), SeqCst) != clip.fingerprint() {
        dlog!("sharing a copy made here: {}", describe(&clip));
        if let Some(tx) = TX.get() {
            let _ = tx.send(clip);
        }
    }
}

fn describe(clip: &Clip) -> String {
    let mut parts = Vec::new();
    if let Some(t) = &clip.text {
        parts.push(format!("text {} chars", t.chars().count()));
    }
    if let Some(i) = &clip.image {
        parts.push(format!("image {} bytes", i.len()));
    }
    if let Some(f) = &clip.files {
        parts.push(format!("{} files/folders, {} bytes, offer {}", f.entries.len(), f.total(), f.offer));
    }
    parts.join(", ")
}

/// Password managers mark secrets so clipboard tools leave them alone.
/// The clipboard must be open.
unsafe fn is_private() -> bool {
    let format = |name: &str| RegisterClipboardFormatW(wide(name).as_ptr());
    if IsClipboardFormatAvailable(format("ExcludeClipboardContentFromMonitorProcessing")) != 0
        || IsClipboardFormatAvailable(format("Clipboard Viewer Ignore")) != 0
    {
        return true;
    }
    // These hold a DWORD; 0 means "keep this out of clipboard history and the cloud".
    ["CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"].iter().any(|name| {
        read_bytes(format(name), 16)
            .is_some_and(|b| b.len() >= 4 && u32::from_le_bytes([b[0], b[1], b[2], b[3]]) == 0)
    })
}

/// OpenClipboard fails while another app has it open; try for a moment.
unsafe fn open(hwnd: HWND) -> bool {
    for _ in 0..10 {
        if OpenClipboard(hwnd) != 0 {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    false
}

unsafe fn read_text() -> Option<String> {
    let bytes = read_bytes(CF_UNICODETEXT, MAX_TEXT)?;
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    let text = String::from_utf16_lossy(&units[..end]);
    (!text.is_empty()).then_some(text)
}

/// The raw bytes of one clipboard format (the clipboard must be open).
unsafe fn read_bytes(format: u32, max: usize) -> Option<Vec<u8>> {
    if IsClipboardFormatAvailable(format) == 0 {
        return None;
    }
    let handle = GetClipboardData(format);
    if handle.is_null() {
        return None;
    }
    let size = GlobalSize(handle);
    if size == 0 || size > max {
        return None;
    }
    let ptr = GlobalLock(handle) as *const u8;
    if ptr.is_null() {
        return None;
    }
    let bytes = std::slice::from_raw_parts(ptr, size).to_vec();
    GlobalUnlock(handle);
    Some(bytes)
}

/// The paths of files and folders copied in Explorer (the clipboard must be open).
unsafe fn read_file_paths() -> Vec<PathBuf> {
    if IsClipboardFormatAvailable(CF_HDROP) == 0 {
        return Vec::new();
    }
    let drop = GetClipboardData(CF_HDROP);
    if drop.is_null() {
        return Vec::new();
    }
    let count = DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0);
    (0..count)
        .filter_map(|i| {
            let len = DragQueryFileW(drop, i, std::ptr::null_mut(), 0) as usize;
            let mut buf = vec![0u16; len + 1];
            let got = DragQueryFileW(drop, i, buf.as_mut_ptr(), buf.len() as u32) as usize;
            (got > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..got])))
        })
        .collect()
}

/// Walk the copied files and folders: the list to share, and each entry's real path.
/// Gives up (nothing is offered) past `deadline`, `MAX_ENTRIES` or a too-long name.
fn list_files(paths: &[PathBuf], deadline: std::time::Instant) -> Option<(FileList, Vec<Option<PathBuf>>)> {

    fn walk(
        path: &Path,
        rel: String,
        entries: &mut Vec<FileEntry>,
        real: &mut Vec<Option<PathBuf>>,
        deadline: std::time::Instant,
    ) -> Option<()> {
        // Paths must fit Windows' 260-character limit for pasted file names.
        if entries.len() >= MAX_ENTRIES || rel.encode_utf16().count() >= 259 || std::time::Instant::now() > deadline {
            return None;
        }
        let meta = std::fs::metadata(path).ok()?;
        if meta.is_dir() {
            entries.push(FileEntry { path: rel.clone(), size: 0, dir: true, zone: None });
            real.push(None);
            let mut children: Vec<_> = std::fs::read_dir(path).ok()?.filter_map(|e| e.ok()).collect();
            children.sort_by_key(|e| e.file_name());
            for child in children {
                // Links and junctions inside a copied folder point somewhere else (maybe
                // somewhere private): they aren't followed.
                // (Only symbolic links and junctions: OneDrive files and folders are
                // reparse points too, and are copied as usual.)
                let link = std::fs::symlink_metadata(child.path()).map(|m| m.file_type().is_symlink()).unwrap_or(true);
                if link {
                    continue;
                }
                let name = child.file_name().to_string_lossy().into_owned();
                walk(&child.path(), format!("{rel}\\{name}"), entries, real, deadline)?;
            }
        } else {
            entries.push(FileEntry { path: rel, size: meta.len(), dir: false, zone: zone_of(path) });
            real.push(Some(path.to_path_buf()));
        }
        Some(())
    }
    let (mut entries, mut real) = (Vec::new(), Vec::new());
    for p in paths {
        let name = p.file_name()?.to_string_lossy().into_owned();
        walk(p, name, &mut entries, &mut real, deadline)?;
    }
    let offer = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() as u64;
    let list = FileList { offer, entries };
    // Offer only what the other PCs will accept (the same check they run).
    list.check().ok()?;
    Some((list, real))
}

/// Replace this PC's clipboard with a copy from another PC.
unsafe fn write(hwnd: HWND, clip: &Clip, from: String) {
    if let Some(files) = &clip.files {
        // Files: a data object that fetches the data when something pastes.
        let real_files = files.total() <= REAL_FILE_LIMIT.load(SeqCst);
        let ok = crate::vfiles::put_on_clipboard(files.clone(), from, real_files);
        dlog!("files on the clipboard as {}: {}", if real_files { "real files" } else { "virtual files" }, if ok { "ok" } else { "failed" });
        if ok {
            OUR_CHANGE.store(GetClipboardSequenceNumber(), SeqCst);
        }
        return;
    }
    if !open(hwnd) {
        return;
    }
    EmptyClipboard();
    if let Some(text) = &clip.text {
        let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        put(CF_UNICODETEXT, &bytes);
    }
    if let Some(image) = clip.image.as_ref().filter(|i| dib_ok(i)) {
        put(CF_DIB, image);
    }
    put(RegisterClipboardFormatW(wide(MARKER).as_ptr()), &[1]);
    CloseClipboard();
    // Remember this change as ours so it isn't sent back.
    OUR_CHANGE.store(GetClipboardSequenceNumber(), SeqCst);
}

unsafe fn put(format: u32, bytes: &[u8]) {
    let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
    if mem.is_null() {
        return;
    }
    let ptr = GlobalLock(mem) as *mut u8;
    if ptr.is_null() {
        return;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
    GlobalUnlock(mem);
    // The clipboard owns the memory from here.
    SetClipboardData(format, mem);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(entries: &[(&str, bool)]) -> FileList {
        FileList {
            offer: 1,
            entries: entries.iter().map(|(p, dir)| FileEntry { path: p.to_string(), size: 0, dir: *dir, zone: None }).collect(),
        }
    }

    fn dib(header: u32, w: i32, h: i32, bits: u16, compression: u32, extra: usize) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(header.to_le_bytes());
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(bits.to_le_bytes());
        b.extend(compression.to_le_bytes());
        b.resize(header as usize, 0);
        let row = (w.unsigned_abs() as usize * bits as usize).div_ceil(32) * 4;
        b.resize(header as usize + row * h.unsigned_abs() as usize + extra, 0);
        b
    }

    #[test]
    fn bitmaps_are_checked() {
        assert!(dib_ok(&dib(40, 4, 4, 32, 0, 0)));
        assert!(dib_ok(&dib(40, 4, -4, 24, 0, 0)));
        assert!(dib_ok(&dib(124, 2, 2, 32, 3, 0)));
        assert!(dib_ok(&dib(40, 2, 2, 32, 3, 12)));
        assert!(!dib_ok(&dib(40, 2, 2, 32, 3, 0)), "bitfield masks missing");
        let mut short = dib(40, 4, 4, 32, 0, 0);
        short.truncate(short.len() - 1);
        assert!(!dib_ok(&short), "too few pixel bytes");
        assert!(!dib_ok(&dib(40, 0, 4, 32, 0, 0)), "zero width");
        assert!(!dib_ok(&dib(40, 100_000, 1, 32, 0, 0)), "huge width");
        assert!(!dib_ok(&dib(12, 4, 4, 32, 0, 0)), "unknown header");
        assert!(!dib_ok(&dib(40, 4, 4, 7, 0, 0)), "odd bit count");
        assert!(!dib_ok(&dib(40, 4, 4, 32, 1, 0)), "compressed");
        assert!(!dib_ok(&[0u8; 10]));
        // 8 bits per pixel needs its color table.
        assert!(!dib_ok(&dib(40, 4, 4, 8, 0, 0)));
        assert!(dib_ok(&dib(40, 4, 4, 8, 0, 256 * 4)));
    }

    #[test]
    fn plain_names_pass() {
        assert!(list(&[("a.txt", false)]).check().is_ok());
        assert!(list(&[("Photos", true), ("Photos\\2026", true), ("Photos\\2026\\beach.jpg", false)]).check().is_ok());
        assert!(list(&[("con trail.txt", false), ("COM10", false), ("über.txt", false)]).check().is_ok());
    }

    #[test]
    fn names_that_leave_the_copy_fail() {
        for bad in [
            "..", ".", "..\\a", "a\\..\\b", "C:\\x", "C:x", "\\x", "\\\\host\\share", "a/b", "../a", "/a",
            "a\\", "a\\\\b", "",
        ] {
            assert!(check_relative_path(bad).is_err(), "{bad:?} should fail");
        }
    }

    #[test]
    fn names_windows_treats_specially_fail() {
        for bad in ["CON", "con.txt", "NUL.tar.gz", "COM1", "lpt9.doc", "COM¹", "CONOUT$", "a.", "a ", "a:b", "a*b", "a\u{1}b"] {
            assert!(check_relative_path(bad).is_err(), "{bad:?} should fail");
        }
        assert!(check_relative_path(&"x".repeat(256)).is_err());
    }

    #[test]
    fn list_structure_is_checked() {
        // A file inside a folder that wasn't listed first.
        assert!(list(&[("a\\b.txt", false)]).check().is_err());
        assert!(list(&[("a\\b.txt", false), ("a", true)]).check().is_err());
        // A file can't be a folder for what follows.
        assert!(list(&[("a", false), ("a\\b.txt", false)]).check().is_err());
        // The same name twice, in any case.
        assert!(list(&[("a.txt", false), ("A.TXT", false)]).check().is_err());
        assert!(list(&[]).check().is_err());
        let mut sized = list(&[("a", true)]);
        sized.entries[0].size = 5;
        assert!(sized.check().is_err());
    }

    #[test]
    fn top_level_uses_both_separators() {
        let e = |p: &str| FileEntry { path: p.into(), size: 0, dir: false, zone: None };
        assert!(FileList::is_top_level(&e("a.txt")));
        assert!(!FileList::is_top_level(&e("a\\b")));
        assert!(!FileList::is_top_level(&e("a/b")));
    }

    #[test]
    fn total_does_not_overflow() {
        let mut l = list(&[("a", false), ("b", false)]);
        l.entries[0].size = u64::MAX;
        l.entries[1].size = 10;
        assert_eq!(l.total(), u64::MAX);
    }
}
