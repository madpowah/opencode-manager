//! Récupération directe des quotas OpenCode Go.
//!
//! L'API locale d'OpenCode ne renvoie les quotas que pour une connexion
//! Console OAuth complète. Une clé OpenCode Go suffit pour l'endpoint public
//! `/inference/go/v1/usage`, donc on l'utilise en priorité pour l'environnement
//! local, puis on retombe sur l'API locale.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;

use crate::model::UsageLimits;

const ENDPOINT: &str = "https://opencode.ai/inference/go/v1/usage";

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
    let base = data_dir();
    for path in [base.join("account.json"), base.join("auth.json")] {
        for key in keys_from_file(&path) {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    keys
}

fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("OPENCODE_DATA_DIR") {
        return PathBuf::from(dir);
    }
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(dir).join("opencode");
    }
    std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join(".local/share/opencode"))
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
