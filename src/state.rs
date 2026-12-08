//! État partagé entre le moteur asynchrone et l'interface egui.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use serde_json::Value;

use crate::i18n::Language;
use crate::model::{
    FsEntry, FsListing, ModelInfo, ModelMeta, ModelRef, PermissionReq, QuestionForm, SessionInfo,
    UsageLimits, now_ms,
};
use crate::remote::EnvironmentConfig;

#[derive(Clone, Debug, Default)]
pub struct Tracked {
    pub id: String,
    pub host: String,
    pub info: Option<SessionInfo>,
    pub running: bool,
    pub running_since: Option<i64>,
    pub last_activity: i64,
    pub outcome: Option<String>,
    pub retry: Option<u32>,
    pub retry_message: Option<String>,
    pub subagents_running: usize,
    pub subagents_total: usize,
    pub children: Vec<SessionInfo>,
    pub context_tokens: u64,
    pub context_limit: u64,
    pub unseen: bool,
    pub missing: bool,
}

impl Tracked {
    pub fn new(id: String, host: String) -> Self {
        Self {
            id,
            host,
            ..Default::default()
        }
    }

    pub fn title(&self) -> String {
        self.info
            .as_ref()
            .map(SessionInfo::display_title)
            .unwrap_or_else(|| self.id.clone())
    }
}

#[derive(Clone, Debug)]
pub struct Detail {
    pub id: String,
    pub host: String,
    pub info: Option<SessionInfo>,
    pub messages: Vec<Value>,
    pub permissions: Vec<PermissionReq>,
    pub forms: Vec<QuestionForm>,
    pub children: Vec<(SessionInfo, bool)>,
    pub streaming: String,
    pub streaming_reasoning: String,
    pub streaming_msg_id: Option<String>,
    pub loading: bool,
    pub error: Option<String>,
    pub needs_reload: bool,
    pub running: bool,
    pub running_since: Option<i64>,
    pub context_tokens: u64,
    pub context_limit: u64,
    pub missing: bool,
    /// Message éphémère (ex. tâche mise en arrière-plan), avec expiration.
    pub notice: Option<(String, i64)>,
    /// Dernier chargement du détail, pour espacer les rafraîchissements.
    pub last_loaded: Option<Instant>,
}

impl Detail {
    pub fn new(host: String, id: String) -> Self {
        Self {
            id,
            host,
            info: None,
            messages: Vec::new(),
            permissions: Vec::new(),
            forms: Vec::new(),
            children: Vec::new(),
            streaming: String::new(),
            streaming_reasoning: String::new(),
            streaming_msg_id: None,
            loading: true,
            error: None,
            needs_reload: false,
            running: false,
            running_since: None,
            context_tokens: 0,
            context_limit: 0,
            missing: false,
            notice: None,
            last_loaded: None,
        }
    }

    pub fn title(&self) -> String {
        self.info
            .as_ref()
            .map(SessionInfo::display_title)
            .unwrap_or_else(|| self.id.clone())
    }
}

#[derive(Clone, Debug, Default)]
pub struct DirListing {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<FsEntry>,
    pub loading: bool,
    pub error: Option<String>,
}

