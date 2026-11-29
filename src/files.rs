//! Saving and reading HomeKVM's own files (settings, paired PCs, identity) safely.

use serde::de::DeserializeOwned;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Write `bytes` to `path` so that a crash or power cut leaves either the old file or
/// the new one, never half of one: a temp file, flushed to disk, then renamed over.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = with_suffix(path, ".tmp");
    let mut file = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    drop(file);
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// What reading one of HomeKVM's files found.
pub enum Loaded<T> {
    /// No file yet.
    Missing,
    Read(T),
    /// The file is there but its contents make no sense. `kept` is where a copy was
    /// saved (if that worked), so nothing is lost when the file is written again.
    Damaged { kept: Option<PathBuf> },
    /// The file is there but couldn't be opened (another program holds it, say). It
    /// mustn't be written this time, or its contents would be lost.
    Unreadable,
}

pub fn read_toml<T: DeserializeOwned>(path: &Path) -> Loaded<T> {
    // A backup or antivirus program may hold the file for a moment: try a few times.
    let mut text = None;
    for _ in 0..10 {
        match std::fs::read_to_string(path) {
            Ok(t) => {
                text = Some(t);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Loaded::Missing,
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => break,
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
    let Some(text) = text else {
        // Not text at all is damage; still not readable after a while is "unreadable".
        return match std::fs::read(path) {
            Ok(_) => Loaded::Damaged { kept: keep_bad(path) },
            Err(_) => Loaded::Unreadable,
        };
    };
    match toml::from_str(&text) {
        Ok(value) => Loaded::Read(value),
        Err(_) => Loaded::Damaged { kept: keep_bad(path) },
    }
}

/// Copy a damaged file to `<name>.bad` (or `<name>.<time>.bad` if that exists already,
/// so an earlier copy is never replaced). Returns where it went.
fn keep_bad(path: &Path) -> Option<PathBuf> {
    let mut copy = with_suffix(path, ".bad");
    if copy.exists() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        copy = with_suffix(path, &format!(".{stamp}.bad"));
    }
    std::fs::copy(path, &copy).ok().map(|_| copy)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}
