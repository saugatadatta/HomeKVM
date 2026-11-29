//! The PCs this PC trusts, saved to peers.toml next to the settings.

use crate::profile;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Paired {
    pub id: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Default)]
struct File {
    #[serde(default)]
    peers: Vec<Paired>,
}

fn path() -> Option<std::path::PathBuf> {
    Some(profile::data_dir()?.join("peers.toml"))
}

/// Names from other PCs are shown in the window and the tray: at most this many characters.
pub const MAX_NAME: usize = 64;

/// A PC name as another PC (or the network) sent it, made safe to show: no control or
/// direction-changing characters, spaces collapsed, at most `MAX_NAME` characters.
pub fn clean_name(name: &str) -> String {
    let invisible = |c: char| {
        c.is_control()
            || matches!(c, '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}')
    };
    let kept: String = name.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|&c| !invisible(c)).collect();
    kept.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ").chars().take(MAX_NAME).collect()
}

pub fn load() -> Vec<Paired> {
    path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| toml::from_str::<File>(&s).ok())
        .map(|f| f.peers)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| crate::identity::is_id(&p.id))
        .map(|p| Paired { name: clean_name(&p.name), ..p })
        .collect()
}

pub fn save(peers: &[Paired]) -> Result<(), String> {
    let p = path().ok_or("APPDATA is not set")?;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = toml::to_string_pretty(&File { peers: peers.to_vec() }).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("toml.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::{clean_name, MAX_NAME};

    #[test]
    fn names_are_made_safe() {
        assert_eq!(clean_name("Office PC"), "Office PC");
        assert_eq!(clean_name("  Desk \t\n PC  "), "Desk PC");
        assert_eq!(clean_name("evil\u{202E}txt.exe"), "eviltxt.exe");
        assert_eq!(clean_name("a\u{0}b\u{7}c\u{200B}d"), "abcd");
        assert_eq!(clean_name(&"x".repeat(60_000)).chars().count(), MAX_NAME);
        assert_eq!(clean_name("Büro-PC 😀"), "Büro-PC 😀");
    }
}
