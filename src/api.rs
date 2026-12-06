//! Client HTTP de l'API OpenCode (V2).
//!
//! Le service OpenCode expose une API locale avec une authentification Basic
//! (`opencode:<mot de passe>`). Le mot de passe et l'URL sont publiés dans
//! `$XDG_STATE_HOME/opencode/service.json`.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use reqwest::Client;
use serde_json::{Value, json};

use crate::model::{
    FsEntry, FsListing, ModelInfo, ModelRef, PermissionReq, QuestionForm, SessionInfo, Tokens,
    UsageLimits,
};

const DEFAULT_USER: &str = "opencode";

#[derive(Debug)]
pub struct ApiError {
    pub status: Option<u16>,
    pub message: String,
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.status {
            Some(code) => write!(f, "HTTP {code}: {}", self.message),
            None => write!(f, "{}", self.message),
        }
    }
}

impl std::error::Error for ApiError {}

impl From<reqwest::Error> for ApiError {
    fn from(err: reqwest::Error) -> Self {
        Self {
            status: err.status().map(|s| s.as_u16()),
            message: err.to_string(),
        }
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

#[derive(Clone)]
pub struct Api {
    pub base: String,
    password: String,
    user: String,
    client: Client,
    stream_client: Client,
}

fn service_file() -> PathBuf {
    if let Some(path) = std::env::var_os("OPENCODE_SERVICE_FILE") {
        return PathBuf::from(path);
    }
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("."));
    state.join("opencode/service.json")
}

fn credentials() -> Result<(String, String, String), ApiError> {
    if let Ok(url) = std::env::var("OPENCODE_URL") {
        let password = std::env::var("OPENCODE_PASSWORD").map_err(|_| ApiError {
            status: None,
            message: crate::tr!("OPENCODE_URL est défini mais OPENCODE_PASSWORD manque").into(),
        })?;
        let user = std::env::var("OPENCODE_USERNAME").unwrap_or_else(|_| DEFAULT_USER.into());
        return Ok((url, password, user));
    }

    let path = service_file();
    let raw = std::fs::read_to_string(&path).map_err(|err| ApiError {
        status: None,
        message: crate::tr!(
            "service OpenCode introuvable ({}). Lance `opencode` une première fois. ({})",
            path.display(),
            err
        ),
    })?;
    let value: Value = serde_json::from_str(&raw).map_err(|err| ApiError {
        status: None,
        message: crate::tr!("{} invalide: {}", path.display(), err),
    })?;
    let url = value["url"]
        .as_str()
        .ok_or_else(|| ApiError {
            status: None,
            message: crate::tr!("champ `url` absent de {}", path.display()),
        })?
        .trim_end_matches('/')
        .to_string();
    let password = value["password"]
        .as_str()
        .ok_or_else(|| ApiError {
            status: None,
            message: crate::tr!("champ `password` absent de {}", path.display()),
        })?
        .to_string();
    let user = std::env::var("OPENCODE_USERNAME").unwrap_or_else(|_| DEFAULT_USER.into());
    Ok((url, password, user))
}

impl Api {
    pub fn discover() -> ApiResult<Self> {
        let (base, password, user) = credentials()?;
        Self::new(base, password, user)
    }

