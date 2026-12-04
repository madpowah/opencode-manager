//! Récupération directe des quotas OpenCode Go.
//!
//! L'API locale d'OpenCode ne renvoie les quotas que pour une connexion
//! Console OAuth complète. Une clé OpenCode Go suffit pour l'endpoint public
//! `/inference/go/v1/usage`, donc on l'utilise en priorité pour l'environnement
//! local, puis on retombe sur l'API locale.

use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde_json::Value;

use crate::model::UsageLimits;

const ENDPOINT: &str = "https://opencode.ai/inference/go/v1/usage";

/// Dernière clé qui a fonctionné. Évite de dépendre d'une lecture SQLite
/// momentanément verrouillée et de retomber sur une ancienne clé expirée.
static LAST_WORKING_KEY: LazyLock<Mutex<Option<String>>> = LazyLock::new(|| Mutex::new(None));

pub async fn fetch_direct() -> Result<Option<UsageLimits>, String> {
    let keys = find_go_keys();
    if keys.is_empty() {
        return Ok(None);
    }
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|err| err.to_string())?;

    let mut last_error = None;
    for key in keys {
        let response = match client
            .get(ENDPOINT)
            .bearer_auth(&key)
            .header(
                reqwest::header::USER_AGENT,
                format!("opencode-manager/{}", env!("CARGO_PKG_VERSION")),
            )
            .header(reqwest::header::ACCEPT, "application/json")
            .header(reqwest::header::CACHE_CONTROL, "no-cache")
            .header(reqwest::header::PRAGMA, "no-cache")
            .send()
            .await
        {
            Ok(response) => response,
            Err(err) => return Err(err.to_string()),
        };
        let status = response.status();
        let body = response.text().await.map_err(|err| err.to_string())?;
        if status == reqwest::StatusCode::UNAUTHORIZED {
            last_error = Some(
                crate::tr!(
                    "Clé OpenCode Go expirée ou invalide. Crée une nouvelle clé dans OpenCode Console."
                )
                .to_string(),
            );
            continue;
        }
        if status == reqwest::StatusCode::FORBIDDEN {
            last_error =
                Some(crate::tr!("Aucun abonnement OpenCode Go actif pour cette clé.").to_string());
            continue;
        }
        if !status.is_success() {
            last_error = Some(format!("HTTP {status}: {}", truncate(&body, 200)));
            continue;
        }
        let value: Value = match serde_json::from_str(&body) {
            Ok(value) => value,
            Err(err) => {
                last_error = Some(err.to_string());
                continue;
            }
        };
        if let Some(limits) = UsageLimits::from_direct_value(&value) {
            if let Ok(mut cached) = LAST_WORKING_KEY.lock() {
                *cached = Some(key);
            }
            return Ok(Some(limits));
        }
        last_error = Some("Réponse de quotas OpenCode Go invalide.".to_string());
    }
    Err(last_error.unwrap_or_else(|| "Forfait OpenCode Go indisponible.".to_string()))
}

