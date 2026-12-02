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
    let Some(key) = find_go_key() else {
        return Ok(None);
    };
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|err| err.to_string())?;
    let response = client
        .get(ENDPOINT)
        .bearer_auth(key)
        .header(
            reqwest::header::USER_AGENT,
            format!("opencode-manager/{}", env!("CARGO_PKG_VERSION")),
        )
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|err| err.to_string())?;
    let status = response.status();
    let body = response.text().await.map_err(|err| err.to_string())?;
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err(crate::tr!(
            "Clé OpenCode Go expirée ou invalide. Crée une nouvelle clé dans OpenCode Console."
        )
        .to_string());
    }
    if status == reqwest::StatusCode::FORBIDDEN {
        return Err(crate::tr!("Aucun abonnement OpenCode Go actif pour cette clé.").to_string());
    }
    if !status.is_success() {
        return Err(format!("HTTP {status}: {}", truncate(&body, 200)));
    }
    let value: Value = serde_json::from_str(&body).map_err(|err| err.to_string())?;
    Ok(UsageLimits::from_direct_value(&value))
}

fn find_go_key() -> Option<String> {
    if let Ok(key) = std::env::var("OPENCODE_GO_API_KEY")
        && !key.trim().is_empty()
    {
        return Some(key);
    }
    let base = data_dir();
    for path in [base.join("account.json"), base.join("auth.json")] {
        if let Some(key) = key_from_file(&path) {
            return Some(key);
        }
    }
    None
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

fn key_from_file(path: &std::path::Path) -> Option<String> {
    let raw = std::fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&raw).ok()?;

    // account.json : accounts + active par service.
    if let Some(accounts) = value["accounts"].as_object() {
        let active = &value["active"];
        for service in ["opencode-go", "opencode"] {
            if let Some(id) = active[service].as_str()
                && let Some(account) = accounts.get(id)
                && let Some(key) = credential_key(&account["credential"])
            {
                return Some(key);
            }
        }
        for account in accounts.values() {
            if matches!(
                account["serviceID"].as_str(),
                Some("opencode-go") | Some("opencode")
            ) && let Some(key) = credential_key(&account["credential"])
            {
                return Some(key);
            }
        }
    }

    // auth.json : { "opencode-go": { "type": "api", "key": "..." } }
    for service in ["opencode-go", "opencode"] {
        if let Some(key) = credential_key(&value[service]) {
            return Some(key);
        }
    }
    None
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
