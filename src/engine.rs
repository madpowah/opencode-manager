//! Moteur asynchrone : gestion de plusieurs environnements OpenCode (local et
//! distants), polling de l'état, écoute des flux SSE et application des
//! commandes envoyées par l'interface.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use futures_util::future::join_all;
use serde_json::Value;
use tokio::sync::mpsc::{self, UnboundedSender};
use tokio::task::JoinHandle;

use crate::api::{Api, ApiError};
use crate::config;
use crate::model::{
    ModelMeta, ModelRef, PermissionReq, QuestionForm, Tokens, context_from_messages, now_ms,
};
use crate::remote::{EnvironmentConfig, RemoteShell};
use crate::state::{Detail, DetailFetch, Shared, TrackedFetch};

pub enum Command {
    Retry(String),
    RefreshAll,
    RefreshCatalog(String),
    AddTrack {
        env: String,
        id: String,
    },
    RemoveTrack(String),
    Open {
        env: String,
        id: String,
    },
    CloseDetail,
    Send {
        env: String,
        id: String,
        text: String,
    },
    Interrupt {
        env: String,
        id: String,
    },
    Background {
        env: String,
        id: String,
    },
    ReplyPermission {
        env: String,
        session_id: String,
        request_id: String,
        decision: String,
    },
    ReplyForm {
        env: String,
        session_id: String,
        form_id: String,
        answer: Value,
    },
    CancelForm {
        env: String,
        session_id: String,
        form_id: String,
    },
    RefreshModels(String),
    RefreshUsage(String),
    ListDir {
        env: String,
        path: String,
    },
    CreateDir {
        env: String,
        path: String,
    },
    CreateSession {
        env: String,
        directory: String,
        model: Option<ModelRef>,
    },
    SetModel {
        env: String,
        session_id: String,
        model: ModelRef,
    },
    RenameSession {
        env: String,
        id: String,
        title: String,
    },
    AddEnvironment(EnvironmentConfig),
    RemoveEnvironment(String),
    ConnectEnvironment(String),
    DisconnectEnvironment(String),
    SaveConfig,
}

/// Ressources de connexion d'un environnement.
struct EnvRuntime {
    api: Option<Api>,
    tunnel: Option<JoinHandle<()>>,
    sse: Option<JoinHandle<()>>,
    shell: Option<RemoteShell>,
    last_connect_attempt: Instant,
    catalog_last: Instant,
    usage_last: Instant,
    tick_count: u64,
    attempt: u64,
    generation: u64,
    connecting: bool,
}

struct ConnectOutcome {
    env_id: String,
    generation: u64,
    api: Option<Api>,
    tunnel: Option<JoinHandle<()>>,
    shell: Option<RemoteShell>,
    label: Option<String>,
    error: Option<String>,
}

impl EnvRuntime {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            api: None,
            tunnel: None,
            sse: None,
            shell: None,
            last_connect_attempt: now - Duration::from_secs(30),
            catalog_last: now - Duration::from_secs(60),
            usage_last: now - Duration::from_secs(300),
            tick_count: 0,
            attempt: 0,
            generation: 0,
            connecting: false,
        }
    }

    fn abort_tasks(&mut self) {
        if let Some(task) = self.tunnel.take() {
            task.abort();
        }
        if let Some(task) = self.sse.take() {
            task.abort();
        }
        self.shell = None;
        self.api = None;
    }
}

