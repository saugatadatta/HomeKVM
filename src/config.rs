use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Settings saved to %APPDATA%\HomeKVM\config.toml.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Config {
    /// Name other PCs see.
    pub device_name: String,
    /// Share this PC's keyboard and mouse with others.
    /// `None` follows the suggestion from the attached devices.
    pub share_input: Option<bool>,
    pub clipboard_text: bool,
    pub clipboard_images: bool,
    pub send_files: bool,
    /// Copies up to this total size paste as real files (every app); bigger ones as
    /// virtual files that stream straight into a folder. 10 to 200 MB.
    pub real_file_limit_mb: u32,
    pub start_at_login: bool,
    /// Wait briefly at the screen edge before switching PCs.
    pub edge_delay: bool,
    pub layout: Layout,
}

/// Where paired PCs sit around this one, as paired-PC IDs: a row to the left and
/// right (each list starts with the PC next to this one and goes outward). Older
/// settings files may still name a PC above or below; those are read as not placed.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Layout {
    pub left: Vec<String>,
    pub right: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
    NotPlaced,
}

impl Side {
    pub const ALL: [Side; 3] = [Side::Left, Side::Right, Side::NotPlaced];

    /// In the dropdown list.
    pub fn label(self) -> &'static str {
        match self {
            Side::Left => "Left side",
            Side::Right => "Right side",
            Side::NotPlaced => "Not placed",
        }
    }

    /// On the closed dropdown (short, so every dropdown has the same width).
    pub fn short(self) -> &'static str {
        match self {
            Side::Left => "Left",
            Side::Right => "Right",
            Side::NotPlaced => "Not placed",
        }
    }
}

impl Layout {
    pub fn side_of(&self, id: &str) -> Side {
        if self.left.iter().any(|x| x == id) {
            Side::Left
        } else if self.right.iter().any(|x| x == id) {
            Side::Right
        } else {
            Side::NotPlaced
        }
    }

    /// Move a PC to a side's outer end, or take it out.
    pub fn place(&mut self, id: &str, side: Side) {
        self.left.retain(|x| x != id);
        self.right.retain(|x| x != id);
        match side {
            Side::Left => self.left.push(id.to_string()),
            Side::Right => self.right.push(id.to_string()),
            Side::NotPlaced => {}
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        let pc = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "This PC".into());
        Self {
            device_name: match crate::profile::name() {
                Some(p) => format!("{pc} ({p})"),
                None => pc,
            },
            share_input: None,
            clipboard_text: true,
            clipboard_images: true,
            send_files: true,
            real_file_limit_mb: 50,
            // Off until the user turns it on (see load()).
            start_at_login: false,
            edge_delay: false,
            layout: Layout::default(),
        }
    }
}

fn path() -> Option<PathBuf> {
    Some(crate::profile::data_dir()?.join("config.toml"))
}

/// config.toml was there but couldn't be read this time (a copy was kept as
/// config.toml.bad, and the settings started from the defaults).
static DAMAGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn was_damaged() -> bool {
    DAMAGED.load(std::sync::atomic::Ordering::SeqCst)
}

pub fn load() -> Config {
    let saved: Option<Config> = match path().map(|p| crate::files::read_toml(&p)) {
        Some(crate::files::Loaded::Read(cfg)) => Some(cfg),
        Some(crate::files::Loaded::Damaged) => {
            DAMAGED.store(true, std::sync::atomic::Ordering::SeqCst);
            None
        }
        _ => None,
    };
    let mut cfg = match saved {
        Some(cfg) => cfg,
        None => Config {
            // Nothing saved yet: start at sign-in stays off for a new install, so the first
            // start never writes to the Run key. A PC that an older version (where it was
            // on by default) already registered keeps starting at sign-in.
            start_at_login: crate::autostart::is_registered(),
            ..Config::default()
        },
    };
    cfg.real_file_limit_mb = (cfg.real_file_limit_mb / 10 * 10).clamp(10, 200);
    cfg
}

pub fn save(cfg: &Config) -> Result<(), String> {
    let p = path().ok_or("APPDATA is not set")?;
    let text = toml::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    crate::files::write_atomic(&p, text.as_bytes())
}
