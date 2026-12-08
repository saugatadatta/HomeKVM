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
    /// Show a notice when keys or clicks go to a window that runs as administrator
    /// (off after "Don't show this again").
    pub admin_notice: bool,
    pub layout: Layout,
}

/// Where paired PCs sit around this one, as paired-PC IDs: a row to the left and right
/// and a column above and below (each list starts with the PC next to this one and goes
/// outward). Versions 0.11 and 0.12 read only left and right, and drop above and below
/// when they save.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Layout {
    pub left: Vec<String>,
    pub right: Vec<String>,
    pub above: Vec<String>,
    pub below: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
    Above,
    Below,
    NotPlaced,
}

impl Side {
    pub const ALL: [Side; 5] = [Side::Left, Side::Right, Side::Above, Side::Below, Side::NotPlaced];

    /// In the dropdown list.
    pub fn label(self) -> &'static str {
        match self {
            Side::Left => "Left side",
            Side::Right => "Right side",
            Side::Above => "Above",
            Side::Below => "Below",
            Side::NotPlaced => "Not placed",
        }
    }

    /// On the closed dropdown (short, so every dropdown has the same width).
    pub fn short(self) -> &'static str {
        match self {
            Side::Left => "Left",
            Side::Right => "Right",
            Side::Above => "Above",
            Side::Below => "Below",
            Side::NotPlaced => "Not placed",
        }
    }

    /// Above or below: a place only PCs on 0.13 or later can take.
    pub fn vertical(self) -> bool {
        matches!(self, Side::Above | Side::Below)
    }
}

impl Layout {
    pub fn side_of(&self, id: &str) -> Side {
        let has = |list: &Vec<String>| list.iter().any(|x| x == id);
        if has(&self.left) {
            Side::Left
        } else if has(&self.right) {
            Side::Right
        } else if has(&self.above) {
            Side::Above
        } else if has(&self.below) {
            Side::Below
        } else {
            Side::NotPlaced
        }
    }

    /// Move a PC to a side's outer end, or take it out.
    pub fn place(&mut self, id: &str, side: Side) {
        for list in [&mut self.left, &mut self.right, &mut self.above, &mut self.below] {
            list.retain(|x| x != id);
        }
        match side {
            Side::Left => self.left.push(id.to_string()),
            Side::Right => self.right.push(id.to_string()),
            Side::Above => self.above.push(id.to_string()),
            Side::Below => self.below.push(id.to_string()),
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
            admin_notice: true,
            layout: Layout::default(),
        }
    }
}

fn path() -> Option<PathBuf> {
    Some(crate::profile::data_dir()?.join("config.toml"))
}

/// What went wrong reading config.toml at start, to tell the user.
static PROBLEM: std::sync::OnceLock<String> = std::sync::OnceLock::new();
/// config.toml couldn't be opened at start: it isn't written over this time.
static READ_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// There was no config.toml at start: HomeKVM runs for the first time on this PC.
static FIRST_RUN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn load_problem() -> Option<String> {
    PROBLEM.get().cloned()
}

/// True when `load` found no settings file: the very first start on this PC (or for this
/// Windows account). A damaged or unreadable file doesn't count.
pub fn first_run() -> bool {
    FIRST_RUN.load(std::sync::atomic::Ordering::SeqCst)
}

pub fn load() -> Config {
    use crate::files::Loaded;
    let saved: Option<Config> = match path().map(|p| crate::files::read_toml(&p)) {
        Some(Loaded::Read(cfg)) => Some(cfg),
        Some(Loaded::Missing) => {
            FIRST_RUN.store(true, std::sync::atomic::Ordering::SeqCst);
            None
        }
        Some(Loaded::Damaged { kept }) => {
            let copy = kept.map(|k| format!(" (a copy is in {})", k.display())).unwrap_or_default();
            let _ = PROBLEM.set(format!("The settings couldn't be read, so they started over{copy}."));
            None
        }
        Some(Loaded::Unreadable) => {
            READ_ONLY.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = PROBLEM.set(
                "The settings couldn't be opened (another program may be using them). Restart HomeKVM; changes made now aren't saved.".into(),
            );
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
    if READ_ONLY.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("the settings file couldn't be opened at start, so it isn't written over".into());
    }
    let p = path().ok_or("APPDATA is not set")?;
    let text = toml::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    crate::files::write_atomic(&p, text.as_bytes())
}

/// "Don't show this again" on the administrator-window notice, saved straight away (the
/// notice has its own thread, and the window may be hidden). Only an existing, readable
/// settings file is changed; the window saves it too the next time it looks.
pub fn turn_off_admin_notice() {
    let Some(p) = path() else { return };
    if let crate::files::Loaded::Read(mut cfg) = crate::files::read_toml::<Config>(&p) {
        if cfg.admin_notice {
            cfg.admin_notice = false;
            let _ = save(&cfg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Config, Layout, Side};

    /// A PC sits in one place only; moving it takes it out of the old one.
    #[test]
    fn a_pc_sits_in_one_place() {
        let mut layout = Layout::default();
        layout.place("a", Side::Above);
        layout.place("b", Side::Above);
        layout.place("a", Side::Left);
        assert_eq!((layout.side_of("a"), layout.side_of("b")), (Side::Left, Side::Above));
        assert_eq!(layout.above, vec!["b".to_string()]);
        layout.place("b", Side::NotPlaced);
        assert!(layout.above.is_empty() && layout.side_of("b") == Side::NotPlaced);
    }

    /// Settings files written by earlier versions still load (0.10's above and below
    /// come back as placed), and what's saved now reads back the same.
    #[test]
    fn settings_files_keep_working() {
        let old = r#"
device_name = "Desk PC"
share_input = true
clipboard_text = true
clipboard_images = false
send_files = true
real_file_limit_mb = 80
start_at_login = true
edge_delay = false

[layout]
left = ["aa"]
right = ["bb", "cc"]
above = ["dd"]
"#;
        let cfg: Config = toml::from_str(old).expect("old settings");
        assert_eq!(cfg.device_name, "Desk PC");
        let layout = Layout { left: vec!["aa".into()], right: vec!["bb".into(), "cc".into()], above: vec!["dd".into()], below: Vec::new() };
        assert_eq!(cfg.layout, layout);
        assert_eq!(cfg.layout.side_of("dd"), Side::Above);
        assert!(!cfg.clipboard_images && cfg.start_at_login && cfg.real_file_limit_mb == 80);
        let saved = toml::to_string_pretty(&cfg).expect("save");
        assert_eq!(toml::from_str::<Config>(&saved).expect("read back"), cfg);
        // A file with only some settings fills in the rest.
        assert_eq!(toml::from_str::<Config>("edge_delay = true").expect("partial").real_file_limit_mb, 50);
    }
}