pub fn start(shared: Arc<Mutex<Shared>>) -> UnboundedSender<Command> {
    let (tx, mut rx) = mpsc::unbounded_channel::<Command>();

    std::thread::Builder::new()
        .name("opencode-engine".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(4)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    eprintln!("[engine] impossible de créer le runtime tokio: {err}");
                    return;
                }
            };

            rt.block_on(async move {
                let cfg = config::load();
                let environments = cfg.normalized_environments();
                {
                    let mut sh = shared.lock().unwrap();
                    sh.last_directory = cfg.last_directory;
                    sh.language = cfg.language.unwrap_or_default();
                    sh.last_sessions = cfg.last_sessions;
                    sh.theme_override = cfg.theme_override;
                    sh.notifications = cfg.notifications.unwrap_or(true);
                    sh.tray_enabled = cfg.tray.unwrap_or(true);
                    for env in &environments {
                        sh.add_environment(env.clone());
                    }
                    for id in cfg.tracked {
                        let host = cfg
                            .tracked_hosts
                            .get(&id)
                            .cloned()
                            .unwrap_or_else(|| "local".to_string());
                        if sh.environments.iter().any(|env| env.config.id == host) {
                            sh.add_tracked(id, host);
                        }
                    }
                    crate::i18n::set_language(sh.language);
                }

                let mut runtimes: HashMap<String, EnvRuntime> = HashMap::new();
                for env in &environments {
                    runtimes.insert(env.id.clone(), EnvRuntime::new());
                }

                // Les connexions (local et SSH) sont lancées en parallèle pour
                // que l'interface reste réactive même si un hôte distant met
                // longtemps à répondre.
                let (connect_tx, mut connect_rx) = mpsc::unbounded_channel::<ConnectOutcome>();
                for env in &environments {
                    if let Some(runtime) = runtimes.get_mut(&env.id) {
                        start_connect(&shared, runtime, env, &connect_tx);
                    }
                }

                let mut slow = tokio::time::interval(Duration::from_millis(2000));
                slow.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                let mut fast = tokio::time::interval(Duration::from_millis(650));
                fast.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

                loop {
                    tokio::select! {
                        cmd = rx.recv() => {
                            let Some(cmd) = cmd else { break };
                            match cmd {
                                Command::Retry(env_id) => {
                                    if let Some(config) = environment_config(&shared, &env_id)
                                        && let Some(runtime) = runtimes.get_mut(&env_id)
                                    {
                                        start_connect(&shared, runtime, &config, &connect_tx);
                                    }
                                }
                                Command::RefreshAll => {
                                    let envs = environment_configs(&shared);
                                    for config in envs {
                                        let Some(runtime) = runtimes.get_mut(&config.id) else {
                                            continue;
                                        };
                                        let Some(api) = runtime.api.clone() else {
                                            continue;
                                        };
                                        if let Err(err) =
                                            refresh_tracked(&api, &shared, &config.id, true).await
                                        {
                                            reset_env(
                                                &shared,
                                                runtime,
                                                &config.id,
                                                crate::tr!(
                                                    "Connexion au service OpenCode perdue : {}",
                                                    err
                                                )
                                                .to_string(),
                                            );
                                        }
                                    }
                                }
                                Command::RefreshCatalog(env_id) => {
                                    if let Some(api) = api_for(&runtimes, &env_id) {
                                        refresh_catalog(&api, &shared, &env_id).await;
                                    }
                                }
                                Command::AddTrack { env, id } => {
                                    let added = {
                                        let mut sh = shared.lock().unwrap();
                                        sh.add_tracked(id.clone(), env.clone())
                                    };
                                    if added {
                                        persist(&shared);
                                        if let Some(api) = api_for(&runtimes, &env) {
                                            let _ = refresh_tracked(&api, &shared, &env, true).await;
                                        }
                                    }
                                }
                                Command::RemoveTrack(id) => {
                                    {
                                        let mut sh = shared.lock().unwrap();
                                        sh.remove_tracked(&id);
                                    }
                                    persist(&shared);
                                }
                                Command::Open { env, id } => {
                                    {
                                        let mut sh = shared.lock().unwrap();
                                        sh.detail = Some(Arc::new(Detail::new(env.clone(), id.clone())));
                                        if let Some(t) = sh
                                            .tracked
                                            .iter_mut()
                                            .find(|t| t.id == id && t.host == env)
                                        {
                                            t.unseen = false;
                                        }
                                        sh.last_sessions.insert(env.clone(), id.clone());
                                    }
                                    persist(&shared);
                                    if let Some(api) = api_for(&runtimes, &env) {
                                        if let Err(err) = load_detail(&api, &shared, &env, &id).await {
                                            set_detail_error(&shared, &env, &id, err.to_string());
                                        }
                                    } else {
                                        set_detail_error(
                                            &shared,
                                            &env,
                                            &id,
                                            crate::tr!("Environnement non connecté.").into(),
                                        );
                                    }
                                }
                                Command::CloseDetail => {
                                    shared.lock().unwrap().detail = None;
                                }
                                Command::Send { env, id, text } => {
                                    if let Some(api) = api_for(&runtimes, &env) {
                                        match api.send_prompt(&id, &text).await {
                                            Ok(_) => {
                                                let mut sh = shared.lock().unwrap();
                                                sh.set_running(&env, &id, true, now_ms(), None);
                                                if let Some(d) = sh.detail.as_mut()
                                                    && d.id == id
                                                    && d.host == env
                                                {
                                                    let d = Arc::make_mut(d);
                                                    d.error = None;
                                                    d.needs_reload = true;
                                                }
                                            }
                                            Err(err) => {
                                                set_detail_error(&shared, &env, &id, err.to_string())
                                            }
                                        }
                                    } else {
                                        set_detail_error(
                                            &shared,
                                            &env,
                                            &id,
                                            crate::tr!("Environnement non connecté.").into(),
                                        );
                                    }
                                }
                                Command::Interrupt { env, id } => {
                                    if let Some(api) = api_for(&runtimes, &env)
                                        && let Err(err) = api.interrupt(&id).await
                                    {
                                        set_detail_error(&shared, &env, &id, err.to_string());
                                    }
                                }
                                Command::Background { env, id } => {
                                    if let Some(api) = api_for(&runtimes, &env) {
                                        match api.background_session(&id).await {
                                            Ok(_) => {
                                                let mut sh = shared.lock().unwrap();
                                                sh.set_notice(
                                                    &env,
                                                    &id,
                                                    crate::tr!(
                                                        "Tâche envoyée en arrière-plan — la session continue."
                                                    )
                                                    .to_string(),
                                                );
                                                if let Some(d) = sh.detail.as_mut()
                                                    && d.id == id
                                                    && d.host == env
                                                {
                                                    Arc::make_mut(d).needs_reload = true;
                                                }
                                            }
                                            Err(err) => {
                                                set_detail_error(
                                                    &shared,
                                                    &env,
                                                    &id,
                                                    err.to_string(),
                                                )
                                            }
                                        }
                                    } else {
                                        set_detail_error(
                                            &shared,
                                            &env,
                                            &id,
                                            crate::tr!("Environnement non connecté.").into(),
                                        );
                                    }
                                }
                                Command::ReplyPermission {
                                    env,
                                    session_id,
                                    request_id,
                                    decision,
                                } => {
                                    if let Some(api) = api_for(&runtimes, &env) {
                                        match api
                                            .reply_permission(&session_id, &request_id, &decision)
                                            .await
                                        {
                                            Ok(_) => {
                                                let mut sh = shared.lock().unwrap();
                                                if let Some(list) =
                                                    sh.pending_permissions.get_mut(&session_id)
                                                {
                                                    list.retain(|p| p.id != request_id);
                                                }
                                                if let Some(d) = sh.detail.as_mut()
                                                    && d.id == session_id
                                                    && d.host == env
                                                {
                                                    let d = Arc::make_mut(d);
                                                    d.permissions.retain(|p| p.id != request_id);
                                                    d.needs_reload = true;
                                                }
                                            }
                                            Err(err) => {
                                                set_detail_error(&shared, &env, &session_id, err.to_string())
                                            }
                                        }
                                    } else {
                                        set_detail_error(
                                            &shared,
                                            &env,
                                            &session_id,
                                            crate::tr!("Environnement non connecté.").into(),
                                        );
                                    }
                                }
                                Command::ReplyForm {
                                    env,
                                    session_id,
                                    form_id,
                                    answer,
                                } => {
                                    if let Some(api) = api_for(&runtimes, &env) {
                                        match api
                                            .reply_form(&session_id, &form_id, &answer)
                                            .await
                                        {
                                            Ok(_) => {
                                                let mut sh = shared.lock().unwrap();
                                                sh.remove_form(&session_id, &form_id);
                                                if let Some(d) = sh.detail.as_mut()
                                                    && d.id == session_id
                                                    && d.host == env
                                                {
                                                    Arc::make_mut(d).needs_reload = true;
                                                }
                                            }
                                            Err(err) => {
                                                set_detail_error(
                                                    &shared,
                                                    &env,
                                                    &session_id,
                                                    err.to_string(),
                                                )
                                            }
                                        }
                                    } else {
                                        set_detail_error(
                                            &shared,
                                            &env,
                                            &session_id,
                                            crate::tr!("Environnement non connecté.").into(),
                                        );
                                    }
                                }
                                Command::CancelForm {
                                    env,
                                    session_id,
                                    form_id,
                                } => {
                                    if let Some(api) = api_for(&runtimes, &env) {
                                        match api.cancel_form(&session_id, &form_id).await {
                                            Ok(_) => {
                                                let mut sh = shared.lock().unwrap();
                                                sh.remove_form(&session_id, &form_id);
                                                if let Some(d) = sh.detail.as_mut()
                                                    && d.id == session_id
                                                    && d.host == env
                                                {
                                                    Arc::make_mut(d).needs_reload = true;
                                                }
                                            }
                                            Err(err) => {
                                                set_detail_error(
                                                    &shared,
                                                    &env,
                                                    &session_id,
                                                    err.to_string(),
                                                )
                                            }
                                        }
                                    } else {
                                        set_detail_error(
                                            &shared,
                                            &env,
                                            &session_id,
                                            crate::tr!("Environnement non connecté.").into(),
                                        );
                                    }
                                }
                                Command::RefreshModels(env_id) => {
                                    if let Some(api) = api_for(&runtimes, &env_id) {
                                        load_models(&api, &shared, &env_id).await;
                                    }
                                }
                                Command::RefreshUsage(env_id) => {
                                    if let Some(api) = api_for(&runtimes, &env_id) {
                                        load_usage(&api, &shared, &env_id).await;
                                    }
                                }
                                Command::ListDir { env, path } => {
                                    if let Some(api) = api_for(&runtimes, &env) {
                                        list_dir(&api, &shared, &env, &path).await;
                                    } else {
                                        let mut sh = shared.lock().unwrap();
                                        sh.dir_env = env.clone();
                                        sh.dir_listing = Some(crate::state::DirListing {
                                            path: path.clone(),
                                            parent: std::path::Path::new(&path)
                                                .parent()
                                                .map(|p| p.to_string_lossy().to_string()),
                                            entries: Vec::new(),
                                            loading: false,
                                            error: Some(
                                                crate::tr!("Environnement non connecté.").to_string(),
                                            ),
                                        });
                                    }
                                }
                                Command::CreateDir { env, path } => {
                                    {
                                        let mut sh = shared.lock().unwrap();
                                        sh.dir_creating = true;
                                        sh.dir_env = env.clone();
                                        sh.dir_listing = Some(crate::state::DirListing {
                                            path: path.clone(),
                                            parent: std::path::Path::new(&path)
                                                .parent()
                                                .map(|p| p.to_string_lossy().to_string()),
                                            entries: Vec::new(),
                                            loading: true,
                                            error: None,
                                        });
                                    }
                                    let result = if env == "local" {
                                        std::fs::create_dir_all(&path)
                                            .map(|_| ())
                                            .map_err(|err| err.to_string())
                                    } else {
                                        let shell = runtimes
                                            .get(&env)
                                            .and_then(|runtime| runtime.shell.clone());
                                        match shell {
                                            Some(shell) => shell
                                                .ensure_dir(&path)
                                                .await
                                                .map(|_| ())
                                                .map_err(|err| err.to_string()),
                                            None => Err(crate::tr!(
                                                "Environnement non connecté."
                                            )
                                            .to_string()),
                                        }
                                    };
                                    {
                                        let mut sh = shared.lock().unwrap();
                                        sh.dir_creating = false;
                                        match result {
                                            Ok(_) => {
                                                sh.dir_created = Some(path.clone());
                                                if let Some(listing) = sh.dir_listing.as_mut() {
                                                    listing.loading = false;
                                                    listing.error = None;
                                                }
                                            }
                                            Err(err) => {
                                                if let Some(listing) = sh.dir_listing.as_mut() {
                                                    listing.loading = false;
                                                    listing.error = Some(err);
                                                }
                                            }
                                        }
                                    }
                                }
                                Command::CreateSession { env, directory, model } => {
                                    if let Some(api) = api_for(&runtimes, &env) {
                                        {
                                            let mut sh = shared.lock().unwrap();
                                            sh.create_pending = true;
                                            sh.create_error = None;
                                        }
                                        // « Défaut OpenCode » : résoudre le modèle
                                        // effectif du projet pour que la session
                                        // affiche immédiatement le bon modèle.
                                        let requested_model = match model.clone() {
                                            Some(model) => Some(model),
                                            None => {
                                                let project = api
                                                    .default_model_for(&directory)
                                                    .await
                                                    .ok()
                                                    .flatten();
                                                project.or_else(|| {
                                                    let sh = shared.lock().unwrap();
                                                    sh.environment(&env)
                                                        .and_then(|env| {
                                                            env.default_model.as_ref()
                                                        })
                                                        .map(|model| model.model_ref())
                                                })
                                            }
                                        };
                                        match api
                                            .create_session(&directory, requested_model.as_ref())
                                            .await
                                        {
                                            Ok(mut info) => {
                                                if info.model_id.is_empty()
                                                    && let Some(model) = &requested_model
                                                {
                                                    info.model_id = model.id.clone();
                                                    info.provider_id =
                                                        model.provider_id.clone();
                                                }
                                                let id = info.id.clone();
                                                {
                                                    let mut sh = shared.lock().unwrap();
                                                    sh.create_pending = false;
                                                    sh.create_error = None;
                                                    sh.last_directory = Some(directory.clone());
                                                    sh.add_created(info, env.clone());
                                                    sh.detail = Some(Arc::new(Detail::new(
                                                        env.clone(),
                                                        id.clone(),
                                                    )));
                                                }
                                                persist(&shared);
                                                let _ = refresh_tracked(&api, &shared, &env, true).await;
                                                if let Err(err) =
                                                    load_detail(&api, &shared, &env, &id).await
                                                {
                                                    set_detail_error(
                                                        &shared,
                                                        &env,
                                                        &id,
                                                        err.to_string(),
                                                    );
                                                }
                                            }
                                            Err(err) => {
                                                let mut sh = shared.lock().unwrap();
                                                sh.create_pending = false;
                                                sh.create_error = Some(err.to_string());
                                            }
                                        }
                                    } else {
                                        let mut sh = shared.lock().unwrap();
                                        sh.create_pending = false;
                                        sh.create_error = Some(
                                            crate::tr!("Environnement non connecté.").to_string(),
                                        );
                                    }
                                }
                                Command::SetModel { env, session_id, model } => {
                                    if let Some(api) = api_for(&runtimes, &env) {
                                        match api.set_session_model(&session_id, &model).await {
                                            Ok(_) => {
                                                shared
                                                    .lock()
                                                    .unwrap()
                                                    .set_model(&env, &session_id, &model);
                                            }
                                            Err(err) => set_detail_error(
                                                &shared,
                                                &env,
                                                &session_id,
                                                err.to_string(),
                                            ),
                                        }
                                    } else {
                                        set_detail_error(
                                            &shared,
                                            &env,
                                            &session_id,
                                            crate::tr!("Environnement non connecté.").into(),
                                        );
                                    }
                                }
                                Command::RenameSession { env, id, title } => {
                                    let shell = runtimes
                                        .get(&env)
                                        .and_then(|runtime| runtime.shell.clone());
                                    if let Some(api) = api_for(&runtimes, &env) {
                                        match rename_session_resilient(
                                            &api, shell, &env, &id, &title,
                                        )
                                        .await
                                        {
                                            Ok(_) => {
                                                shared
                                                    .lock()
                                                    .unwrap()
                                                    .set_title(&env, &id, &title);
                                            }
                                            Err(err) => {
                                                set_detail_error(
                                                    &shared,
                                                    &env,
                                                    &id,
                                                    err.to_string(),
                                                )
                                            }
                                        }
                                    } else {
                                        set_detail_error(
                                            &shared,
                                            &env,
                                            &id,
                                            crate::tr!("Environnement non connecté.").into(),
                                        );
                                    }
                                }
                                Command::AddEnvironment(config) => {
                                    let env_id = config.id.clone();
                                    {
                                        let mut sh = shared.lock().unwrap();
                                        sh.update_environment(config.clone());
                                    }
                                    runtimes.entry(env_id.clone()).or_insert_with(EnvRuntime::new);
                                    persist(&shared);
                                    if let Some(runtime) = runtimes.get_mut(&env_id) {
                                        start_connect(&shared, runtime, &config, &connect_tx);
                                    }
                                }
                                Command::RemoveEnvironment(env_id) => {
                                    if let Some(mut runtime) = runtimes.remove(&env_id) {
                                        runtime.abort_tasks();
                                    }
                                    {
                                        let mut sh = shared.lock().unwrap();
                                        sh.remove_environment(&env_id);
                                    }
                                    persist(&shared);
                                }
                                Command::ConnectEnvironment(env_id) => {
                                    if let Some(config) = environment_config(&shared, &env_id) {
                                        let runtime = runtimes
                                            .entry(env_id.clone())
                                            .or_insert_with(EnvRuntime::new);
                                        start_connect(&shared, runtime, &config, &connect_tx);
                                    }
                                }
                                Command::DisconnectEnvironment(env_id) => {
                                    if let Some(runtime) = runtimes.get_mut(&env_id) {
                                        runtime.abort_tasks();
                                    }
                                    if let Some(env) = shared
                                        .lock()
                                        .unwrap()
                                        .environment_mut(&env_id)
                                    {
                                        env.connected = false;
                                        env.connecting = false;
                                        env.live = false;
                                        env.error = None;
                                    }
                                }
                                Command::SaveConfig => {
                                    persist(&shared);
                                }
                            }
                        }

                        outcome = connect_rx.recv() => {
                            let Some(outcome) = outcome else {
                                continue;
                            };
                            let env_id = outcome.env_id.clone();
                            let generation = outcome.generation;
                            let Some(runtime) = runtimes.get_mut(&env_id) else {
                                if let Some(task) = outcome.tunnel {
                                    task.abort();
                                }
                                continue;
                            };
                            if runtime.attempt != generation {
                                if let Some(task) = outcome.tunnel {
                                    task.abort();
                                }
                                continue;
                            }
                            if let Some(api) = apply_connect_outcome(&shared, runtime, outcome) {
                                load_models(&api, &shared, &env_id).await;
                                let _ = refresh_tracked(&api, &shared, &env_id, true).await;
                                refresh_catalog(&api, &shared, &env_id).await;
                                load_usage(&api, &shared, &env_id).await;
                                runtime.catalog_last = Instant::now();
                                runtime.usage_last = Instant::now();
                            }
                        }

                        _ = slow.tick() => {
                            let envs = environment_configs(&shared);
                            for config in envs {
                                let runtime = runtimes
                                    .entry(config.id.clone())
                                    .or_insert_with(EnvRuntime::new);

                                if runtime.tunnel.as_ref().is_some_and(|task| task.is_finished()) {
                                    reset_env(
                                        &shared,
                                        runtime,
                                        &config.id,
                                        crate::tr!("Tunnel SSH interrompu.").to_string(),
                                    );
                                }

                                let paused = shared
                                    .lock()
                                    .unwrap()
                                    .environment(&config.id)
                                    .map(|env| env.paused)
                                    .unwrap_or(false);
                                // Le local se reconnecte tout seul. Un distant en
                                // erreur attend une action explicite (bouton
                                // Réessayer) pour ne pas marteler le serveur.
                                let auto_retry = !paused
                                    && (config.remote.is_none()
                                        || shared
                                            .lock()
                                            .unwrap()
                                            .environment(&config.id)
                                            .is_some_and(|env| env.error.is_none()));
                                if runtime.api.is_none()
                                    && !runtime.connecting
                                    && auto_retry
                                    && runtime.last_connect_attempt.elapsed() >= Duration::from_secs(5)
                                {
                                    start_connect(&shared, runtime, &config, &connect_tx);
                                }

                                let Some(api) = runtime.api.clone() else {
                                    continue;
                                };
                                runtime.tick_count += 1;
                                let heavy = runtime.tick_count.is_multiple_of(3);
                                if let Err(err) =
                                    refresh_tracked(&api, &shared, &config.id, heavy).await
                                {
                                    eprintln!(
                                        "[engine] rafraîchissement {} impossible: {err}",
                                        config.id
                                    );
                                    reset_env(
                                        &shared,
                                        runtime,
                                        &config.id,
                                        crate::tr!(
                                            "Connexion au service OpenCode perdue : {}",
                                            err
                                        )
                                        .to_string(),
                                    );
                                    continue;
                                }
                                if runtime.catalog_last.elapsed() > Duration::from_secs(20) {
                                    refresh_catalog(&api, &shared, &config.id).await;
                                    runtime.catalog_last = Instant::now();
                                }
                                if runtime.tick_count.is_multiple_of(30) {
                                    load_models(&api, &shared, &config.id).await;
                                }
                                if runtime.usage_last.elapsed() > Duration::from_secs(60) {
                                    load_usage(&api, &shared, &config.id).await;
                                    runtime.usage_last = Instant::now();
                                }
                            }
                        }

                        _ = fast.tick() => {
                            let envs = environment_configs(&shared);
                            for config in envs {
                                let Some(runtime) = runtimes.get_mut(&config.id) else {
                                    continue;
                                };
                                let Some(api) = runtime.api.clone() else {
                                    continue;
                                };
                                let due = {
                                    let sh = shared.lock().unwrap();
                                    match sh.detail.as_ref() {
                                        Some(d) if d.host == config.id => {
                                            let elapsed = d
                                                .last_loaded
                                                .map(|last| last.elapsed())
                                                .unwrap_or(Duration::from_secs(10));
                                            let wants = d.needs_reload
                                                || (d.running && elapsed > Duration::from_millis(800))
                                                || elapsed > Duration::from_secs(3);
                                            wants.then(|| d.id.clone())
                                        }
                                        _ => None,
                                    }
                                };
                                if let Some(id) = due
                                    && let Err(err) =
                                        load_detail(&api, &shared, &config.id, &id).await
                                {
                                    if err.status == Some(404) {
                                        shared.lock().unwrap().mark_missing(&config.id, &id);
                                    } else {
                                        set_detail_error(
                                            &shared,
                                            &config.id,
                                            &id,
                                            err.to_string(),
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            });
        })
        .expect("spawn du thread moteur");

    tx
}

/// Renomme une session même si son répertoire de projet a été supprimé.
///
/// OpenCode résout la session via son répertoire. Pour les sessions de workers
/// temporaires (souvent en SSH), le répertoire n'existe plus et l'API renvoie
/// `LocationNotFoundError`. On recrée alors le répertoire le temps du
/// renommage, puis on le retire s'il est resté vide.
pub(crate) async fn rename_session_resilient(
    api: &Api,
    shell: Option<RemoteShell>,
    env_id: &str,
    id: &str,
    title: &str,
) -> Result<(), ApiError> {
    match api.rename_session(id, title).await {
        Ok(_) => return Ok(()),
        Err(err) if err.status == Some(404) => {}
        Err(err) => return Err(err),
    }

    let directory = api
        .get_session(id)
        .await
        .ok()
        .flatten()
        .map(|info| info.directory)
        .filter(|directory| !directory.trim().is_empty());

    let mut created_remote = false;
    let mut created_local = false;
    if let Some(directory) = &directory {
        if let Some(shell) = &shell {
            created_remote = shell.ensure_dir(directory).await.unwrap_or(false);
        } else if env_id == "local" && !std::path::Path::new(directory).exists() {
            created_local = std::fs::create_dir_all(directory).is_ok();
        }
    }

    let result = api.rename_session(id, title).await;
    if let Some(directory) = &directory {
        if created_remote && let Some(shell) = &shell {
            shell.remove_dir_if_empty(directory).await;
        }
        if created_local {
            let _ = std::fs::remove_dir(directory);
        }
    }
    result.map(|_| ())
}

fn environment_configs(shared: &Arc<Mutex<Shared>>) -> Vec<EnvironmentConfig> {
    shared
        .lock()
        .unwrap()
        .environments
        .iter()
        .map(|env| env.config.clone())
        .collect()
}

fn environment_config(shared: &Arc<Mutex<Shared>>, id: &str) -> Option<EnvironmentConfig> {
    shared
        .lock()
        .unwrap()
        .environment(id)
        .map(|env| env.config.clone())
}

fn api_for(runtimes: &HashMap<String, EnvRuntime>, env_id: &str) -> Option<Api> {
    runtimes.get(env_id).and_then(|runtime| runtime.api.clone())
}

fn start_connect(
    shared: &Arc<Mutex<Shared>>,
    runtime: &mut EnvRuntime,
    config: &EnvironmentConfig,
    tx: &UnboundedSender<ConnectOutcome>,
) {
    runtime.abort_tasks();
    runtime.attempt = runtime.attempt.wrapping_add(1);
    runtime.generation = runtime.attempt;
    runtime.connecting = true;
    runtime.last_connect_attempt = Instant::now();
    {
        let mut sh = shared.lock().unwrap();
        if let Some(env) = sh.environment_mut(&config.id) {
            env.connected = false;
            env.connecting = true;
            env.paused = false;
            env.live = false;
            env.error = None;
            env.service_url.clear();
        }
    }

    let generation = runtime.generation;
    let env_id = config.id.clone();
    let config = config.clone();
    let tx = tx.clone();
    tokio::spawn(async move {
        let mut tunnel: Option<JoinHandle<()>> = None;
        let mut shell: Option<RemoteShell> = None;
        let mut label = None;
        let result = match &config.remote {
            None => Api::discover(),
            Some(remote) => match crate::remote::connect(remote).await {
                Ok(conn) => {
                    eprintln!("[ssh] tunnel {} vers {}", conn.label, conn.service_url);
                    tunnel = Some(conn.tunnel);
                    shell = Some(conn.shell);
                    label = Some(conn.label);
                    Ok(conn.api)
                }
                Err(err) => Err(ApiError {
                    status: None,
                    message: format!("{err:#}"),
                }),
            },
        };

        let outcome = match result {
            Ok(api) => match api.health().await {
                Ok(_) => ConnectOutcome {
                    env_id,
                    generation,
                    api: Some(api),
                    tunnel,
                    shell,
                    label,
                    error: None,
                },
                Err(err) => {
                    if let Some(task) = &tunnel {
                        task.abort();
                    }
                    ConnectOutcome {
                        env_id,
                        generation,
                        api: None,
                        tunnel: None,
                        shell: None,
                        label: None,
                        error: Some(err.to_string()),
                    }
                }
            },
            Err(err) => ConnectOutcome {
                env_id,
                generation,
                api: None,
                tunnel: None,
                shell: None,
                label: None,
                error: Some(err.to_string()),
            },
        };
        let _ = tx.send(outcome);
    });
}

fn apply_connect_outcome(
    shared: &Arc<Mutex<Shared>>,
    runtime: &mut EnvRuntime,
    outcome: ConnectOutcome,
) -> Option<Api> {
    runtime.connecting = false;
    match outcome.api {
        Some(api) => {
            runtime.tunnel = outcome.tunnel;
            runtime.shell = outcome.shell;
            runtime.api = Some(api.clone());
            runtime.sse = Some(spawn_sse(
                shared.clone(),
                outcome.env_id.clone(),
                api.clone(),
            ));
            {
                let mut sh = shared.lock().unwrap();
                if let Some(env) = sh.environment_mut(&outcome.env_id) {
                    env.connected = true;
                    env.connecting = false;
                    env.paused = false;
                    env.error = None;
                    env.service_url = api.base.clone();
                }
                sh.now = now_ms();
            }
            if let Some(label) = outcome.label {
                eprintln!("[ssh] connecté à {label}");
            }
            Some(api)
        }
        None => {
            runtime.abort_tasks();
            {
                let mut sh = shared.lock().unwrap();
                if let Some(env) = sh.environment_mut(&outcome.env_id) {
                    env.connected = false;
                    env.connecting = false;
                    env.live = false;
                    env.error = outcome.error;
                }
            }
            None
        }
    }
}

fn reset_env(shared: &Arc<Mutex<Shared>>, runtime: &mut EnvRuntime, env_id: &str, message: String) {
    runtime.abort_tasks();
    runtime.last_connect_attempt = Instant::now();
    {
        let mut sh = shared.lock().unwrap();
        if let Some(env) = sh.environment_mut(env_id) {
            env.connected = false;
            env.connecting = false;
            env.live = false;
            env.error = Some(message);
        }
    }
}

fn set_detail_error(shared: &Arc<Mutex<Shared>>, env_id: &str, id: &str, message: String) {
    let mut sh = shared.lock().unwrap();
    if let Some(d) = sh.detail.as_mut()
        && d.id == id
        && d.host == env_id
    {
        let d = Arc::make_mut(d);
        d.loading = false;
        d.error = Some(message);
    }
}

fn persist(shared: &Arc<Mutex<Shared>>) {
    let (
        tracked,
        tracked_hosts,
        last_sessions,
        last_directory,
        language,
        environments,
        theme_override,
        notifications,
        tray,
    ) = {
        let sh = shared.lock().unwrap();
        (
            sh.tracked_ids(),
            sh.tracked
                .iter()
                .map(|t| (t.id.clone(), t.host.clone()))
                .collect(),
            sh.last_sessions.clone(),
            sh.last_directory.clone(),
            sh.language,
            sh.environments
                .iter()
                .map(|env| env.config.clone())
                .collect(),
            sh.theme_override.clone(),
            sh.notifications,
            sh.tray_enabled,
        )
    };
    let cfg = config::Config {
        tracked,
        tracked_hosts,
        last_sessions,
        last_directory,
        language: Some(language),
        environments,
        connection: None,
        last_remote: None,
        theme_override,
        notifications: Some(notifications),
        tray: Some(tray),
    };
    config::save(&cfg);
}

async fn load_models(api: &Api, shared: &Arc<Mutex<Shared>>, env_id: &str) {
    {
        let mut sh = shared.lock().unwrap();
        if let Some(env) = sh.environment_mut(env_id) {
            env.models_loading = true;
        }
    }
    let models = api.list_models().await;
    let default = api.default_model().await.ok().flatten();
    let mut sh = shared.lock().unwrap();
    let Some(env) = sh.environment_mut(env_id) else {
        return;
    };
    env.models_loading = false;
    match models {
        Ok(list) => {
            for model in &list {
                let info = ModelMeta {
                    context_limit: model.context_limit,
                };
                sh.model_meta.insert(model.id.clone(), info.clone());
                if !model.provider_id.is_empty() {
                    sh.model_meta
                        .insert(format!("{}/{}", model.provider_id, model.id), info);
                }
            }
            if let Some(env) = sh.environment_mut(env_id) {
                env.models = list;
                env.models_error = None;
            }
        }
        Err(err) => {
            if let Some(env) = sh.environment_mut(env_id) {
                env.models_error = Some(err.to_string());
            }
        }
    }
    if default.is_some()
        && let Some(env) = sh.environment_mut(env_id)
    {
        env.default_model = default;
    }
}

async fn load_usage(api: &Api, shared: &Arc<Mutex<Shared>>, env_id: &str) {
    {
        let mut sh = shared.lock().unwrap();
        if let Some(env) = sh.environment_mut(env_id) {
            env.usage_loading = true;
        }
    }
    let direct = if env_id == "local" {
        crate::usage::fetch_direct().await
    } else {
        Ok(None)
    };
    let result = match direct {
        Ok(Some(limits)) => Ok(Some(limits)),
        other => {
            let local = api.usage_limits().await;
            match local {
                Ok(Some(limits)) => Ok(Some(limits)),
                Ok(None) => match other {
                    Err(err) => Err(crate::api::ApiError {
                        status: None,
                        message: err,
                    }),
                    _ => Ok(None),
                },
                Err(err) => Err(err),
            }
        }
    };
    let mut sh = shared.lock().unwrap();
    let Some(env) = sh.environment_mut(env_id) else {
        return;
    };
    env.usage_loading = false;
    match result {
        Ok(limits) => {
            env.usage = limits;
            env.usage_error = None;
            env.usage_updated = now_ms();
        }
        Err(err) if err.status == Some(404) => {
            env.usage = None;
            env.usage_error = None;
        }
        Err(err) => {
            env.usage_error = Some(err.to_string());
        }
    }
}

async fn list_dir(api: &Api, shared: &Arc<Mutex<Shared>>, env_id: &str, path: &str) {
    {
        let mut sh = shared.lock().unwrap();
        let parent = std::path::Path::new(path)
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .filter(|p| p != path);
        sh.dir_env = env_id.to_string();
        sh.dir_listing = Some(crate::state::DirListing {
            path: path.to_string(),
            parent,
            entries: Vec::new(),
            loading: true,
            error: None,
        });
    }
    match api.fs_list(path).await {
        Ok(listing) => {
            shared.lock().unwrap().dir_listing =
                Some(crate::state::DirListing::from_listing(listing));
        }
        Err(err) => {
            let mut sh = shared.lock().unwrap();
            if let Some(listing) = sh.dir_listing.as_mut() {
                listing.loading = false;
                listing.error = Some(err.to_string());
            }
        }
    }
}

async fn refresh_catalog(api: &Api, shared: &Arc<Mutex<Shared>>, env_id: &str) {
    {
        let mut sh = shared.lock().unwrap();
        if let Some(env) = sh.environment_mut(env_id) {
            env.catalog_loading = true;
        }
    }
    match api.list_sessions(500).await {
        Ok(list) => {
            let mut sh = shared.lock().unwrap();
            if let Some(env) = sh.environment_mut(env_id) {
                env.catalog = list;
                env.catalog_loading = false;
                env.catalog_error = None;
            }
        }
        Err(err) => {
            let mut sh = shared.lock().unwrap();
            if let Some(env) = sh.environment_mut(env_id) {
                env.catalog_loading = false;
                env.catalog_error = Some(err.to_string());
            }
        }
    }
}

async fn refresh_tracked(
    api: &Api,
    shared: &Arc<Mutex<Shared>>,
    env_id: &str,
    heavy: bool,
) -> Result<(), ApiError> {
    let active = api.active_sessions().await?;
    let ids: Vec<String> = {
        let sh = shared.lock().unwrap();
        sh.tracked
            .iter()
            .filter(|t| t.host == env_id)
            .map(|t| t.id.clone())
            .collect()
    };

    let fetches = join_all(ids.into_iter().map(|id| async move {
        let info_result = api.get_session(&id).await;
        let (info, missing) = match info_result {
            Ok(Some(info)) => (Some(info), false),
            Ok(None) => (None, true),
            Err(_) => (None, false),
        };
        let children = api.children(&id).await.unwrap_or_default();
        let context_tokens = if heavy {
            api.last_assistant_context(&id).await.ok().flatten()
        } else {
            None
        };
        let permissions = if heavy {
            api.permissions(&id).await.ok()
        } else {
            None
        };
        let forms = if heavy {
            api.list_forms(&id).await.ok()
        } else {
            None
        };
        (
            id,
            TrackedFetch {
                info,
                missing,
                children,
                context_tokens,
                permissions,
                forms,
            },
        )
    }))
    .await;

    let mut sh = shared.lock().unwrap();
    let catalog_parents: Vec<(String, String)> = sh
        .environment(env_id)
        .map(|env| {
            env.catalog
                .iter()
                .filter_map(|s| s.parent_id.clone().map(|p| (s.id.clone(), p)))
                .collect()
        })
        .unwrap_or_default();
    for (id, parent) in catalog_parents {
        sh.parents.insert(id, parent);
    }
    for (parent_id, fetch) in &fetches {
        for child in &fetch.children {
            sh.parents.insert(child.id.clone(), parent_id.clone());
        }
    }

    let now = now_ms();
    sh.now = now;
    sh.last_sync = now;
    sh.set_active(env_id, active);
    if let Some(env) = sh.environment_mut(env_id) {
        env.connected = true;
        env.connecting = false;
        env.error = None;
        env.last_sync = now;
    }
    sh.refresh_detail_active(env_id);
    for (id, fetch) in fetches {
        sh.apply_fetch(env_id, &id, fetch);
    }
    Ok(())
}

async fn load_detail(
    api: &Api,
    shared: &Arc<Mutex<Shared>>,
    env_id: &str,
    id: &str,
) -> Result<(), ApiError> {
    let info = match api.get_session(id).await? {
        Some(info) => info,
        None => {
            shared.lock().unwrap().mark_missing(env_id, id);
            return Ok(());
        }
    };
    let messages = api.messages(id, 150).await?;
    let permissions = api.permissions(id).await.unwrap_or_default();
    let forms = api.list_forms(id).await.unwrap_or_default();
    let children = api.children(id).await.unwrap_or_default();
    let context_tokens = context_from_messages(&messages);
    let context_limit = {
        let sh = shared.lock().unwrap();
        sh.model_meta_for(&info)
            .map(|m| m.context_limit)
            .unwrap_or(0)
    };
    let mut sh = shared.lock().unwrap();
    sh.now = now_ms();
    sh.apply_detail(
        env_id,
        id,
        DetailFetch {
            info: Some(info),
            messages,
            permissions,
            children,
            context_tokens,
            context_limit,
            forms,
        },
    );
    if let Some(detail) = sh.detail.as_mut()
        && detail.id == id
        && detail.host == env_id
    {
        Arc::make_mut(detail).last_loaded = Some(Instant::now());
    }
    Ok(())
}

fn spawn_sse(shared: Arc<Mutex<Shared>>, env_id: String, api: Api) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            match api.events().await {
                Ok(resp) => {
                    if let Some(env) = shared.lock().unwrap().environment_mut(&env_id) {
                        env.live = true;
                    }
                    if let Err(err) = consume_events(resp, &shared, &env_id).await {
                        eprintln!("[sse] flux interrompu ({}): {err}", env_id);
                    }
                    if let Some(env) = shared.lock().unwrap().environment_mut(&env_id) {
                        env.live = false;
                    }
                }
                Err(err) => {
                    if let Some(env) = shared.lock().unwrap().environment_mut(&env_id) {
                        env.live = false;
                    }
                    eprintln!("[sse] connexion impossible ({}): {err}", env_id);
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    })
}

async fn consume_events(
    resp: reqwest::Response,
    shared: &Arc<Mutex<Shared>>,
    env_id: &str,
) -> Result<(), reqwest::Error> {
    let mut stream = resp.bytes_stream();
    let mut buffer: Vec<u8> = Vec::new();
    let mut data_lines: Vec<String> = Vec::new();

    loop {
        let Some(chunk) = stream.next().await else {
            break;
        };
        let chunk = chunk?;
        buffer.extend_from_slice(&chunk);
        while let Some(pos) = buffer.iter().position(|&b| b == b'\n') {
            let raw: Vec<u8> = buffer.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&raw);
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                if !data_lines.is_empty() {
                    let payload = data_lines.join("\n");
                    data_lines.clear();
                    if let Ok(value) = serde_json::from_str::<Value>(&payload) {
                        handle_event(shared, env_id, &value);
                    }
                }
            } else if let Some(rest) = line.strip_prefix("data:") {
                data_lines.push(rest.trim_start().to_string());
            }
        }
    }
    Ok(())
}

fn handle_event(shared: &Arc<Mutex<Shared>>, env_id: &str, event: &Value) {
    let ty = event["type"].as_str().unwrap_or_default();
    let data = &event["data"];
    let created = event["created"].as_i64().unwrap_or_else(now_ms);
    let Some(sid) = data["sessionID"]
        .as_str()
        .or_else(|| data["form"]["sessionID"].as_str())
        .or_else(|| data["id"].as_str().filter(|_| ty.starts_with("form.")))
    else {
        return;
    };
    let mut sh = shared.lock().unwrap();
    match ty {
        "session.status" => {
            let status = data["status"]["type"].as_str().unwrap_or_default();
            match status {
                "busy" | "running" => sh.set_running(env_id, sid, true, created, None),
                "idle" => sh.set_running(env_id, sid, false, created, None),
                "retry" => {
                    let attempt = data["status"]["attempt"].as_u64().unwrap_or(0) as u32;
                    let message = data["status"]["message"]
                        .as_str()
                        .unwrap_or(crate::tr!("nouvelle tentative"))
                        .to_string();
                    sh.set_running(env_id, sid, true, created, None);
                    sh.set_retry(env_id, sid, attempt, message);
                }
                _ => {}
            }
        }
        "session.execution.started" => sh.set_running(env_id, sid, true, created, None),
        "session.execution.succeeded" => {
            sh.set_running(env_id, sid, false, created, Some("succeeded"))
        }
        "session.execution.failed" => sh.set_running(env_id, sid, false, created, Some("failed")),
        "session.execution.interrupted" => {
            sh.set_running(env_id, sid, false, created, Some("interrupted"))
        }
        "session.idle" => sh.set_running(env_id, sid, false, created, None),
        "session.usage.updated" => {
            let tokens = Tokens::from_value(&data["tokens"]);
            let cost = data["cost"].as_f64().unwrap_or(0.0);
            if let Some(t) = sh
                .tracked
                .iter_mut()
                .find(|t| t.id == sid && t.host == env_id)
                && let Some(info) = &mut t.info
            {
                info.tokens = tokens;
                info.cost = cost;
            }
            if let Some(d) = sh.detail.as_mut()
                && d.id == sid
                && d.host == env_id
            {
                let d = Arc::make_mut(d);
                if let Some(info) = &mut d.info {
                    info.tokens = tokens;
                    info.cost = cost;
                }
            }
        }
        "session.renamed" => {
            let title = data["title"].as_str().unwrap_or_default().to_string();
            if let Some(t) = sh
                .tracked
                .iter_mut()
                .find(|t| t.id == sid && t.host == env_id)
                && let Some(info) = &mut t.info
            {
                info.title = title.clone();
            }
            if let Some(env) = sh.environment_mut(env_id)
                && let Some(info) = env.catalog.iter_mut().find(|s| s.id == sid)
            {
                info.title = title.clone();
            }
            if let Some(d) = sh.detail.as_mut()
                && d.id == sid
                && d.host == env_id
            {
                let d = Arc::make_mut(d);
                if let Some(info) = &mut d.info {
                    info.title = title;
                }
            }
        }
        "form.created" => {
            if let Some(form) = QuestionForm::from_value(&data["form"]) {
                sh.add_form(form);
            }
        }
        "form.replied" | "form.cancelled" => {
            if let Some(form_id) = data["id"].as_str() {
                sh.remove_form(sid, form_id);
            }
        }
        "session.deleted" => sh.mark_missing(env_id, sid),
        "session.text.delta" => {
            let delta = data["delta"].as_str().unwrap_or_default();
            let msg_id = data["assistantMessageID"].as_str().unwrap_or_default();
            if let Some(d) = sh.detail.as_mut()
                && d.id == sid
                && d.host == env_id
            {
                let d = Arc::make_mut(d);
                if d.streaming_msg_id.as_deref() != Some(msg_id) {
                    d.streaming.clear();
                    d.streaming_reasoning.clear();
                    d.streaming_msg_id = Some(msg_id.to_string());
                }
                d.streaming.push_str(delta);
            }
        }
        "session.text.ended" => {
            let text = data["text"].as_str().unwrap_or_default();
            if let Some(d) = sh.detail.as_mut()
                && d.id == sid
                && d.host == env_id
            {
                let d = Arc::make_mut(d);
                if !text.is_empty() {
                    d.streaming = text.to_string();
                }
                d.needs_reload = true;
            }
        }
        "session.reasoning.delta" => {
            let delta = data["delta"].as_str().unwrap_or_default();
            if let Some(d) = sh.detail.as_mut()
                && d.id == sid
                && d.host == env_id
            {
                Arc::make_mut(d).streaming_reasoning.push_str(delta);
            }
        }
        "session.step.ended"
        | "session.step.failed"
        | "session.tool.called"
        | "session.tool.success"
        | "session.tool.failed"
        | "session.tool.progress"
        | "session.tool.input.started"
        | "session.tool.input.ended" => {
            if let Some(d) = sh.detail.as_mut()
                && d.id == sid
                && d.host == env_id
            {
                Arc::make_mut(d).needs_reload = true;
            }
        }
        "permission.asked" => {
            if let Some(permission) = PermissionReq::from_value(data) {
                let entry = sh.pending_permissions.entry(sid.to_string()).or_default();
                if !entry.iter().any(|p| p.id == permission.id) {
                    entry.push(permission.clone());
                }
                if let Some(d) = sh.detail.as_mut()
                    && d.id == sid
                    && d.host == env_id
                {
                    let d = Arc::make_mut(d);
                    if !d.permissions.iter().any(|p| p.id == permission.id) {
                        d.permissions.push(permission);
                    }
                }
            }
        }
        "permission.replied" => {
            let request_id = data["requestID"].as_str().unwrap_or_default();
            if let Some(list) = sh.pending_permissions.get_mut(sid) {
                list.retain(|p| p.id != request_id);
            }
            if let Some(d) = sh.detail.as_mut()
                && d.id == sid
                && d.host == env_id
            {
                Arc::make_mut(d).permissions.retain(|p| p.id != request_id);
            }
        }
        _ => {}
    }
}
