//! Messages between two HomeKVM PCs on the control stream: a 4-byte length and
//! then JSON. Small and easy to read while the protocol grows.

use crate::clipboard::{Clip, FileList, MAX_IMAGE, MAX_TEXT};
use serde::{Deserialize, Serialize};

const MAX_MESSAGE: usize = 64 * 1024;

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Msg {
    /// Sent first by both sides, and again when the name or sharing changes.
    /// `paired` says whether the sender trusts the receiver; `shares` whether the sender
    /// shares its keyboard and mouse (can act as the "server").
    Hello {
        name: String,
        paired: bool,
        #[serde(default)]
        shares: bool,
        /// Protocol version: 2 since HomeKVM 0.11 (pairing with commit and reveal).
        /// Older versions don't send it.
        #[serde(default = "version_one")]
        v: u32,
    },
    /// How versions before 0.11 asked to pair. Answered with PairReject: both PCs need
    /// 0.11 or later to pair.
    PairRequest,
    /// Pairing, step 1, from the PC whose user clicked Pair: the hash of a random value
    /// (hex). The other PC's user has to click Pair too before anything else happens.
    PairStart { commit: String },
    /// Step 2, from the other PC once its user clicked Pair: its own random value (hex).
    PairNonce { nonce: String },
    /// Step 3, from the first PC: the random value it committed to. Both PCs now show
    /// the code.
    PairReveal { nonce: String },
    /// The sender's user confirmed the codes match.
    PairAccept,
    /// The sender turned the pairing down: its user cancelled or it timed out (0), it's
    /// busy pairing with another PC (1), it still has the receiver as paired (2), or it
    /// isn't taking requests right now (3). Sent without `reason` to versions before 0.11.
    PairReject {
        #[serde(default, skip_serializing_if = "is_zero")]
        reason: u8,
    },
    /// The sender no longer trusts the receiver.
    Unpair,

    // ---- Keyboard and mouse sharing (only between paired PCs) ----
    /// Controller -> target: input now goes to you; show the cursor at `edge`, `y` (0..1)
    /// down it.
    Enter { edge: Edge, y: f32 },
    /// Controller -> target: input goes elsewhere now; release any held keys and buttons.
    Leave,
    /// Mouse movement in the controller's pixels.
    Move { dx: i32, dy: i32 },
    /// 1 left, 2 right, 3 middle, 4 and 5 the side buttons.
    Button { b: u8, down: bool },
    /// Wheel turn (120 per notch); `h` for horizontal.
    Wheel { d: i32, h: bool },
    /// A key by scan code (layout-independent), with the virtual key as a fallback.
    Key { vk: u16, sc: u16, ext: bool, down: bool },
    /// Target -> controller: the cursor was pushed past my left (-1) or right (+1) edge.
    /// `y` is the position down that edge (0..1). Versions 0.10.0 to 0.10.5 also reported
    /// the top and bottom edges with `vertical`; those lead nowhere and are ignored.
    Overflow {
        dir: i8,
        y: f32,
        #[serde(default, skip_serializing)]
        vertical: bool,
    },
    /// Target -> controller: someone is using my own keyboard or mouse; stop sending.
    TakeOver,
    /// Target -> controller (0.12 on): `keys` keys went into a window that runs as
    /// administrator during this visit, and Windows dropped them; 0 once keys are typed
    /// normally again. Older versions skip it.
    AdminWindow { keys: u32 },
}

/// This version's protocol (see `Msg::Hello`).
pub const VERSION: u32 = 2;

fn version_one() -> u32 {
    1
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

/// A side edge of a screen (the whole desktop across all monitors). PCs sit to the left
/// and right only.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    Left,
    Right,
}

impl Edge {
    /// The edge facing back across the gap: leaving through the right edge means
    /// arriving through the other screen's left edge.
    pub fn opposite(self) -> Edge {
        match self {
            Edge::Left => Edge::Right,
            Edge::Right => Edge::Left,
        }
    }

    /// -1 for left, +1 for right: the step along the row of PCs.
    pub fn dir(self) -> i32 {
        match self {
            Edge::Left => -1,
            Edge::Right => 1,
        }
    }
}

/// A clipboard copy travels on its own one-way stream, so a large image never holds
/// up mouse and keyboard messages: a 4-byte length, this header as JSON, then the
/// text (UTF-8) and image (Windows DIB) bytes.
#[derive(Serialize, Deserialize, Debug)]
struct ClipHeader {
    text: u64,
    image: u64,
    /// Copied files: just the list; the data moves only when another PC pastes.
    #[serde(default)]
    files: Option<FileList>,
}

/// A file list with many entries makes a large header.
const MAX_CLIP_HEADER: usize = 8 * 1024 * 1024;

pub async fn send_clip(conn: &quinn::Connection, clip: &Clip) -> Result<(), String> {
    let text = clip.text.as_deref().unwrap_or("").as_bytes();
    let image = clip.image.as_deref().unwrap_or(&[]);
    let header =
        serde_json::to_vec(&ClipHeader { text: text.len() as u64, image: image.len() as u64, files: clip.files.clone() })
            .map_err(|e| e.to_string())?;
    let mut s = conn.open_uni().await.map_err(|e| e.to_string())?;
    s.write_all(&(header.len() as u32).to_be_bytes()).await.map_err(|e| e.to_string())?;
    s.write_all(&header).await.map_err(|e| e.to_string())?;
    s.write_all(text).await.map_err(|e| e.to_string())?;
    s.write_all(image).await.map_err(|e| e.to_string())?;
    s.finish().map_err(|e| e.to_string())?;
    // Wait until the other PC has read it all (or gives up).
    let _ = tokio::time::timeout(std::time::Duration::from_secs(60), s.stopped()).await;
    Ok(())
}

