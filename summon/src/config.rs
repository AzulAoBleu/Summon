//! Settings model + JSON load/save/import/export. Platform independent.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::hotkey::HotKey;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A desktop program (.exe path)
    #[default]
    Exe,
    /// A Microsoft Store / packaged app (AppUserModelID)
    Store,
    /// A website or any shell URI
    Url,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WhenRunning {
    /// Bring the existing window to the front
    #[default]
    Focus,
    /// Focus it; if it is already focused, minimize it
    FocusToggle,
    /// Always start another instance
    NewWindow,
}

impl WhenRunning {
    pub fn index(self) -> usize {
        match self {
            WhenRunning::Focus => 0,
            WhenRunning::FocusToggle => 1,
            WhenRunning::NewWindow => 2,
        }
    }
    pub fn from_index(i: usize) -> Self {
        match i {
            1 => WhenRunning::FocusToggle,
            2 => WhenRunning::NewWindow,
            _ => WhenRunning::Focus,
        }
    }
}

/// Optional custom WAV file paths. `None` = fall back (app -> global -> built-in tone).
#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SoundSet {
    pub success: Option<String>,
    pub conflict: Option<String>,
    pub failure: Option<String>,
}

impl SoundSet {
    pub fn get(&self, i: usize) -> Option<&str> {
        match i {
            0 => self.success.as_deref(),
            1 => self.conflict.as_deref(),
            _ => self.failure.as_deref(),
        }
    }
    pub fn set(&mut self, i: usize, v: Option<String>) {
        match i {
            0 => self.success = v,
            1 => self.conflict = v,
            _ => self.failure = v,
        }
    }
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppEntry {
    pub id: u64,
    pub name: String,
    pub kind: Kind,
    /// exe path, AppUserModelID, or URL
    pub target: String,
    pub args: String,
    /// Process name to look for when deciding "is it already running?" (e.g. `Discord.exe`).
    /// Defaults to the file name of `target`.
    pub match_exe: Option<String>,
    pub run_as_admin: bool,
    /// Start minimized when Summon starts at login.
    pub preload: bool,
    pub hotkey: Option<HotKey>,
    pub when_running: WhenRunning,
    /// When true, this app's own sound files override the global ones.
    pub override_sounds: bool,
    pub sounds: SoundSet,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub sounds_enabled: bool,
    pub notifications_enabled: bool,
    /// Wait this long after login before preloading apps.
    pub preload_delay_ms: u64,
    pub sounds: SoundSet,
    pub apps: Vec<AppEntry>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            sounds_enabled: true,
            notifications_enabled: true,
            preload_delay_ms: 4000,
            sounds: SoundSet::default(),
            apps: Vec::new(),
        }
    }
}

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

pub fn new_id() -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    nanos.wrapping_add(ID_COUNTER.fetch_add(1, Ordering::Relaxed))
}

impl AppEntry {
    pub fn new(name: &str, kind: Kind, target: &str, args: &str) -> Self {
        AppEntry {
            id: new_id(),
            name: name.to_string(),
            kind,
            target: target.to_string(),
            args: args.to_string(),
            ..Default::default()
        }
    }
}

/// Guess what a typed-in target is.
pub fn infer_kind(target: &str) -> Kind {
    let t = target.trim().to_ascii_lowercase();
    if t.starts_with("http://")
        || t.starts_with("https://")
        || t.starts_with("mailto:")
        || t.starts_with("shell:")
    {
        return Kind::Url;
    }
    if t.contains('\\') || t.contains('/') || t.ends_with(".exe") || t.ends_with(".lnk") {
        return Kind::Exe;
    }
    if t.contains('!') {
        return Kind::Store;
    }
    Kind::Exe
}

pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Summon")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn load() -> Config {
    let path = config_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Config::default();
    };
    match serde_json::from_str::<Config>(&text) {
        Ok(c) => c,
        Err(_) => {
            // Keep the unreadable file around instead of silently overwriting it.
            let _ = std::fs::rename(&path, path.with_extension("json.bad"));
            Config::default()
        }
    }
}

pub fn save(cfg: &Config) -> std::io::Result<()> {
    write_to(cfg, &config_path())
}

pub fn write_to(cfg: &Config, path: &Path) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string_pretty(cfg).map_err(std::io::Error::other)?;
    std::fs::write(path, json)
}

pub fn read_from(path: &Path) -> Result<Config, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| format!("Not a valid Summon config: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkey::{MOD_ALT, MOD_CONTROL};

    #[test]
    fn roundtrip() {
        let mut cfg = Config::default();
        let mut a = AppEntry::new("Chrome", Kind::Exe, r"C:\Chrome\chrome.exe", "--new-window");
        a.hotkey = Some(HotKey { mods: MOD_CONTROL | MOD_ALT, vk: 0x54 });
        a.when_running = WhenRunning::FocusToggle;
        a.override_sounds = true;
        a.sounds.success = Some("x.wav".into());
        cfg.apps.push(a);

        let dir = std::env::temp_dir().join(format!("summon-test-{}", new_id()));
        let path = dir.join("c.json");
        write_to(&cfg, &path).unwrap();
        let back = read_from(&path).unwrap();
        assert_eq!(back.apps.len(), 1);
        assert_eq!(back.apps[0].hotkey, cfg.apps[0].hotkey);
        assert_eq!(back.apps[0].when_running, WhenRunning::FocusToggle);
        assert_eq!(back.apps[0].sounds.get(0), Some("x.wav"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_fields_use_defaults() {
        let cfg: Config = serde_json::from_str(r#"{"apps":[{"name":"X"}]}"#).unwrap();
        assert!(cfg.sounds_enabled);
        assert_eq!(cfg.apps[0].when_running, WhenRunning::Focus);
    }

    #[test]
    fn kinds() {
        assert_eq!(infer_kind("https://example.com"), Kind::Url);
        assert_eq!(infer_kind(r"C:\Windows\notepad.exe"), Kind::Exe);
        assert_eq!(infer_kind("notepad.exe"), Kind::Exe);
        assert_eq!(infer_kind("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"), Kind::Store);
    }

    #[test]
    fn ids_are_unique() {
        let a = new_id();
        let b = new_id();
        assert_ne!(a, b);
    }
}
