//! Structures de données partagées entre le moteur et l'interface.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub reasoning: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Tokens {
    pub fn from_value(v: &Value) -> Self {
        Self {
            input: v["input"].as_u64().unwrap_or(0),
            output: v["output"].as_u64().unwrap_or(0),
            reasoning: v["reasoning"].as_u64().unwrap_or(0),
            cache_read: v["cache"]["read"].as_u64().unwrap_or(0),
            cache_write: v["cache"]["write"].as_u64().unwrap_or(0),
        }
    }

    /// Estimation de l'occupation de la fenêtre de contexte après ce tour.
    pub fn context_used(&self) -> u64 {
        self.input
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write)
            .saturating_add(self.output)
    }
}

#[derive(Clone, Debug, Default)]
pub struct ModelMeta {
    pub context_limit: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ModelRef {
    pub id: String,
    pub provider_id: String,
}

impl ModelRef {
    pub fn new(id: impl Into<String>, provider_id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            provider_id: provider_id.into(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct FsEntry {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, Default)]
pub struct FsListing {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<FsEntry>,
}

#[derive(Clone, Debug, Default)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub provider_id: String,
    pub context_limit: u64,
}

impl ModelInfo {
    pub fn from_value(v: &Value) -> Option<Self> {
        let id = v["id"].as_str()?.to_string();
        let provider_id = v["providerID"].as_str().unwrap_or_default().to_string();
        let name = v["name"].as_str().unwrap_or(&id).to_string();
        Some(Self {
            name,
            id,
            provider_id,
            context_limit: v["limit"]["context"].as_u64().unwrap_or(0),
        })
    }

    pub fn model_ref(&self) -> ModelRef {
        ModelRef::new(self.id.clone(), self.provider_id.clone())
    }