pub async fn read_clip(stream: &mut quinn::RecvStream) -> Result<Clip, String> {
    let mut len = [0u8; 4];
    stream.read_exact(&mut len).await.map_err(|e| e.to_string())?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_CLIP_HEADER {
        return Err("header too large".into());
    }
    let mut header = vec![0u8; len];
    stream.read_exact(&mut header).await.map_err(|e| e.to_string())?;
    let header: ClipHeader = serde_json::from_slice(&header).map_err(|e| e.to_string())?;
    if header.text as usize > MAX_TEXT || header.image as usize > MAX_IMAGE {
        return Err("copy too large".into());
    }
    if let Some(files) = &header.files {
        files.check().map_err(|e| format!("file list rejected: {e}"))?;
    }
    let text = read_part(stream, header.text as usize).await?;
    let image = read_part(stream, header.image as usize).await?;
    Ok(Clip {
        text: (!text.is_empty()).then(|| String::from_utf8_lossy(&text).into_owned()),
        image: (!image.is_empty()).then_some(image),
        files: header.files,
    })
}

/// `len` bytes, kept as they arrive: memory grows with the data actually sent, not with
/// the size announced.
async fn read_part(stream: &mut quinn::RecvStream, len: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(len.min(1024 * 1024));
    let mut buf = vec![0u8; 64 * 1024];
    while out.len() < len {
        let want = (len - out.len()).min(buf.len());
        match stream.read(&mut buf[..want]).await.map_err(|e| e.to_string())? {
            Some(n) => out.extend_from_slice(&buf[..n]),
            None => return Err("the copy ended early".into()),
        }
    }
    Ok(out)
}

/// A paste asking for one file of a copy: sent on a new two-way stream. The answer is
/// the file size as 8 bytes (u64::MAX if it's no longer on offer), then the data.
#[derive(Serialize, Deserialize, Debug)]
pub struct FetchRequest {
    pub offer: u64,
    pub index: u32,
}

pub const NOT_OFFERED: u64 = u64::MAX;

pub async fn write_fetch(stream: &mut quinn::SendStream, req: &FetchRequest) -> Result<(), String> {
    let body = serde_json::to_vec(req).map_err(|e| e.to_string())?;
    stream.write_all(&(body.len() as u32).to_be_bytes()).await.map_err(|e| e.to_string())?;
    stream.write_all(&body).await.map_err(|e| e.to_string())
}

pub async fn read_fetch(stream: &mut quinn::RecvStream) -> Result<FetchRequest, String> {
    let mut len = [0u8; 4];
    stream.read_exact(&mut len).await.map_err(|e| e.to_string())?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_MESSAGE {
        return Err("request too large".into());
    }
    let mut body = vec![0u8; len];
    stream.read_exact(&mut body).await.map_err(|e| e.to_string())?;
    serde_json::from_slice(&body).map_err(|e| e.to_string())
}

pub async fn write(stream: &mut quinn::SendStream, msg: &Msg) -> Result<(), String> {
    let body = serde_json::to_vec(msg).map_err(|e| e.to_string())?;
    stream.write_all(&(body.len() as u32).to_be_bytes()).await.map_err(|e| e.to_string())?;
    stream.write_all(&body).await.map_err(|e| e.to_string())
}

/// The next message. `Ok(None)` is a message this version doesn't know (say, from a
/// newer version): it's skipped instead of ending the link.
pub async fn read(stream: &mut quinn::RecvStream) -> Result<Option<Msg>, String> {
    let mut len = [0u8; 4];
    stream.read_exact(&mut len).await.map_err(|e| e.to_string())?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_MESSAGE {
        return Err("message too large".into());
    }
    let mut body = vec![0u8; len];
    stream.read_exact(&mut body).await.map_err(|e| e.to_string())?;
    Ok(serde_json::from_slice(&body).ok())
}

#[cfg(test)]
mod tests {
    use super::Msg;

    /// What versions before 0.11 send and expect must still work.
    #[test]
    fn older_versions_understand_each_other() {
        let reject = serde_json::to_string(&Msg::PairReject { reason: 0 }).unwrap();
        assert_eq!(reject, r#"{"t":"pair_reject"}"#);
        assert!(matches!(serde_json::from_str::<Msg>(r#"{"t":"pair_reject"}"#), Ok(Msg::PairReject { reason: 0 })));
        let hello = r#"{"t":"hello","name":"Old PC","paired":true,"shares":false}"#;
        assert!(matches!(serde_json::from_str::<Msg>(hello), Ok(Msg::Hello { v: 1, .. })));
        let overflow = r#"{"t":"overflow","dir":1,"y":0.5,"vertical":true}"#;
        assert!(matches!(serde_json::from_str::<Msg>(overflow), Ok(Msg::Overflow { vertical: true, .. })));
        let sent = serde_json::to_string(&Msg::Overflow { dir: 1, y: 0.5, vertical: false }).unwrap();
        assert!(!sent.contains("vertical"));
        let admin = serde_json::to_string(&Msg::AdminWindow { keys: 3 }).unwrap();
        assert_eq!(admin, r#"{"t":"admin_window","keys":3}"#);
        // A message this version doesn't know is skipped, not an error for the link.
        assert!(serde_json::from_str::<Msg>(r#"{"t":"something_new"}"#).is_err());
    }
}