    pub fn new(base: String, password: String, user: String) -> ApiResult<Self> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(20))
            .pool_idle_timeout(Duration::from_secs(30))
            .build()?;
        // Pas de timeout global pour le flux SSE, qui reste ouvert indéfiniment.
        let stream_client = Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .pool_idle_timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self {
            base,
            password,
            user,
            client,
            stream_client,
        })
    }

    async fn get(&self, path: &str, query: &[(&str, String)]) -> ApiResult<Value> {
        let mut req = self
            .client
            .get(format!("{}{}", self.base, path))
            .basic_auth(&self.user, Some(&self.password));
        if !query.is_empty() {
            req = req.query(query);
        }
        let resp = req.send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(ApiError {
                status: Some(status.as_u16()),
                message: text,
            });
        }
        serde_json::from_str(&text).map_err(|err| ApiError {
            status: Some(status.as_u16()),
            message: crate::tr!("réponse JSON invalide: {}", err),
        })
    }

    async fn post(&self, path: &str, body: Option<Value>) -> ApiResult<Value> {
        let mut req = self
            .client
            .post(format!("{}{}", self.base, path))
            .basic_auth(&self.user, Some(&self.password));
        if let Some(body) = body {
            req = req.json(&body);
        }
        let resp = req.send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(ApiError {
                status: Some(status.as_u16()),
                message: text,
            });
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    pub async fn health(&self) -> ApiResult<Value> {
        self.get("/api/info", &[]).await
    }

    pub async fn list_sessions(&self, limit: usize) -> ApiResult<Vec<SessionInfo>> {
        let value = self
            .get(
                "/api/session",
                &[
                    ("limit", limit.to_string()),
                    ("order", "desc".to_string()),
                    ("archived", "false".to_string()),
                ],
            )
            .await?;
        Ok(parse_sessions(&value))
    }

    pub async fn get_session(&self, id: &str) -> ApiResult<Option<SessionInfo>> {
        match self.get(&format!("/api/session/{id}"), &[]).await {
            Ok(value) => Ok(SessionInfo::from_value(&value["data"])),
            Err(err) if err.status == Some(404) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// Renvoie l'ensemble des sessions actuellement en cours d'exécution.
    pub async fn active_sessions(&self) -> ApiResult<Vec<String>> {
        let value = self.get("/api/session/active", &[]).await?;
        let mut out = Vec::new();
        if let Some(map) = value["data"].as_object() {
            for (id, info) in map {
                if info["type"].as_str().unwrap_or("running") == "running" {
                    out.push(id.clone());
                }
            }
        }
        Ok(out)
    }

    pub async fn children(&self, id: &str) -> ApiResult<Vec<SessionInfo>> {
        let value = self
            .get(
                "/api/session",
                &[
                    ("parentID", id.to_string()),
                    ("limit", "200".to_string()),
                    ("order", "desc".to_string()),
                ],
            )
            .await?;
        Ok(parse_sessions(&value))
    }

    pub async fn messages(&self, id: &str, limit: usize) -> ApiResult<Vec<Value>> {
        let value = self
            .get(
                &format!("/api/session/{id}/message"),
                &[("limit", limit.to_string()), ("order", "desc".to_string())],
            )
            .await?;
        let mut msgs: Vec<Value> = value["data"]
            .as_array()
            .map(|a| a.to_vec())
            .unwrap_or_default();
        msgs.reverse(); // du plus ancien au plus récent pour l'affichage
        Ok(msgs)
    }

    pub async fn last_assistant_context(&self, id: &str) -> ApiResult<Option<u64>> {
        let value = self
            .get(
                &format!("/api/session/{id}/message"),
                &[
                    ("limit", "50".to_string()),
                    ("order", "desc".to_string()),
                    ("type", "assistant".to_string()),
                ],
            )
            .await?;
        let tokens = value["data"].as_array().and_then(|messages| {
            messages
                .iter()
                .find(|m| m["tokens"]["input"].is_number())
                .map(|m| Tokens::from_value(&m["tokens"]).context_used())
        });
        Ok(tokens)
    }

    pub async fn permissions(&self, id: &str) -> ApiResult<Vec<PermissionReq>> {
        let value = self
            .get(&format!("/api/session/{id}/permission"), &[])
            .await?;
        Ok(value["data"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(PermissionReq::from_value)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default())
    }

    pub async fn list_forms(&self, id: &str) -> ApiResult<Vec<QuestionForm>> {
        let value = self.get(&format!("/api/session/{id}/form"), &[]).await?;
        Ok(value["data"]
            .as_array()
            .map(|items| items.iter().filter_map(QuestionForm::from_value).collect())
            .unwrap_or_default())
    }

    pub async fn reply_form(
        &self,
        session_id: &str,
        form_id: &str,
        answer: &Value,
    ) -> ApiResult<Value> {
        self.post(
            &format!("/api/session/{session_id}/form/{form_id}/reply"),
            Some(json!({ "answer": answer })),
        )
        .await
    }

    pub async fn cancel_form(&self, session_id: &str, form_id: &str) -> ApiResult<Value> {
        let resp = self
            .client
            .delete(format!(
                "{}/api/session/{session_id}/form/{form_id}",
                self.base
            ))
            .basic_auth(&self.user, Some(&self.password))
            .send()
            .await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(ApiError {
                status: Some(status.as_u16()),
                message: text,
            });
        }
        Ok(Value::Null)
    }

    pub async fn usage_limits(&self) -> ApiResult<Option<UsageLimits>> {
        let value = self.get("/api/experimental/usage/limits", &[]).await?;
        Ok(UsageLimits::from_value(&value["data"]))
    }

    /// Modèle par défaut effectif pour un répertoire, en lisant la
    /// configuration OpenCode (le dernier document prioritaire gagne).
    pub async fn default_model_for(&self, directory: &str) -> ApiResult<Option<ModelRef>> {
        let value = self
            .get(
                "/api/config",
                &[("location[directory]", directory.to_string())],
            )
            .await?;
        let docs = value
            .as_array()
            .or_else(|| value["data"].as_array())
            .cloned()
            .unwrap_or_default();
        for doc in docs.iter().rev() {
            if let Some(model) = parse_config_model(&doc["info"]) {
                return Ok(Some(model));
            }
        }
        Ok(None)
    }

    pub async fn list_models(&self) -> ApiResult<Vec<ModelInfo>> {
        let value = self.get("/api/model", &[]).await?;
        let mut models: Vec<ModelInfo> = value["data"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter(|item| item["enabled"].as_bool() != Some(false))
                    .filter_map(ModelInfo::from_value)
                    .collect()
            })
            .unwrap_or_default();
        models.sort_by(|a, b| {
            a.provider_id
                .to_lowercase()
                .cmp(&b.provider_id.to_lowercase())
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(models)
    }

    pub async fn default_model(&self) -> ApiResult<Option<ModelInfo>> {
        let value = self.get("/api/model/default", &[]).await?;
        Ok(ModelInfo::from_value(&value["data"]))
    }

    pub async fn fs_list(&self, path: &str) -> ApiResult<FsListing> {
        let value = self
            .get("/api/fs/list", &[("location[directory]", path.to_string())])
            .await?;
        let current = value["location"]["directory"]
            .as_str()
            .unwrap_or(path)
            .to_string();
        let mut entries: Vec<FsEntry> = value["data"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter(|entry| entry["type"].as_str() == Some("directory"))
                    .filter_map(|entry| {
                        let raw = entry["path"].as_str()?;
                        let name = raw.trim_end_matches('/').rsplit('/').next()?.to_string();
                        if name.is_empty() {
                            return None;
                        }
                        let full = std::path::Path::new(&current)
                            .join(raw.trim_end_matches('/'))
                            .to_string_lossy()
                            .to_string();
                        Some(FsEntry { name, path: full })
                    })
                    .collect()
            })
            .unwrap_or_default();
        entries.sort_by_key(|entry| entry.name.to_lowercase());
        let parent = std::path::Path::new(&current)
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .filter(|p| p != &current);
        Ok(FsListing {
            path: current,
            parent,
            entries,
        })
    }

    pub async fn create_session(
        &self,
        directory: &str,
        model: Option<&ModelRef>,
    ) -> ApiResult<SessionInfo> {
        let folder = std::path::Path::new(directory)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("OpenCode");
        let mut body = json!({
            "location": { "directory": directory },
            "title": format!("Session · {folder}"),
        });
        if let Some(model) = model {
            body["model"] = json!({
                "id": model.id,
                "providerID": model.provider_id,
            });
        }
        let value = self.post("/api/session", Some(body)).await?;
        SessionInfo::from_value(&value["data"]).ok_or_else(|| ApiError {
            status: None,
            message: crate::tr!("réponse de création de session invalide").into(),
        })
    }

    #[allow(dead_code)] // utilisé par le test d'intégration live
    pub async fn delete_session(&self, session_id: &str) -> ApiResult<()> {
        let resp = self
            .client
            .delete(format!("{}/api/session/{session_id}", self.base))
            .basic_auth(&self.user, Some(&self.password))
            .send()
            .await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(ApiError {
                status: Some(status.as_u16()),
                message: text,
            });
        }
        Ok(())
    }

    pub async fn rename_session(&self, session_id: &str, title: &str) -> ApiResult<Value> {
        let resp = self
            .client
            .patch(format!("{}/api/session/{session_id}", self.base))
            .basic_auth(&self.user, Some(&self.password))
            .json(&json!({ "title": title }))
            .send()
            .await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(ApiError {
                status: Some(status.as_u16()),
                message: text,
            });
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    pub async fn set_session_model(&self, session_id: &str, model: &ModelRef) -> ApiResult<Value> {
        self.post(
            &format!("/api/session/{session_id}/model"),
            Some(json!({
                "model": {
                    "id": model.id,
                    "providerID": model.provider_id,
                }
            })),
        )
        .await
    }

    pub async fn send_prompt(&self, id: &str, text: &str) -> ApiResult<Value> {
        self.post(
            &format!("/api/session/{id}/prompt"),
            Some(json!({ "text": text, "resume": true })),
        )
        .await
    }

    pub async fn background_session(&self, id: &str) -> ApiResult<Value> {
        self.post(&format!("/api/session/{id}/background"), None)
            .await
    }

    pub async fn interrupt(&self, id: &str) -> ApiResult<Value> {
        self.post(&format!("/api/session/{id}/interrupt"), None)
            .await
    }

    pub async fn reply_permission(
        &self,
        session_id: &str,
        request_id: &str,
        decision: &str,
    ) -> ApiResult<Value> {
        self.post(
            &format!("/api/session/{session_id}/permission/{request_id}/reply"),
            Some(json!({ "decision": decision })),
        )
        .await
    }

    pub async fn events(&self) -> ApiResult<reqwest::Response> {
        let resp = self
            .stream_client
            .get(format!("{}/api/event", self.base))
            .basic_auth(&self.user, Some(&self.password))
            .header("Accept", "text/event-stream")
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(ApiError {
                status: Some(resp.status().as_u16()),
                message: crate::tr!("le flux d'événements a été refusé").into(),
            });
        }
        Ok(resp)
    }
}

fn parse_config_model(info: &Value) -> Option<ModelRef> {
    parse_model_value(&info["model"])
}

fn parse_model_value(value: &Value) -> Option<ModelRef> {
    if let Some(text) = value.as_str() {
        let text = text.trim().split('#').next().unwrap_or("").trim();
        if text.is_empty() {
            return None;
        }
        return Some(match text.split_once('/') {
            Some((provider, id)) => ModelRef::new(id.to_string(), provider.to_string()),
            None => ModelRef::new(text.to_string(), String::new()),
        });
    }
    let provider = value["providerID"]
        .as_str()
        .or_else(|| value["provider_id"].as_str())
        .unwrap_or_default();
    let id = value["model"]
        .as_str()
        .or_else(|| value["id"].as_str())?
        .trim();
    if id.is_empty() {
        return None;
    }
    Some(ModelRef::new(id.to_string(), provider.to_string()))
}

fn parse_sessions(value: &Value) -> Vec<SessionInfo> {
    value["data"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(SessionInfo::from_value)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_session_list() {
        let value = json!({
            "data": [
                {"id": "ses_1", "projectID": "p", "cost": 0, "tokens": {"input": 0, "output": 0, "reasoning": 0, "cache": {"read": 0, "write": 0}}, "time": {"created": 1, "updated": 2}, "location": {"directory": "/tmp/a"}},
                {"id": "ses_2", "projectID": "p", "parentID": "ses_1", "cost": 0, "tokens": {"input": 0, "output": 0, "reasoning": 0, "cache": {"read": 0, "write": 0}}, "time": {"created": 1, "updated": 2}, "location": {"directory": "/tmp/a"}}
            ],
            "cursor": {"previous": null, "next": null}
        });
        let sessions = parse_sessions(&value);
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[1].parent_id.as_deref(), Some("ses_1"));
    }

    #[test]
    fn parses_config_models() {
        assert_eq!(
            parse_model_value(&json!("opencode-go/glm-5.4")),
            Some(ModelRef::new(
                "glm-5.4".to_string(),
                "opencode-go".to_string()
            ))
        );
        assert_eq!(
            parse_model_value(&json!({"providerID":"opencode-go","model":"hy4-flash"})),
            Some(ModelRef::new(
                "hy4-flash".to_string(),
                "opencode-go".to_string()
            ))
        );
        assert_eq!(
            parse_model_value(&json!("plain-model")),
            Some(ModelRef::new("plain-model".to_string(), String::new()))
        );
        assert_eq!(parse_model_value(&json!("")), None);
    }

    #[test]
    fn parse_active_map() {
        let value = json!({"data": {"ses_1": {"type": "running"}, "ses_2": {"type": "running"}}});
        let mut ids: Vec<String> = value["data"].as_object().unwrap().keys().cloned().collect();
        ids.sort();
        assert_eq!(ids, vec!["ses_1", "ses_2"]);
    }

    #[tokio::test]
    #[ignore = "nécessite un service OpenCode local en cours d'exécution"]
    async fn live_create_switch_and_delete_session() {
        let api = Api::discover().expect("service OpenCode");
        let dir = std::env::temp_dir().join("opencode-manager-api-test");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("opencode.json"),
            r#"{"model":"opencode-go/glm-5.4"}"#,
        )
        .unwrap();
        let resolved = api
            .default_model_for(dir.to_str().unwrap())
            .await
            .expect("configuration du projet")
            .expect("modèle par défaut du projet");
        assert_eq!(resolved.id, "glm-5.4");
        assert_eq!(resolved.provider_id, "opencode-go");
        let info = api
            .create_session(dir.to_str().unwrap(), Some(&resolved))
            .await
            .expect("création de session");
        assert!(!info.id.is_empty());
        api.background_session(&info.id)
            .await
            .expect("mise en arrière-plan sans tâche active");
        assert_eq!(info.model_id, "glm-5.4");
        assert_eq!(info.provider_id, "opencode-go");
        api.rename_session(&info.id, "Renamed by integration test")
            .await
            .expect("renommage de la session");
        let renamed = api
            .get_session(&info.id)
            .await
            .expect("relecture de la session")
            .expect("session renommée");
        assert_eq!(renamed.title, "Renamed by integration test");

        let models = api.list_models().await.expect("liste des modèles");
        if let Some(model) = models.first() {
            api.set_session_model(&info.id, &model.model_ref())
                .await
                .expect("changement de modèle");
        }
        api.delete_session(&info.id)
            .await
            .expect("suppression de la session de test");
        let _ = std::fs::remove_file(dir.join("opencode.json"));
    }
}
