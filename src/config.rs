//! Persistance locale : sessions suivies + préférences d'affichage.

use std::fs;
use std::path::PathBuf;

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::i18n::Language;
use crate::remote::{ConnectionConfig, EnvironmentConfig, RemoteConfig};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub tracked: Vec<String>,
    #[serde(default)]
    pub last_directory: Option<String>,
    #[serde(default)]
    pub language: Option<Language>,
    #[serde(default)]
    pub environments: Vec<EnvironmentConfig>,
    // Champs de migration des versions précédentes.
    #[serde(default, skip_serializing)]
    pub connection: Option<ConnectionConfig>,
    #[serde(default, skip_serializing)]
    pub last_remote: Option<RemoteConfig>,
    #[serde(default)]
    pub tracked_hosts: HashMap<String, String>,
    #[serde(default)]
    pub last_sessions: HashMap<String, String>,
    #[serde(default)]
    pub theme_override: Option<String>,
    #[serde(default)]
    pub notifications: Option<bool>,
    #[serde(default)]
    pub tray: Option<bool>,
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

impl Config {
    /// Environnements à charger, avec migration depuis l'ancienne connexion
    /// unique et le local toujours en premier.
    pub fn normalized_environments(&self) -> Vec<EnvironmentConfig> {
        let mut migrated = self.environments.clone();
        if migrated.is_empty() {
            if let Some(ConnectionConfig::Remote(remote)) = &self.connection {
                migrated.push(EnvironmentConfig::from_remote(remote.clone(), None));
            }
            if let Some(remote) = &self.last_remote {
                let env = EnvironmentConfig::from_remote(remote.clone(), None);
                if !migrated.iter().any(|item| item.id == env.id) {
                    migrated.push(env);
                }
            }
        }

        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        out.push(EnvironmentConfig::local());
        seen.insert("local".to_string());
        for env in migrated {
            if env.id == "local" {
                if let Some(local) = out.first_mut()
                    && !env.name.trim().is_empty()
                {
                    local.name = env.name;
                }
                continue;
            }
            if seen.insert(env.id.clone()) {
                out.push(env);
            }
        }
        out
    }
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
    fn migrates_legacy_connection_and_last_remote() {
        let config: Config = serde_json::from_str(
            r#"{
                "connection": {"mode": "local"},
                "last_remote": {
                    "host": "Example.ORG",
                    "port": 22,
                    "user": "debian",
                    "auth": {"method": "password", "password": "secret"},
                    "service_file": null
                }
            }"#,
        )
        .unwrap();
        let envs = config.normalized_environments();
        assert_eq!(envs.len(), 2);
        assert_eq!(envs[0].id, "local");
        assert_eq!(envs[1].id, "ssh://debian@example.org");
        assert_eq!(envs[1].label(), "debian@Example.ORG:22");
    }

    #[test]
    fn environments_are_deduplicated_with_local_first() {
        let remote = r#"{"host":"example.org","port":22,"user":"debian","auth":{"method":"password","password":"secret"},"service_file":null}"#;
        let raw = format!(
            r#"{{"environments":[
                {{"id":"ssh://debian@example.org","name":"Build","remote":{remote}}},
                {{"id":"ssh://debian@example.org","name":"Duplicate","remote":{remote}}}
            ]}}"#
        );
        let config: Config = serde_json::from_str(&raw).unwrap();
        let envs = config.normalized_environments();
        assert_eq!(envs.len(), 2);
        assert!(envs[0].is_local());
        assert_eq!(envs[1].label(), "Build");
    }

    #[test]
    fn language_is_deserialized() {
        let config: Config = serde_json::from_str(r#"{"tracked":[],"language":"en"}"#).unwrap();
        assert_eq!(config.language, Some(crate::i18n::Language::En));
    }
}
