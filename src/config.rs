//! Config file (~/.config/twofold/config.toml), well-known paths, and the status file the
//! daemon writes for the UI.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Unison ignore patterns applied to every pair: macOS bookkeeping that is per-volume and
/// changes on its own.
pub const DEFAULT_IGNORES: &[&str] = &[
    "Name .DS_Store",
    "Name ._*",
    "Path .Spotlight-V100",
    "Path .fseventsd",
    "Path .Trashes",
    "Path .TemporaryItems",
    "Path .DocumentRevisions-V100",
    "Path .com.apple.timemachine.donotpresent",
];

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Config {
    /// Show a notification when a sync starts and finishes.
    pub notify: bool,
    /// Wait this many seconds after the last file change before syncing.
    pub debounce_secs: u64,
    /// Show the status icon in the menu bar while background sync is on.
    pub menu_bar: bool,
    #[serde(rename = "pair")]
    pub pairs: Vec<Pair>,
}

impl Default for Config {
    fn default() -> Self {
        Config { notify: true, debounce_secs: 30, menu_bar: true, pairs: vec![] }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Pair {
    pub name: String,
    pub a: String,
    pub b: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Extra Unison ignore patterns, e.g. "Name *.tmp" or "Path Library/Caches".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ignore: Vec<String>,
}

fn yes() -> bool {
    true
}

impl Pair {
    pub fn new() -> Self {
        Pair { name: String::new(), a: String::new(), b: String::new(), enabled: true, ignore: vec![] }
    }
}

const HEADER: &str = "# Twofold: two-way folder mirroring. Edit here or in the Twofold app.\n\
# Each [[pair]] keeps folders `a` and `b` identical whenever both are present.\n\
# `ignore` takes extra Unison patterns, e.g. ignore = [\"Name *.tmp\", \"Path Library/Caches\"]\n\n";

impl Config {
    pub fn load() -> Result<Config, String> {
        Self::load_from(&config_path())
    }

    pub fn load_from(path: &Path) -> Result<Config, String> {
        match std::fs::read_to_string(path) {
            Ok(s) => toml::from_str(&s).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        self.validate()?;
        let body = toml::to_string(self).map_err(|e| e.to_string())?;
        write_atomic(&config_path(), &format!("{HEADER}{body}")).map_err(|e| e.to_string())
    }

    pub fn validate(&self) -> Result<(), String> {
        let mut names = std::collections::HashSet::new();
        for p in &self.pairs {
            let label = if p.name.trim().is_empty() { "A pair" } else { p.name.as_str() };
            if p.name.trim().is_empty() {
                return Err("Every pair needs a name.".into());
            }
            if !names.insert(p.name.trim().to_lowercase()) {
                return Err(format!("Two pairs are named \"{}\".", p.name));
            }
            for (side, path) in [("A", &p.a), ("B", &p.b)] {
                if !Path::new(path).is_absolute() {
                    return Err(format!("{label}: folder {side} must be a full path (pick it with Choose…)."));
                }
            }
            let (a, b) = (Path::new(p.a.trim_end_matches('/')), Path::new(p.b.trim_end_matches('/')));
            if a.starts_with(b) || b.starts_with(a) {
                return Err(format!("{label}: one folder can't be the same as, or inside, the other."));
            }
        }
        Ok(())
    }
}

/// Live state of each pair, written by the daemon and read by the UI and `twofold status`.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct Status {
    pub pairs: BTreeMap<String, PairStatus>,
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct PairStatus {
    /// waiting | syncing | ok | conflict | error
    pub state: String,
    pub message: String,
    pub at: String,
    /// While copying: how far along, 0-100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
    /// While syncing: what it's doing right now, e.g. "Copying Movies/a.mov".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

impl Status {
    pub fn load() -> Status {
        std::fs::read_to_string(status_path()).ok().and_then(|s| toml::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(s) = toml::to_string(self) {
            let _ = write_atomic(&status_path(), &s);
        }
    }
}

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("HOME is not set"))
}
pub fn config_path() -> PathBuf {
    home().join(".config/twofold/config.toml")
}
pub fn support_dir() -> PathBuf {
    home().join("Library/Application Support/Twofold")
}
pub fn log_dir() -> PathBuf {
    home().join("Library/Logs/Twofold")
}
pub fn log_path(pair: &str) -> PathBuf {
    let slug: String =
        pair.trim().chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    log_dir().join(format!("{slug}.log"))
}
pub fn status_path() -> PathBuf {
    support_dir().join("status.toml")
}
/// Touched by the UI or `twofold sync` to ask the daemon for an immediate sync.
pub fn trigger_path() -> PathBuf {
    support_dir().join("sync-now")
}

pub fn write_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, contents)?;
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(name: &str, a: &str, b: &str) -> Pair {
        Pair { name: name.into(), a: a.into(), b: b.into(), enabled: true, ignore: vec![] }
    }

    #[test]
    fn validation() {
        let ok = |pairs: Vec<Pair>| Config { pairs, ..Config::default() }.validate();
        assert!(ok(vec![pair("bk", "/Volumes/BK", "/Volumes/BK1 - manual")]).is_ok());
        assert!(ok(vec![pair("", "/a", "/b")]).is_err());
        assert!(ok(vec![pair("x", "/a", "/b"), pair("X", "/c", "/d")]).is_err());
        assert!(ok(vec![pair("x", "relative", "/b")]).is_err());
        assert!(ok(vec![pair("x", "/a", "/a/")]).is_err());
        assert!(ok(vec![pair("x", "/a", "/a/sub")]).is_err());
        assert!(ok(vec![pair("x", "/a/sub", "/a")]).is_err());
        assert!(ok(vec![pair("x", "/ab", "/a")]).is_ok()); // a prefix string, not a parent folder
    }

    #[test]
    fn toml_round_trip_and_defaults() {
        let c = Config { pairs: vec![pair("bk", "/Volumes/BK", "/Volumes/BK1 - manual")], ..Config::default() };
        let back: Config = toml::from_str(&toml::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
        let minimal: Config = toml::from_str("[[pair]]\nname='x'\na='/a'\nb='/b'\n").unwrap();
        assert!(minimal.notify && minimal.menu_bar && minimal.debounce_secs == 30 && minimal.pairs[0].enabled);
    }

    #[test]
    fn log_names_are_safe() {
        assert!(log_path("BK / Photos").ends_with("bk---photos.log"));
    }
}
