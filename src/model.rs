use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum AuthMethod {
    Password,
    Key,
    Agent,
    KeyboardInteractive,
}

impl Default for AuthMethod {
    fn default() -> Self {
        Self::Password
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub folder: String,
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    pub username: String,
    #[serde(default)]
    pub auth: AuthMethod,
    #[serde(default)]
    pub key_path: String,
    #[serde(default)]
    pub save_password: bool,
    #[serde(default)]
    pub startup_command: String,
}

fn default_port() -> u16 {
    22
}

impl SessionConfig {
    pub fn new() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: String::new(),
            folder: String::new(),
            host: String::new(),
            port: 22,
            username: String::new(),
            auth: AuthMethod::Password,
            key_path: String::new(),
            save_password: false,
            startup_command: String::new(),
        }
    }
    pub fn display_name(&self) -> &str {
        if self.name.is_empty() {
            &self.host
        } else {
            &self.name
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Macro {
    pub name: String,
    pub command: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    pub font_size: f32,
    pub scrollback: usize,
    pub show_sftp: bool,
    pub show_sidebar: bool,
    pub dark_terminal: bool,
    pub cursor_blink: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            font_size: 14.0,
            scrollback: 10_000,
            show_sftp: true,
            show_sidebar: true,
            dark_terminal: true,
            cursor_blink: true,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Store {
    #[serde(default)]
    pub sessions: Vec<SessionConfig>,
    #[serde(default)]
    pub recent: Vec<String>,
    #[serde(default)]
    pub macros: Vec<Macro>,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub known_hosts: HashMap<String, String>,
}

pub fn config_dir() -> PathBuf {
    if let Some(dirs) = directories::ProjectDirs::from("app", "MobaTerm", "MobaTerm") {
        dirs.config_dir().to_path_buf()
    } else {
        PathBuf::from(".mobaterm")
    }
}

pub fn store_path() -> PathBuf {
    config_dir().join("store.json")
}

impl Store {
    pub fn load() -> Self {
        let path = store_path();
        let mut store: Store = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if store.macros.is_empty() {
            store.macros = vec![
                Macro { name: "파일 목록".into(), command: "ls -la".into() },
                Macro { name: "디스크 용량".into(), command: "df -h".into() },
                Macro { name: "Docker".into(), command: "docker ps".into() },
            ];
        }
        store
    }

    pub fn save(&self) {
        let dir = config_dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let tmp = dir.join("store.json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, store_path());
            }
        }
    }
}

const KEYRING_SERVICE: &str = "MobaTerm";

pub fn secret_get(session_id: &str, kind: &str) -> Option<String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, &format!("{session_id}:{kind}")).ok()?;
    entry.get_password().ok()
}

pub fn secret_set(session_id: &str, kind: &str, value: &str) -> Result<(), String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, &format!("{session_id}:{kind}"))
        .map_err(|e| e.to_string())?;
    if value.is_empty() {
        let _ = entry.delete_credential();
        Ok(())
    } else {
        entry.set_password(value).map_err(|e| e.to_string())
    }
}

pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

pub fn format_mtime(secs: u32) -> String {
    use chrono::TimeZone;
    match chrono::Local.timestamp_opt(secs as i64, 0) {
        chrono::LocalResult::Single(dt) => dt.format("%Y-%m-%d %H:%M").to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_helpers() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(2048), "2.0 KB");
        assert!(format_mtime(0).starts_with("1970-01-01") || format_mtime(0).starts_with("1969-12-31"));
        assert!(format_mtime(1_700_000_000).starts_with("2023-11-"));
    }

    #[test]
    fn store_roundtrip() {
        let mut store = Store::default();
        let mut session = SessionConfig::new();
        session.name = "NAS".into();
        session.host = "192.168.0.10".into();
        session.username = "admin".into();
        store.sessions.push(session);
        let json = serde_json::to_string(&store).unwrap();
        let back: Store = serde_json::from_str(&json).unwrap();
        assert_eq!(back.sessions.len(), 1);
        assert_eq!(back.sessions[0].host, "192.168.0.10");
        assert_eq!(back.sessions[0].port, 22);
    }
}