fn find_go_keys() -> Vec<String> {
    let mut keys = Vec::new();
    if let Ok(key) = std::env::var("OPENCODE_GO_API_KEY")
        && !key.trim().is_empty()
    {
        keys.push(key.trim().to_string());
    }
    if let Ok(cached) = LAST_WORKING_KEY.lock()
        && let Some(key) = cached.as_ref()
        && !keys.contains(key)
    {
        keys.push(key.clone());
    }
    let base = data_dir();
    for key in keys_from_db(&base.join("opencode.db")) {
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    for path in [base.join("account.json"), base.join("auth.json")] {
        for key in keys_from_file(&path) {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    keys
}

/// Les clés actives sont stockées dans la base SQLite d'OpenCode (v2+).
/// `auth.json`/`account.json` peuvent contenir une ancienne clé expirée.
fn keys_from_db(path: &Path) -> Vec<String> {
    use rusqlite::{Connection, OpenFlags};

    let Ok(connection) = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return Vec::new();
    };
    let _ = connection.busy_timeout(Duration::from_millis(500));
    let mut keys = Vec::new();

    if let Ok(mut statement) = connection.prepare(
        "SELECT value FROM credential          WHERE coalesce(active, 0) = 1            AND integration_id IN ('opencode-go', 'opencode')          ORDER BY CASE integration_id WHEN 'opencode-go' THEN 0 ELSE 1 END",
    ) && let Ok(rows) = statement.query_map([], |row| row.get::<_, String>(0))
    {
        for value in rows.flatten() {
            if let Ok(value) = serde_json::from_str::<Value>(&value)
                && let Some(key) = credential_key(&value)
            {
                keys.push(key);
            }
        }
    }

    if let Ok(mut statement) = connection.prepare(
        "SELECT access_token FROM account          WHERE id = (SELECT active_account_id FROM account_state LIMIT 1)            AND access_token <> ''",
    ) && let Ok(rows) = statement.query_map([], |row| row.get::<_, String>(0))
    {
        keys.extend(rows.flatten().filter(|key| !key.trim().is_empty()));
    }

    if let Ok(mut statement) = connection.prepare(
        "SELECT access_token FROM control_account          WHERE active = 1 AND access_token <> ''",
    ) && let Ok(rows) = statement.query_map([], |row| row.get::<_, String>(0))
    {
        keys.extend(rows.flatten().filter(|key| !key.trim().is_empty()));
    }

    keys
}

fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("OPENCODE_DATA_DIR") {
        return PathBuf::from(dir);
    }
    dirs::data_dir()
        .map(|dir| dir.join("opencode"))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn keys_from_file(path: &std::path::Path) -> Vec<String> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    let mut keys = Vec::new();

    // account.json : accounts + active par service.
    if let Some(accounts) = value["accounts"].as_object() {
        let active = &value["active"];
        for service in ["opencode-go", "opencode"] {
            if let Some(id) = active[service].as_str()
                && let Some(account) = accounts.get(id)
                && let Some(key) = credential_key(&account["credential"])
            {
                keys.push(key);
            }
        }
        for account in accounts.values() {
            if matches!(
                account["serviceID"].as_str(),
                Some("opencode-go") | Some("opencode")
            ) && let Some(key) = credential_key(&account["credential"])
            {
                keys.push(key);
            }
        }
    }

    // auth.json : { "opencode-go": { "type": "api", "key": "..." } }
    for service in ["opencode-go", "opencode"] {
        if let Some(key) = credential_key(&value[service]) {
            keys.push(key);
        }
    }
    keys
}

fn credential_key(value: &Value) -> Option<String> {
    value["key"]
        .as_str()
        .or_else(|| value["access"].as_str())
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(str::to_string)
}

fn truncate(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_string();
    }
    text.chars().take(max).collect::<String>() + "…"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_active_key_from_opencode_database() {
        let path = std::env::temp_dir().join(format!(
            "opencode-manager-usage-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or(0)
        ));
        {
            let connection = rusqlite::Connection::open(&path).expect("db");
            connection
                .execute_batch(
                    "CREATE TABLE credential (
                        id TEXT PRIMARY KEY,
                        integration_id TEXT,
                        label TEXT NOT NULL,
                        value TEXT NOT NULL,
                        connector_id TEXT,
                        method_id TEXT,
                        active INTEGER,
                        time_created INTEGER NOT NULL,
                        time_updated INTEGER NOT NULL
                    );",
                )
                .expect("schema");
            connection
                .execute(
                    "INSERT INTO credential (id, integration_id, label, value, active, time_created, time_updated)
                     VALUES ('old', 'opencode-go', 'API key', '{\"type\":\"key\",\"key\":\"expired\"}', 0, 0, 0)",
                    [],
                )
                .expect("old credential");
            connection
                .execute(
                    "INSERT INTO credential (id, integration_id, label, value, active, time_created, time_updated)
                     VALUES ('new', 'opencode-go', 'OpenCode Go', '{\"type\":\"key\",\"key\":\"oc_sk_valid\"}', 1, 0, 0)",
                    [],
                )
                .expect("active credential");
        }

        let keys = keys_from_db(&path);
        assert_eq!(keys, vec!["oc_sk_valid".to_string()]);
        let _ = std::fs::remove_file(path);
    }
}