impl DirListing {
    pub fn from_listing(listing: FsListing) -> Self {
        Self {
            path: listing.path,
            parent: listing.parent,
            entries: listing.entries,
            loading: false,
            error: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct EnvironmentState {
    pub config: EnvironmentConfig,
    pub connected: bool,
    pub connecting: bool,
    /// Déconnexion volontaire : la reconnexion automatique est suspendue.
    pub paused: bool,
    pub error: Option<String>,
    pub catalog: Vec<SessionInfo>,
    pub catalog_loading: bool,
    pub catalog_error: Option<String>,
    pub models: Vec<ModelInfo>,
    pub default_model: Option<ModelInfo>,
    pub models_loading: bool,
    pub models_error: Option<String>,
    pub active: HashSet<String>,
    pub last_sync: i64,
    pub live: bool,
    pub service_url: String,
    pub usage: Option<UsageLimits>,
    pub usage_loading: bool,
    pub usage_error: Option<String>,
    pub usage_updated: i64,
}

#[derive(Default)]
pub struct Shared {
    pub environments: Vec<EnvironmentState>,
    pub tracked: Vec<Tracked>,
    pub model_meta: HashMap<String, ModelMeta>,
    pub parents: HashMap<String, String>,
    pub pending_permissions: HashMap<String, Vec<PermissionReq>>,
    pub pending_forms: HashMap<String, Vec<QuestionForm>>,
    pub detail: Option<Arc<Detail>>,
    pub now: i64,
    pub last_sync: i64,
    pub last_directory: Option<String>,
    pub dir_listing: Option<DirListing>,
    pub dir_env: String,
    pub dir_creating: bool,
    pub dir_created: Option<String>,
    pub create_pending: bool,
    pub create_error: Option<String>,
    pub created_session: Option<String>,
    pub last_sessions: HashMap<String, String>,
    pub theme_override: Option<String>,
    pub language: Language,
    pub notifications: bool,
    pub tray_enabled: bool,
}

pub struct TrackedFetch {
    pub info: Option<SessionInfo>,
    pub missing: bool,
    pub children: Vec<SessionInfo>,
    pub context_tokens: Option<u64>,
    pub permissions: Option<Vec<PermissionReq>>,
    pub forms: Option<Vec<QuestionForm>>,
}

pub struct DetailFetch {
    pub info: Option<SessionInfo>,
    pub messages: Vec<Value>,
    pub permissions: Vec<PermissionReq>,
    pub children: Vec<SessionInfo>,
    pub context_tokens: u64,
    pub context_limit: u64,
    pub forms: Vec<QuestionForm>,
}

impl Shared {
    pub fn model_meta_for(&self, info: &SessionInfo) -> Option<&ModelMeta> {
        let qualified = format!("{}/{}", info.provider_id, info.model_id);
        self.model_meta
            .get(&qualified)
            .or_else(|| self.model_meta.get(&info.model_id))
    }

    pub fn environment(&self, id: &str) -> Option<&EnvironmentState> {
        self.environments.iter().find(|env| env.config.id == id)
    }

    pub fn environment_mut(&mut self, id: &str) -> Option<&mut EnvironmentState> {
        self.environments.iter_mut().find(|env| env.config.id == id)
    }

    pub fn add_environment(&mut self, config: EnvironmentConfig) -> bool {
        if self
            .environments
            .iter()
            .any(|env| env.config.id == config.id)
        {
            return false;
        }
        self.environments.push(EnvironmentState {
            config,
            ..Default::default()
        });
        true
    }

    pub fn update_environment(&mut self, config: EnvironmentConfig) -> bool {
        if let Some(env) = self.environment_mut(&config.id) {
            env.config = config;
            env.error = None;
            true
        } else {
            self.add_environment(config)
        }
    }

    pub fn remove_environment(&mut self, id: &str) -> bool {
        if id == "local" {
            return false;
        }
        self.environments.retain(|env| env.config.id != id);
        let removed_ids: Vec<String> = self
            .tracked
            .iter()
            .filter(|tracked| tracked.host == id)
            .map(|tracked| tracked.id.clone())
            .collect();
        self.tracked.retain(|tracked| tracked.host != id);
        for session_id in removed_ids {
            self.pending_permissions.remove(&session_id);
            self.last_sessions
                .retain(|_, session| session != &session_id);
        }
        self.last_sessions.remove(id);
        if self.detail.as_ref().is_some_and(|detail| detail.host == id) {
            self.detail = None;
        }
        true
    }

    pub fn add_tracked(&mut self, id: String, host: String) -> bool {
        if id.trim().is_empty() || self.tracked.iter().any(|t| t.id == id) {
            return false;
        }
        let mut tracked = Tracked::new(id, host);
        tracked.context_limit = 0;
        self.tracked.push(tracked);
        true
    }

    /// Applique un nouveau titre sans attendre le prochain rafraîchissement.
    pub fn set_notice(&mut self, env_id: &str, id: &str, message: String) {
        if let Some(detail) = self.detail.as_mut()
            && detail.id == id
            && detail.host == env_id
        {
            let detail = Arc::make_mut(detail);
            detail.notice = Some((message, now_ms() + 6000));
        }
    }

    pub fn set_title(&mut self, env_id: &str, id: &str, title: &str) {
        if let Some(tracked) = self
            .tracked
            .iter_mut()
            .find(|t| t.id == id && t.host == env_id)
            && let Some(info) = &mut tracked.info
        {
            info.title = title.to_string();
        }
        if let Some(env) = self.environment_mut(env_id)
            && let Some(info) = env.catalog.iter_mut().find(|session| session.id == id)
        {
            info.title = title.to_string();
        }
        if let Some(detail) = self.detail.as_mut()
            && detail.id == id
            && detail.host == env_id
        {
            let detail = Arc::make_mut(detail);
            if let Some(info) = &mut detail.info {
                info.title = title.to_string();
            }
        }
    }

    /// Applique le modèle choisi sans attendre le prochain rafraîchissement.
    pub fn set_model(&mut self, env_id: &str, id: &str, model: &ModelRef) {
        let limit = self
            .model_meta
            .get(&format!("{}/{}", model.provider_id, model.id))
            .or_else(|| self.model_meta.get(&model.id))
            .map(|m| m.context_limit)
            .unwrap_or(0);

        if let Some(tracked) = self.tracked.iter_mut().find(|t| t.id == id) {
            if let Some(info) = &mut tracked.info {
                info.model_id = model.id.clone();
                info.provider_id = model.provider_id.clone();
            }
            tracked.context_limit = limit;
        }
        if let Some(detail) = self.detail.as_mut()
            && detail.id == id
            && detail.host == env_id
        {
            let detail = Arc::make_mut(detail);
            if let Some(info) = &mut detail.info {
                info.model_id = model.id.clone();
                info.provider_id = model.provider_id.clone();
            }
            detail.context_limit = limit;
            detail.needs_reload = true;
        }
    }

    /// Ajoute une session qui vient d'être créée et renseigne immédiatement
    /// sa carte avant le prochain rafraîchissement.
    pub fn add_created(&mut self, info: SessionInfo, host: String) {
        let id = info.id.clone();
        self.add_tracked(id.clone(), host);
        let limit = self
            .model_meta_for(&info)
            .map(|m| m.context_limit)
            .unwrap_or(0);
        if let Some(tracked) = self.tracked.iter_mut().find(|t| t.id == id) {
            tracked.last_activity = info.updated;
            tracked.context_limit = limit;
            tracked.info = Some(info);
            tracked.missing = false;
        }
        self.created_session = Some(id);
    }

    pub fn remove_tracked(&mut self, id: &str) {
        self.tracked.retain(|t| t.id != id);
        self.pending_permissions.remove(id);
        self.pending_forms.remove(id);
        self.last_sessions.retain(|_, session| session != id);
        if self.detail.as_ref().is_some_and(|d| d.id == id) {
            self.detail = None;
        }
    }

    pub fn tracked_ids(&self) -> Vec<String> {
        self.tracked.iter().map(|t| t.id.clone()).collect()
    }

    /// Remonte la chaîne des parents pour savoir si `session` appartient au
    /// sous-arbre de `ancestor` (sous-agents imbriqués inclus).
    pub fn is_descendant(&self, session: &str, ancestor: &str) -> bool {
        let mut current = session;
        for _ in 0..32 {
            let Some(parent) = self.parents.get(current) else {
                return false;
            };
            if parent == ancestor {
                return true;
            }
            current = parent;
        }
        false
    }

    /// Applique les données fraîchement récupérées pour une session suivie.
    pub fn apply_fetch(&mut self, env_id: &str, id: &str, fetch: TrackedFetch) {
        let active = self
            .environment(env_id)
            .map(|env| env.active.clone())
            .unwrap_or_default();
        let open = self
            .detail
            .as_ref()
            .is_some_and(|detail| detail.id == id && detail.host == env_id);
        if let Some(permissions) = &fetch.permissions {
            if permissions.is_empty() {
                self.pending_permissions.remove(id);
            } else {
                self.pending_permissions
                    .insert(id.to_string(), permissions.clone());
            }
        }
        if let Some(forms) = &fetch.forms {
            if forms.is_empty() {
                self.pending_forms.remove(id);
            } else {
                self.pending_forms.insert(id.to_string(), forms.clone());
            }
        }

        let children_with_status: Vec<(SessionInfo, bool)> = fetch
            .children
            .iter()
            .map(|c| (c.clone(), active.contains(&c.id)))
            .collect();
        let running = active.contains(id);
        let subagents_running = active
            .iter()
            .filter(|active_id| self.is_descendant(active_id, id))
            .count();
        let subagents_total = children_with_status.len();

        if let Some(detail) = self.detail.as_mut()
            && detail.id == id
            && detail.host == env_id
        {
            let detail = Arc::make_mut(detail);
            if let Some(permissions) = &fetch.permissions {
                detail.permissions = permissions.clone();
            }
            detail.children = children_with_status;
        }

        let limit = fetch
            .info
            .as_ref()
            .or_else(|| {
                self.tracked
                    .iter()
                    .find(|t| t.id == id)
                    .and_then(|t| t.info.as_ref())
            })
            .and_then(|info| self.model_meta_for(info))
            .map(|m| m.context_limit)
            .unwrap_or(0);

        let Some(tracked) = self.tracked.iter_mut().find(|t| t.id == id) else {
            return;
        };

        tracked.running = running;
        tracked.missing = fetch.missing;
        tracked.children = fetch.children.clone();
        tracked.subagents_total = subagents_total;
        tracked.subagents_running = subagents_running;
        if let Some(info) = &fetch.info {
            tracked.last_activity = info.updated;
            if running {
                tracked.running_since = info.busy.or(tracked.running_since).or(Some(info.updated));
                tracked.outcome = None;
            } else {
                tracked.running_since = None;
                if let Some(outcome) = &info.outcome {
                    tracked.outcome = Some(outcome.clone());
                }
            }
            tracked.info = Some(info.clone());
        }
        if !running {
            tracked.running_since = None;
        }
        if let Some(ctx) = fetch.context_tokens {
            tracked.context_tokens = ctx;
        }
        tracked.context_limit = limit;
        if open {
            tracked.unseen = false;
        }
    }

    pub fn apply_detail(&mut self, env_id: &str, id: &str, fetch: DetailFetch) {
        let active = self
            .environment(env_id)
            .map(|env| env.active.clone())
            .unwrap_or_default();
        let running = active.contains(id);
        let running_since = fetch.info.as_ref().and_then(|i| i.busy);
        let children: Vec<(SessionInfo, bool)> = fetch
            .children
            .into_iter()
            .map(|c| (c.clone(), active.contains(&c.id)))
            .collect();
        if let Some(detail) = self.detail.as_mut()
            && detail.id == id
            && detail.host == env_id
        {
            let detail = Arc::make_mut(detail);
            let stream_id = detail.streaming_msg_id.clone();
            let stream_is_committed = stream_id
                .as_ref()
                .map(|sid| {
                    fetch
                        .messages
                        .iter()
                        .any(|m| m["id"].as_str() == Some(sid.as_str()))
                })
                .unwrap_or(true);
            detail.info = fetch.info;
            detail.messages = fetch.messages;
            detail.permissions = fetch.permissions;
            detail.forms = fetch.forms;
            detail.children = children;
            detail.loading = false;
            detail.needs_reload = false;
            detail.error = None;
            detail.running = running;
            detail.running_since = running_since;
            detail.context_tokens = fetch.context_tokens;
            detail.context_limit = fetch.context_limit;
            detail.missing = false;
            if stream_is_committed {
                detail.streaming.clear();
                detail.streaming_reasoning.clear();
                detail.streaming_msg_id = None;
            }
        }
    }

    pub fn mark_missing(&mut self, env_id: &str, id: &str) {
        if let Some(t) = self
            .tracked
            .iter_mut()
            .find(|t| t.id == id && t.host == env_id)
        {
            t.missing = true;
            t.running = false;
        }
        self.pending_forms.remove(id);
        if let Some(d) = self.detail.as_mut()
            && d.id == id
            && d.host == env_id
        {
            let d = Arc::make_mut(d);
            d.missing = true;
            d.loading = false;
            d.running = false;
            d.error = Some("Cette session n'existe plus côté OpenCode.".into());
        }
    }

    pub fn set_running(
        &mut self,
        env_id: &str,
        id: &str,
        running: bool,
        ts: i64,
        outcome: Option<&str>,
    ) {
        if let Some(env) = self.environment_mut(env_id) {
            if running {
                env.active.insert(id.to_string());
            } else {
                env.active.remove(id);
            }
        }
        let open = self
            .detail
            .as_ref()
            .is_some_and(|detail| detail.id == id && detail.host == env_id);
        if let Some(t) = self.tracked.iter_mut().find(|t| t.id == id) {
            if running {
                if !t.running || t.running_since.is_none() {
                    t.running_since = Some(ts);
                }
                t.running = true;
                t.retry = None;
                t.retry_message = None;
                t.outcome = None;
                t.unseen = false;
                t.last_activity = ts;
                t.missing = false;
            } else {
                t.running = false;
                t.running_since = None;
                // La fin d'exécution est la dernière utilisation connue :
                // elle sert au tri des sessions de même statut.
                t.last_activity = t.last_activity.max(ts);
                if let Some(outcome) = outcome {
                    t.outcome = Some(outcome.to_string());
                }
                if !open {
                    t.unseen = true;
                }
            }
        }
        if let Some(d) = self.detail.as_mut()
            && d.id == id
            && d.host == env_id
        {
            let d = Arc::make_mut(d);
            d.running = running;
            if running {
                if d.running_since.is_none() {
                    d.running_since = Some(ts);
                }
            } else {
                d.running_since = None;
                d.needs_reload = true;
            }
        }
    }

    pub fn set_retry(&mut self, _env_id: &str, id: &str, attempt: u32, message: String) {
        if let Some(t) = self.tracked.iter_mut().find(|t| t.id == id) {
            t.retry = Some(attempt);
            t.retry_message = Some(message);
        }
    }

    pub fn set_active(&mut self, env_id: &str, active: Vec<String>) {
        if let Some(env) = self.environment_mut(env_id) {
            env.active = active.into_iter().collect();
        }
    }

    /// Nombre de demandes de permission en attente pour une session et tous
    /// ses sous-agents connus.
    pub fn pending_permission_count(&self, id: &str) -> usize {
        self.pending_permissions
            .iter()
            .filter(|(session_id, list)| {
                !list.is_empty()
                    && (session_id.as_str() == id || self.is_descendant(session_id, id))
            })
            .map(|(_, list)| list.len())
            .sum()
    }

    pub fn add_form(&mut self, form: QuestionForm) {
        let session_id = form.session_id.clone();
        let list = self.pending_forms.entry(session_id.clone()).or_default();
        if !list.iter().any(|item| item.id == form.id) {
            list.push(form.clone());
        }
        if let Some(detail) = self.detail.as_mut()
            && detail.id == session_id
            && !detail.forms.iter().any(|item| item.id == form.id)
        {
            Arc::make_mut(detail).forms.push(form);
        }
    }

    pub fn remove_form(&mut self, session_id: &str, form_id: &str) {
        let empty = if let Some(list) = self.pending_forms.get_mut(session_id) {
            list.retain(|form| form.id != form_id);
            list.is_empty()
        } else {
            false
        };
        if empty {
            self.pending_forms.remove(session_id);
        }
        if let Some(detail) = self.detail.as_mut()
            && detail.id == session_id
        {
            Arc::make_mut(detail)
                .forms
                .retain(|form| form.id != form_id);
        }
    }

    /// Nombre de formulaires/questions en attente pour une session et ses
    /// sous-agents connus.
    pub fn pending_question_count(&self, id: &str) -> usize {
        self.pending_forms
            .iter()
            .filter(|(session_id, forms)| {
                !forms.is_empty()
                    && (session_id.as_str() == id || self.is_descendant(session_id, id))
            })
            .map(|(_, forms)| forms.len())
            .sum()
    }

    pub fn refresh_detail_active(&mut self, env_id: &str) {
        let Some(detail) = self.detail.as_ref() else {
            return;
        };
        if detail.host != env_id {
            return;
        }
        let id = detail.id.clone();
        let active = self
            .environment(env_id)
            .map(|env| env.active.clone())
            .unwrap_or_default();
        let running = active.contains(&id);
        let child_status: Vec<bool> = detail
            .children
            .iter()
            .map(|(child, _)| active.contains(&child.id))
            .collect();
        if let Some(detail) = self.detail.as_mut() {
            let detail = Arc::make_mut(detail);
            detail.running = running;
            if running {
                if detail.running_since.is_none() {
                    detail.running_since = detail.info.as_ref().and_then(|i| i.busy);
                }
            } else {
                detail.running_since = None;
            }
            for ((_, active), value) in detail.children.iter_mut().zip(child_status) {
                *active = value;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracked_sessions_keep_their_host_and_last_session_cleanup() {
        let mut shared = Shared::default();
        shared.add_tracked("ses_local".into(), "local".into());
        shared.add_tracked("ses_remote".into(), "ssh://alice@host:22".into());
        shared
            .last_sessions
            .insert("local".into(), "ses_local".into());
        shared
            .last_sessions
            .insert("ssh://alice@host:22".into(), "ses_remote".into());

        assert_eq!(shared.tracked[0].host, "local");
        assert_eq!(shared.tracked[1].host, "ssh://alice@host:22");

        shared.remove_tracked("ses_local");
        assert_eq!(
            shared.last_sessions.get("local"),
            None,
            "la dernière session d'un hôte supprimé doit être oubliée"
        );
        assert_eq!(
            shared.last_sessions.get("ssh://alice@host:22"),
            Some(&"ses_remote".to_string())
        );
    }

    #[test]
    fn descendant_chain_is_detected() {
        let mut shared = Shared::default();
        shared.parents.insert("child".into(), "parent".into());
        shared.parents.insert("grandchild".into(), "child".into());

        assert!(shared.is_descendant("child", "parent"));
        assert!(shared.is_descendant("grandchild", "parent"));
        assert!(!shared.is_descendant("parent", "child"));
        assert!(!shared.is_descendant("parent", "parent"));
    }

    #[test]
    fn pending_questions_are_aggregated_and_removed() {
        let mut shared = Shared::default();
        shared.parents.insert("child".into(), "parent".into());
        let form = |id: &str, session: &str| QuestionForm {
            id: id.into(),
            session_id: session.into(),
            title: "Questions".into(),
            fields: Vec::new(),
        };
        shared.add_form(form("frm_p", "parent"));
        shared.add_form(form("frm_c", "child"));

        assert_eq!(shared.pending_question_count("parent"), 2);
        assert_eq!(shared.pending_question_count("child"), 1);

        shared.remove_form("child", "frm_c");
        assert_eq!(shared.pending_question_count("parent"), 1);
        assert_eq!(shared.pending_question_count("child"), 0);
    }

    #[test]
    fn pending_permissions_are_aggregated_for_the_subtree() {
        let mut shared = Shared::default();
        shared.parents.insert("child".into(), "parent".into());
        shared.pending_permissions.insert(
            "parent".into(),
            vec![PermissionReq {
                id: "p1".into(),
                action: "shell".into(),
                resources: vec![],
                message: None,
            }],
        );
        shared.pending_permissions.insert(
            "child".into(),
            vec![PermissionReq {
                id: "p2".into(),
                action: "edit".into(),
                resources: vec![],
                message: None,
            }],
        );

        assert_eq!(shared.pending_permission_count("parent"), 2);
        assert_eq!(shared.pending_permission_count("child"), 1);
    }
}
