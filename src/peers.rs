//! The PCs this PC trusts, saved to peers.toml next to the settings.

use crate::files::{self, Loaded};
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
    /// PCs the user forgot here. Only these are told "this PC doesn't trust you" when
    /// they still say they trust this PC, so a lost or damaged peers.toml never makes
    /// the other PCs forget this one.
    #[serde(default)]
    forgotten: Vec<String>,
}

/// What `load` found.
#[derive(Default)]
pub struct List {
    pub paired: Vec<Paired>,
    pub forgotten: Vec<String>,
    /// Something went wrong reading peers.toml: what to tell the user.
    pub problem: Option<String>,
    /// peers.toml couldn't be opened: it mustn't be written over this time.
    pub read_only: bool,
}

/// At most this many forgotten PCs are remembered.
const MAX_FORGOTTEN: usize = 64;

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

pub fn load() -> List {
    let Some(p) = path() else { return List::default() };
    match files::read_toml::<File>(&p) {
        Loaded::Missing => List::default(),
        Loaded::Damaged { kept } => List {
            problem: Some(format!(
                "The list of paired PCs couldn't be read, so this PC starts with none{}. \
                 The other PCs still trust this one: pair again, or put the copy back.",
                kept.map(|k| format!(" (a copy is in {})", k.display())).unwrap_or_default()
            )),
            ..List::default()
        },
        Loaded::Unreadable => List {
            problem: Some(
                "The list of paired PCs couldn't be opened (another program may be using it). \
                 Restart HomeKVM; until then nothing is changed in it."
                    .into(),
            ),
            read_only: true,
            ..List::default()
        },
        Loaded::Read(f) => List {
            paired: f
                .peers
                .into_iter()
                .filter(|p| crate::identity::is_id(&p.id))
                .map(|p| Paired { name: clean_name(&p.name), ..p })
                .collect(),
            forgotten: f.forgotten.into_iter().filter(|id| crate::identity::is_id(id)).take(MAX_FORGOTTEN).collect(),
            problem: None,
            read_only: false,
        },
    }
}

pub fn save(peers: &[Paired], forgotten: &[String]) -> Result<(), String> {
    let p = path().ok_or("APPDATA is not set")?;
    let forgotten = forgotten.iter().rev().take(MAX_FORGOTTEN).rev().cloned().collect();
    let text = toml::to_string_pretty(&File { peers: peers.to_vec(), forgotten }).map_err(|e| e.to_string())?;
    files::write_atomic(&p, text.as_bytes())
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

    /// peers.toml from 0.10.x (no `forgotten` list) and from now both load.
    #[test]
    fn paired_files_keep_working() {
        let id = "ab".repeat(32);
        let old = format!("[[peers]]
id = \"{id}\"
name = \"Office PC\"
");
        let f: super::File = toml::from_str(&old).expect("0.10 file");
        assert_eq!(f.peers.len(), 1);
        assert!(f.forgotten.is_empty());
        let now = toml::to_string_pretty(&super::File { peers: f.peers.clone(), forgotten: vec![id.clone()] }).expect("save");
        let back: super::File = toml::from_str(&now).expect("read back");
        assert_eq!(back.peers[0].name, "Office PC");
        assert_eq!(back.forgotten, vec![id]);
    }
}