    pub fn label(&self) -> String {
        if self.provider_id.is_empty() {
            self.name.clone()
        } else {
            format!("{}  ·  {}", self.name, self.provider_id)
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SessionInfo {
    pub id: String,
    pub parent_id: Option<String>,
    pub title: String,
    pub directory: String,
    pub agent: String,
    pub model_id: String,
    pub provider_id: String,
    pub cost: f64,
    pub tokens: Tokens,
    pub created: i64,
    pub updated: i64,
    pub busy: Option<i64>,
    pub outcome: Option<String>,
}

impl SessionInfo {
    pub fn from_value(v: &Value) -> Option<Self> {
        let id = v["id"].as_str()?.to_string();
        let time = &v["time"];
        let model = &v["model"];
        Some(Self {
            id,
            parent_id: v["parentID"].as_str().map(str::to_string),
            title: v["title"].as_str().unwrap_or_default().to_string(),
            directory: v["location"]["directory"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            agent: v["agent"].as_str().unwrap_or_default().to_string(),
            model_id: model["id"].as_str().unwrap_or_default().to_string(),
            provider_id: model["providerID"].as_str().unwrap_or_default().to_string(),
            cost: v["cost"].as_f64().unwrap_or(0.0),
            tokens: Tokens::from_value(&v["tokens"]),
            created: time["created"].as_i64().unwrap_or(0),
            updated: time["updated"].as_i64().unwrap_or(0),
            busy: time["busy"].as_i64(),
            outcome: v["outcome"].as_str().map(str::to_string),
        })
    }

    pub fn display_title(&self) -> String {
        if self.title.trim().is_empty() {
            self.id.clone()
        } else {
            self.title.clone()
        }
    }

    pub fn dir_short(&self) -> String {
        if self.directory.is_empty() {
            return "—".to_string();
        }
        Path::new(&self.directory)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&self.directory)
            .to_string()
    }

    pub fn dir_label(&self) -> String {
        if self.directory.is_empty() {
            return "—".to_string();
        }
        let home = std::env::var("HOME").unwrap_or_default();
        let dir = if !home.is_empty() && self.directory.starts_with(&home) {
            format!("~{}", &self.directory[home.len()..])
        } else {
            self.directory.clone()
        };
        let name = Path::new(&dir)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&dir);
        if dir.ends_with(&format!("/{name}")) && !dir.is_empty() {
            format!("{name}  ·  {dir}")
        } else {
            dir
        }
    }

    pub fn short_id(&self) -> String {
        let tail = self.id.rsplit('_').next().unwrap_or(&self.id);
        let tail: String = tail.chars().take(8).collect();
        format!("{tail}…")
    }

    pub fn model_label(&self) -> String {
        if self.model_id.is_empty() {
            crate::i18n::tr("modèle inconnu").to_string()
        } else {
            self.model_id.clone()
        }
    }

    pub fn model_ref(&self) -> ModelRef {
        ModelRef::new(self.model_id.clone(), self.provider_id.clone())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PermissionReq {
    pub id: String,
    pub action: String,
    pub resources: Vec<String>,
    pub message: Option<String>,
}

impl PermissionReq {
    pub fn from_value(v: &Value) -> Option<Self> {
        Some(Self {
            id: v["id"].as_str()?.to_string(),
            action: v["action"]
                .as_str()
                .unwrap_or(crate::i18n::tr("action inconnue"))
                .to_string(),
            resources: v["resources"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            message: v["message"].as_str().map(str::to_string),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestionKind {
    Single,
    Multiple,
}

#[derive(Clone, Debug)]
pub struct QuestionOption {
    pub value: String,
    pub label: String,
    pub description: String,
}

#[derive(Clone, Debug)]
pub struct QuestionField {
    pub key: String,
    pub title: String,
    pub description: String,
    pub kind: QuestionKind,
    pub options: Vec<QuestionOption>,
    pub custom: bool,
}

#[derive(Clone, Debug)]
pub struct QuestionForm {
    pub id: String,
    pub session_id: String,
    pub title: String,
    pub fields: Vec<QuestionField>,
}

impl QuestionForm {
    pub fn from_value(v: &Value) -> Option<Self> {
        let id = v["id"].as_str()?.to_string();
        let session_id = v["sessionID"].as_str()?.to_string();
        let title = v["title"]
            .as_str()
            .unwrap_or(crate::i18n::tr("Questions"))
            .to_string();
        let fields = v["fields"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|field| {
                        let key = field["key"].as_str()?.to_string();
                        let title = field["title"]
                            .as_str()
                            .or_else(|| field["label"].as_str())
                            .unwrap_or(&key)
                            .to_string();
                        let description = field["description"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string();
                        let kind = match field["type"].as_str() {
                            Some("multiselect") | Some("multiple") | Some("checkbox") => {
                                QuestionKind::Multiple
                            }
                            _ => QuestionKind::Single,
                        };
                        let options = field["options"]
                            .as_array()
                            .map(|options| {
                                options
                                    .iter()
                                    .filter_map(|option| {
                                        let value = option["value"]
                                            .as_str()
                                            .or_else(|| option["label"].as_str())?
                                            .to_string();
                                        Some(QuestionOption {
                                            label: option["label"]
                                                .as_str()
                                                .unwrap_or(&value)
                                                .to_string(),
                                            description: option["description"]
                                                .as_str()
                                                .unwrap_or_default()
                                                .to_string(),
                                            value,
                                        })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        Some(QuestionField {
                            key,
                            title,
                            description,
                            kind,
                            options,
                            custom: field["custom"].as_bool().unwrap_or(true),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            id,
            session_id,
            title,
            fields,
        })
    }
}

/// Calcule l'occupation du contexte à partir du dernier message assistant.
pub fn context_from_messages(messages: &[Value]) -> u64 {
    messages
        .iter()
        .rev()
        .find(|m| m["type"].as_str() == Some("assistant") && m["tokens"]["input"].is_number())
        .map(|m| Tokens::from_value(&m["tokens"]).context_used())
        .unwrap_or(0)
}

pub fn format_duration(ms: i64) -> String {
    let s = (ms.max(0) / 1000) as u64;
    let english = crate::i18n::language() == crate::i18n::Language::En;
    if s < 60 {
        format!("{s} s")
    } else if s < 3600 {
        format!("{} min {:02} s", s / 60, s % 60)
    } else if s < 86_400 {
        format!("{} h {:02} min", s / 3600, (s % 3600) / 60)
    } else if english {
        format!("{} d {} h", s / 86_400, (s % 86_400) / 3600)
    } else {
        format!("{} j {} h", s / 86_400, (s % 86_400) / 3600)
    }
}

pub fn format_ago(ts: i64, now: i64) -> String {
    if ts <= 0 {
        return "—".to_string();
    }
    let delta = now - ts;
    if delta < 2_000 {
        crate::i18n::tr("à l'instant").to_string()
    } else {
        crate::i18n::trf("il y a {}", &[&format_duration(delta)])
    }
}

pub fn format_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1} M", n as f64 / 1_000_000.0)
    } else if n >= 10_000 {
        format!("{:.0} k", n as f64 / 1_000.0)
    } else if n >= 1_000 {
        format!("{:.1} k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

pub fn truncate_chars(s: &str, max: usize) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i >= max {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

pub fn compact_json(v: &Value, max: usize) -> String {
    let s = serde_json::to_string(v).unwrap_or_default();
    truncate_chars(&s, max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_session_info() {
        let value = json!({
            "id": "ses_abc",
            "title": "Ma session",
            "agent": "build",
            "model": {"id": "m1", "providerID": "p1", "variant": "high"},
            "cost": 0.25,
            "tokens": {
                "input": 100,
                "output": 20,
                "reasoning": 5,
                "cache": {"read": 900, "write": 10}
            },
            "time": {"created": 1000, "updated": 2000, "busy": 1500},
            "location": {"directory": "/tmp/projet"},
            "outcome": "succeeded"
        });
        let info = SessionInfo::from_value(&value).expect("session");
        assert_eq!(info.id, "ses_abc");
        assert_eq!(info.title, "Ma session");
        assert_eq!(info.model_id, "m1");
        assert_eq!(info.busy, Some(1500));
        assert_eq!(info.outcome.as_deref(), Some("succeeded"));
        assert_eq!(info.tokens.context_used(), 100 + 900 + 10 + 20);
    }

    #[test]
    fn context_skips_incomplete_assistant() {
        let messages = vec![
            json!({"type": "user", "text": "salut"}),
            json!({"type": "assistant", "tokens": {"input": 10, "cache": {"read": 90, "write": 0}, "output": 5}}),
            json!({"type": "assistant"}),
        ];
        assert_eq!(context_from_messages(&messages), 105);
    }

    #[test]
    fn parses_question_form() {
        let value = json!({
            "id": "frm_1",
            "sessionID": "ses_1",
            "title": "Questions",
            "metadata": {"kind": "question"},
            "fields": [
                {
                    "key": "q0",
                    "title": "Couleurs",
                    "description": "Choisis une ou plusieurs couleurs.",
                    "type": "multiselect",
                    "options": [
                        {"value": "Rouge", "label": "Rouge", "description": "rouge"},
                        {"value": "Bleu", "label": "Bleu", "description": "bleu"}
                    ],
                    "custom": true
                },
                {
                    "key": "q1",
                    "title": "Taille",
                    "type": "string",
                    "options": [{"value": "Grand", "label": "Grand", "description": ""}]
                }
            ]
        });
        let form = QuestionForm::from_value(&value).expect("form");
        assert_eq!(form.id, "frm_1");
        assert_eq!(form.session_id, "ses_1");
        assert_eq!(form.fields.len(), 2);
        assert_eq!(form.fields[0].kind, QuestionKind::Multiple);
        assert!(form.fields[0].custom);
        assert_eq!(form.fields[0].options[1].label, "Bleu");
        assert_eq!(form.fields[1].kind, QuestionKind::Single);
        assert!(form.fields[1].custom);
    }

    #[test]
    fn human_readable_helpers() {
        assert_eq!(format_duration(5_000), "5 s");
        assert_eq!(format_duration(65_000), "1 min 05 s");
        assert_eq!(format_duration(3_725_000), "1 h 02 min");
        assert_eq!(format_tokens(950), "950");
        assert_eq!(format_tokens(12_400), "12 k");
        assert_eq!(format_tokens(2_300_000), "2.3 M");
        assert_eq!(truncate_chars("abcdef", 3), "abc…");
    }
}
