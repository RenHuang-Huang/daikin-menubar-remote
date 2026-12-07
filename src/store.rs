//! Settings file and keychain access.
//!
//! Settings live in `<config dir>/app.daikin-menubar-remote/config.json`. Cloud
//! passwords never go there: they are kept in the macOS Keychain or the Windows
//! Credential Manager.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::daikin::Account;

/// Same folder and keychain service as the earlier web-based version, so its
/// settings and saved password carry over.
const APP_DIR: &str = "app.daikin-menubar-remote";
const KEYRING_SERVICE: &str = "daikin-menubar-remote";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Unit {
    /// LAN address, or `cloud:<account>` for a unit added by cloud sign-in only.
    pub host: String,
    pub name: String,
    #[serde(default)]
    pub cloud: Option<Account>,
}

impl Unit {
    pub fn cloud_only(&self) -> bool {
        self.host.starts_with("cloud:")
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Settings {
    #[serde(default)]
    pub units: Vec<Unit>,
    #[serde(default)]
    pub current: String,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub pinned: bool,
}

fn dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("DMR_CONFIG_DIR") {
        return Some(PathBuf::from(dir)); // for testing
    }
    dirs::config_dir().map(|d| d.join(APP_DIR))
}

pub fn load() -> Settings {
    let Some(dir) = dir() else { return Settings::default() };
    if let Some(settings) = std::fs::read_to_string(dir.join("config.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
    {
        return settings;
    }
    std::fs::read_to_string(dir.join("settings.json"))
        .ok()
        .and_then(|text| migrate(&text))
        .unwrap_or_default()
}

/// The earlier version stored every value as a string:
/// `{"devices":"[...]","current":"...","lang":"zh-TW","pinned":"1"}`.
fn migrate(text: &str) -> Option<Settings> {
    let old: HashMap<String, String> = serde_json::from_str(text).ok()?;
    let units = old
        .get("devices")
        .and_then(|d| serde_json::from_str(d).ok())
        .unwrap_or_default();
    Some(Settings {
        units,
        current: old.get("current").cloned().unwrap_or_default(),
        lang: old.get("lang").cloned(),
        pinned: old.get("pinned").map(String::as_str) == Some("1"),
    })
}

pub fn save(settings: &Settings) {
    let Some(dir) = dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(text) = serde_json::to_string_pretty(settings) {
        let _ = std::fs::write(dir.join("config.json"), text);
    }
}

/// In-memory copy of keychain entries, so the keychain is asked once per run.
static CACHE: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

fn entry(id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYRING_SERVICE, id).map_err(|e| format!("keyring:{e}"))
}

pub fn password(id: &str) -> Option<String> {
    if let Some(pw) = CACHE.lock().unwrap().get_or_insert_with(HashMap::new).get(id) {
        return Some(pw.clone());
    }
    let pw = entry(id).ok()?.get_password().ok()?;
    CACHE.lock().unwrap().get_or_insert_with(HashMap::new).insert(id.into(), pw.clone());
    Some(pw)
}

pub fn set_password(id: &str, pw: &str) -> Result<(), String> {
    entry(id)?.set_password(pw).map_err(|e| format!("keyring:{e}"))?;
    CACHE.lock().unwrap().get_or_insert_with(HashMap::new).insert(id.into(), pw.into());
    Ok(())
}

pub fn forget_password(id: &str) {
    CACHE.lock().unwrap().get_or_insert_with(HashMap::new).remove(id);
    if let Ok(entry) = entry(id) {
        let _ = entry.delete_credential();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_the_earlier_settings_format() {
        let old = r#"{"devices":"[{\"host\":\"192.168.1.50\",\"name\":\"Living room\",\"cloud\":{\"id\":\"acct\",\"port\":\"30050\"}}]","current":"192.168.1.50","lang":"zh-TW","pinned":"1"}"#;
        let s = migrate(old).unwrap();
        assert_eq!(s.units.len(), 1);
        assert_eq!(s.units[0].cloud.as_ref().unwrap().id, "acct");
        assert_eq!(s.current, "192.168.1.50");
        assert_eq!(s.lang.as_deref(), Some("zh-TW"));
        assert!(s.pinned);
    }

    #[test]
    fn saves_and_loads() {
        let dir = std::env::temp_dir().join(format!("dmr-test-{}", std::process::id()));
        std::env::set_var("DMR_CONFIG_DIR", &dir);
        let s = Settings {
            units: vec![Unit { host: "cloud:acct".into(), name: "x".into(), cloud: None }],
            current: "cloud:acct".into(),
            lang: None,
            pinned: false,
        };
        save(&s);
        assert_eq!(load(), s);
        assert!(load().units[0].cloud_only());
        let _ = std::fs::remove_dir_all(dir);
    }
}
