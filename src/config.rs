//! Persistance locale : sessions suivies + préférences d'affichage.

use std::fs;
use std::path::PathBuf;

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::i18n::Language;
use crate::remote::{ConnectionConfig, RemoteConfig};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub tracked: Vec<String>,
    #[serde(default)]
    pub last_directory: Option<String>,
    #[serde(default)]
    pub language: Option<Language>,
    #[serde(default)]
    pub connection: Option<ConnectionConfig>,
    #[serde(default)]
    pub last_remote: Option<RemoteConfig>,
    #[serde(default)]
    pub tracked_hosts: HashMap<String, String>,
    #[serde(default)]
    pub last_sessions: HashMap<String, String>,
    #[serde(default)]
    pub theme_override: Option<String>,
}

pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("OPENCODE_MANAGER_CONFIG_DIR") {
        return PathBuf::from(dir);
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("opencode-manager")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn load() -> Config {
    let path = config_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return Config::default();
    };
    match serde_json::from_str(&raw) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!(
                "[config] fichier {} illisible ({err}), configuration ignorée",
                path.display()
            );
            Config::default()
        }
    }
}

pub fn save(cfg: &Config) {
    let dir = config_dir();
    if let Err(err) = fs::create_dir_all(&dir) {
        eprintln!("[config] impossible de créer {}: {err}", dir.display());
        return;
    }
    let path = config_path();
    let tmp = path.with_extension("json.tmp");
    match serde_json::to_vec_pretty(cfg) {
        Ok(bytes) => {
            if let Err(err) = fs::write(&tmp, bytes) {
                eprintln!("[config] écriture impossible: {err}");
                return;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
            }
            if let Err(err) = fs::rename(&tmp, &path) {
                eprintln!("[config] renommage impossible: {err}");
            }
        }
        Err(err) => eprintln!("[config] sérialisation impossible: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_maps_are_deserialized() {
        let config: Config = serde_json::from_str(
            r#"{"tracked":["ses_a"],"tracked_hosts":{"ses_a":"local"},"last_sessions":{"local":"ses_a"}}"#,
        )
        .unwrap();
        assert_eq!(config.tracked, vec!["ses_a"]);
        assert_eq!(
            config.tracked_hosts.get("ses_a"),
            Some(&"local".to_string())
        );
        assert_eq!(
            config.last_sessions.get("local"),
            Some(&"ses_a".to_string())
        );
    }

    #[test]
    fn theme_override_is_deserialized() {
        let config: Config = serde_json::from_str(r#"{"theme_override":"tokyonight"}"#).unwrap();
        assert_eq!(config.theme_override.as_deref(), Some("tokyonight"));
    }

    #[test]
    fn language_is_deserialized() {
        let config: Config = serde_json::from_str(r#"{"tracked":[],"language":"en"}"#).unwrap();
        assert_eq!(config.language, Some(crate::i18n::Language::En));
    }
}
