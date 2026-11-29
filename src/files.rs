//! Saving and reading HomeKVM's own files (settings, paired PCs, identity) safely.

use serde::de::DeserializeOwned;
use std::io::Write;
use std::path::{Path, PathBuf};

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
    /// There is a file, but it can't be read or understood. A copy was kept as
    /// `<name>.bad` so nothing is lost when the file is written again.
    Damaged,
}

pub fn read_toml<T: DeserializeOwned>(path: &Path) -> Loaded<T> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Loaded::Missing,
        Err(_) => return keep_bad(path),
    };
    match toml::from_str(&text) {
        Ok(value) => Loaded::Read(value),
        Err(_) => keep_bad(path),
    }
}

fn keep_bad<T>(path: &Path) -> Loaded<T> {
    let _ = std::fs::copy(path, with_suffix(path, ".bad"));
    Loaded::Damaged
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}
