//! Moteur asynchrone : découverte du service OpenCode, polling de l'état,
//! écoute du flux SSE et application des commandes envoyées par l'interface.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use futures_util::future::join_all;
use serde_json::Value;
use tokio::sync::Notify;
use tokio::sync::mpsc::{self, UnboundedSender};
use tokio::task::JoinHandle;

use crate::api::{Api, ApiError};
use crate::config;
use crate::model::{ModelMeta, ModelRef, PermissionReq, Tokens, context_from_messages, now_ms};
use crate::state::{Detail, DetailFetch, Shared, TrackedFetch};

pub enum Command {
    Retry,
    RefreshAll,
    RefreshCatalog,
    AddTrack(String),
    RemoveTrack(String),
    Open(String),
    CloseDetail,
    Send {
        id: String,
        text: String,
    },
    Interrupt(String),
    ReplyPermission {
        session_id: String,
        request_id: String,
        decision: String,
    },
    RefreshModels,
    ListDir(String),
    CreateSession {
        directory: String,
        model: Option<ModelRef>,
    },
    SetModel {
        session_id: String,
        model: ModelRef,
    },
    ApplyConnection(crate::remote::ConnectionConfig),
    SaveConfig,
}

pub fn start(shared: Arc<Mutex<Shared>>) -> UnboundedSender<Command> {
    let (tx, mut rx) = mpsc::unbounded_channel::<Command>();
    let sse_shared = shared.clone();

    std::thread::Builder::new()
        .name("opencode-engine".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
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
                {
                    let mut sh = shared.lock().unwrap();
                    sh.last_directory = cfg.last_directory;
                    sh.language = cfg.language.unwrap_or_default();
                    sh.connection = cfg.connection.unwrap_or_default();
                    sh.last_remote = cfg.last_remote;
                    sh.last_sessions = cfg.last_sessions;
                    sh.theme_override = cfg.theme_override;
                    let current_host = sh.current_host_key();
                    for id in cfg.tracked {
                        let host = cfg
                            .tracked_hosts
                            .get(&id)
                            .cloned()
                            .unwrap_or_else(|| current_host.clone());
                        sh.add_tracked(id, host);
                    }
                    crate::i18n::set_language(sh.language);
                }

                let sse_kick = Arc::new(Notify::new());
                tokio::spawn(sse_supervisor(sse_shared, sse_kick.clone()));

                let mut api: Option<Api> = None;
                let mut remote_tunnel: Option<JoinHandle<()>> = None;
                let mut tick_count: u64 = 0;
                let mut detail_last = Instant::now() - Duration::from_secs(10);
                let mut catalog_last = Instant::now() - Duration::from_secs(60);
                let mut last_connect_attempt = Instant::now() - Duration::from_secs(30);

                let mut slow = tokio::time::interval(Duration::from_millis(2000));
                slow.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                let mut fast = tokio::time::interval(Duration::from_millis(650));
                fast.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

                loop {
                    tokio::select! {
                        cmd = rx.recv() => {
                            let Some(cmd) = cmd else { break };
                            match cmd {
                                Command::Retry => {
                                    last_connect_attempt = Instant::now();
                                    api = connect(&shared, &mut catalog_last, &mut remote_tunnel, &sse_kick).await;
                                    if let Some(api_ref) = &api {
                                        load_models(api_ref, &shared).await;
                                        let _ = refresh_tracked(api_ref, &shared, true).await;
                                        refresh_catalog(api_ref, &shared).await;
                                    }
                                }
                                Command::RefreshAll => {
                                    let mut failure = None;
                                    if let Some(api_ref) = &api
                                        && let Err(err) =
                                            refresh_tracked(api_ref, &shared, true).await
                                    {
                                        failure = Some(err.to_string());
                                    }
                                    if let Some(err) = failure {
                                        reset_connection(
                                            &shared,
                                            &mut remote_tunnel,
                                            &sse_kick,
                                            crate::tr!("Connexion au service OpenCode perdue : {}", err),
                                        );
                                        api = None;
                                    }
                                }
                                Command::RefreshCatalog => {
                                    if let Some(api_ref) = &api {
                                        refresh_catalog(api_ref, &shared).await;
                                    }
                                }
                                Command::AddTrack(id) => {
                                    let added = {
                                        let mut sh = shared.lock().unwrap();
                                        let host = sh.current_host_key();
                                        sh.add_tracked(id, host)
                                    };
                                    if added {
                                        persist(&shared);
                                        if let Some(api_ref) = &api {
                                            let _ = refresh_tracked(api_ref, &shared, true).await;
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
                                Command::Open(id) => {
                                    {
                                        let mut sh = shared.lock().unwrap();
                                        sh.detail = Some(Arc::new(Detail::new(id.clone())));
                                        if let Some(t) = sh.tracked.iter_mut().find(|t| t.id == id) {
                                            t.unseen = false;
                                        }
                                        let host = sh
                                            .tracked
                                            .iter()
                                            .find(|t| t.id == id)
                                            .map(|t| t.host.clone())
                                            .unwrap_or_else(|| sh.current_host_key());
                                        sh.last_sessions.insert(host, id.clone());
                                    }
                                    persist(&shared);
                                    if let Some(api_ref) = &api {
                                        if let Err(err) = load_detail(api_ref, &shared, &id).await {
                                            set_detail_error(&shared, &id, err.to_string());
                                        }
                                    } else {
                                        set_detail_error(&shared, &id, crate::tr!("Service OpenCode non connecté.").into());
                                    }
                                    detail_last = Instant::now();
                                }
                                Command::CloseDetail => {
                                    shared.lock().unwrap().detail = None;
                                }
                                Command::Send { id, text } => {
                                    if let Some(api_ref) = &api {
                                        match api_ref.send_prompt(&id, &text).await {
                                            Ok(_) => {
                                                let mut sh = shared.lock().unwrap();
                                                sh.set_running(&id, true, now_ms(), None);
                                                if let Some(d) = sh.detail.as_mut()
                                                    && d.id == id {
                                                        let d = Arc::make_mut(d);
                                                        d.error = None;
                                                        d.needs_reload = true;
                                                    }
                                            }
                                            Err(err) => set_detail_error(&shared, &id, err.to_string()),
                                        }
                                    } else {
                                        set_detail_error(&shared, &id, crate::tr!("Service OpenCode non connecté.").into());
                                    }
                                    detail_last = Instant::now() - Duration::from_secs(10);
                                }
                                Command::Interrupt(id) => {
                                    if let Some(api_ref) = &api
                                        && let Err(err) = api_ref.interrupt(&id).await {
                                            set_detail_error(&shared, &id, err.to_string());
                                        }
                                }
                                Command::ReplyPermission { session_id, request_id, decision } => {
                                    if let Some(api_ref) = &api {
                                        match api_ref
                                            .reply_permission(&session_id, &request_id, &decision)
                                            .await
                                        {
                                            Ok(_) => {
                                                let mut sh = shared.lock().unwrap();
                                                if let Some(list) = sh.pending_permissions.get_mut(&session_id) {
                                                    list.retain(|p| p.id != request_id);
                                                }
                                                if let Some(d) = sh.detail.as_mut()
                                                    && d.id == session_id {
                                                        let d = Arc::make_mut(d);
                                                        d.permissions.retain(|p| p.id != request_id);
                                                        d.needs_reload = true;
                                                    }
                                            }
                                            Err(err) => {
                                                set_detail_error(&shared, &session_id, err.to_string())
                                            }
                                        }
                                    }
                                }
                                Command::RefreshModels => {
                                    if let Some(api_ref) = &api {
                                        load_models(api_ref, &shared).await;
                                    }
                                }
                                Command::ListDir(path) => {
                                    if let Some(api_ref) = &api {
                                        list_dir(api_ref, &shared, &path).await;
                                    } else {
                                        let mut sh = shared.lock().unwrap();
                                        sh.dir_listing = Some(crate::state::DirListing {
                                            path: path.clone(),
                                            parent: std::path::Path::new(&path)
                                                .parent()
                                                .map(|p| p.to_string_lossy().to_string()),
                                            entries: Vec::new(),
                                            loading: false,
                                            error: Some(
                                                crate::tr!("Service OpenCode non connecté.").to_string(),
                                            ),
                                        });
                                    }
                                }
                                Command::CreateSession { directory, model } => {
                                    if let Some(api_ref) = &api {
                                        {
                                            let mut sh = shared.lock().unwrap();
                                            sh.create_pending = true;
                                            sh.create_error = None;
                                        }
                                        match api_ref
                                            .create_session(&directory, model.as_ref())
                                            .await
                                        {
                                            Ok(info) => {
                                                let id = info.id.clone();
                                                {
                                                    let mut sh = shared.lock().unwrap();
                                                    sh.create_pending = false;
                                                    sh.create_error = None;
                                                    sh.last_directory = Some(directory.clone());
                                                    let host = sh.current_host_key();
                                                    sh.add_created(info, host);
                                                    sh.detail =
                                                        Some(Arc::new(Detail::new(id.clone())));
                                                }
                                                persist(&shared);
                                                let _ =
                                                    refresh_tracked(api_ref, &shared, true).await;
                                                let _ =
                                                    load_detail(api_ref, &shared, &id).await;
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
                                        sh.create_error =
                                            Some(crate::tr!("Service OpenCode non connecté.").to_string());
                                    }
                                }
                                Command::SaveConfig => {
                                    persist(&shared);
                                }
                                Command::ApplyConnection(connection) => {
                                    {
                                        let mut sh = shared.lock().unwrap();
                                        if let crate::remote::ConnectionConfig::Remote(remote) = &connection {
                                            sh.last_remote = Some(remote.clone());
                                        }
                                        sh.connection = connection;
                                        sh.connected = false;
                                        sh.remote_connecting = sh.connection.is_remote();
                                        sh.remote_error = None;
                                        sh.error = None;
                                    }
                                    persist(&shared);
                                    if let Some(task) = remote_tunnel.take() {
                                        task.abort();
                                    }
                                    {
                                        let mut sh = shared.lock().unwrap();
                                        sh.active_api = None;
                                        sh.api_generation = sh.api_generation.wrapping_add(1);
                                    }
                                    sse_kick.notify_waiters();
                                    last_connect_attempt = Instant::now();
                                    api = connect(
                                        &shared,
                                        &mut catalog_last,
                                        &mut remote_tunnel,
                                        &sse_kick,
                                    )
                                    .await;
                                }
                                Command::SetModel { session_id, model } => {
                                    if let Some(api_ref) = &api {
                                        match api_ref
                                            .set_session_model(&session_id, &model)
                                            .await
                                        {
                                            Ok(_) => {
                                                shared
                                                    .lock()
                                                    .unwrap()
                                                    .set_model(&session_id, &model);
                                            }
                                            Err(err) => {
                                                set_detail_error(
                                                    &shared,
                                                    &session_id,
                                                    err.to_string(),
                                                );
                                            }
                                        }
                                    } else {
                                        set_detail_error(
                                            &shared,
                                            &session_id,
                                            crate::tr!("Service OpenCode non connecté.").into(),
                                        );
                                    }
                                }
                            }
                        }

                        _ = slow.tick() => {
                            tick_count += 1;
                            if remote_tunnel.as_ref().is_some_and(|task| task.is_finished()) {
                                reset_connection(
                                    &shared,
                                    &mut remote_tunnel,
                                    &sse_kick,
                                    crate::tr!("Tunnel SSH interrompu.").to_string(),
                                );
                                api = None;
                            }
                            let auto_retry = {
                                let sh = shared.lock().unwrap();
                                !sh.connection.is_remote() || sh.remote_error.is_none()
                            };
                            if api.is_none()
                                && auto_retry
                                && last_connect_attempt.elapsed() >= Duration::from_secs(5)
                            {
                                last_connect_attempt = Instant::now();
                                api = connect(&shared, &mut catalog_last, &mut remote_tunnel, &sse_kick).await;
                            }
                            let mut lost = false;
                            if let Some(api_ref) = &api {
                                let heavy = tick_count.is_multiple_of(3);
                                if let Err(err) = refresh_tracked(api_ref, &shared, heavy).await {
                                    eprintln!("[engine] rafraîchissement impossible: {err}");
                                    reset_connection(
                                        &shared,
                                        &mut remote_tunnel,
                                        &sse_kick,
                                        crate::tr!("Connexion au service OpenCode perdue : {}", err),
                                    );
                                    lost = true;
                                } else {
                                    if catalog_last.elapsed() > Duration::from_secs(20) {
                                        refresh_catalog(api_ref, &shared).await;
                                        catalog_last = Instant::now();
                                    }
                                    if tick_count.is_multiple_of(30) {
                                        load_models(api_ref, &shared).await;
                                    }
                                }
                            }
                            if lost {
                                api = None;
                            }
                        }

                        _ = fast.tick() => {
                            if let Some(api_ref) = &api {
                                let due = {
                                    let sh = shared.lock().unwrap();
                                    match sh.detail.as_ref() {
                                        None => None,
                                        Some(d) => {
                                            let elapsed = detail_last.elapsed();
                                            let wants = d.needs_reload
                                                || (d.running && elapsed > Duration::from_millis(800))
                                                || elapsed > Duration::from_secs(3);
                                            wants.then(|| d.id.clone())
                                        }
                                    }
                                };
                                if let Some(id) = due {
                                    if let Err(err) = load_detail(api_ref, &shared, &id).await {
                                        if err.status == Some(404) {
                                            shared.lock().unwrap().mark_missing(&id);
                                        } else {
                                            set_detail_error(&shared, &id, err.to_string());
                                        }
                                    }
                                    detail_last = Instant::now();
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

async fn connect(
    shared: &Arc<Mutex<Shared>>,
    catalog_last: &mut Instant,
    remote_tunnel: &mut Option<JoinHandle<()>>,
    sse_kick: &Arc<Notify>,
) -> Option<Api> {
    if let Some(task) = remote_tunnel.take() {
        task.abort();
    }
    let connection = { shared.lock().unwrap().connection.clone() };
    {
        let mut sh = shared.lock().unwrap();
        sh.active_api = None;
        sh.connected = false;
        sh.api_generation = sh.api_generation.wrapping_add(1);
        sh.remote_connecting = connection.is_remote();
        sh.remote_error = None;
        sh.error = None;
    }
    sse_kick.notify_waiters();

    let (api, remote_label) = match &connection {
        crate::remote::ConnectionConfig::Local => match Api::discover() {
            Ok(api) => (api, None),
            Err(err) => {
                finish_connection(shared, sse_kick, None, Some(err.to_string()));
                return None;
            }
        },
        crate::remote::ConnectionConfig::Remote(config) => {
            match crate::remote::connect(config).await {
                Ok(conn) => {
                    eprintln!("[ssh] tunnel {} vers {}", conn.label, conn.service_url);
                    *remote_tunnel = Some(conn.tunnel);
                    (conn.api, Some(conn.label))
                }
                Err(err) => {
                    finish_connection(shared, sse_kick, None, Some(format!("{err:#}")));
                    return None;
                }
            }
        }
    };

    match api.health().await {
        Ok(_) => {
            {
                let mut sh = shared.lock().unwrap();
                sh.connected = true;
                sh.error = None;
                sh.service_url = api.base.clone();
                sh.active_api = Some(api.clone());
                sh.api_generation = sh.api_generation.wrapping_add(1);
                sh.remote_connecting = false;
                if let Some(label) = remote_label {
                    sh.remote_connected = true;
                    sh.remote_label = Some(label);
                    sh.remote_error = None;
                } else {
                    sh.remote_connected = false;
                    sh.remote_label = None;
                    sh.remote_error = None;
                }
                sh.now = now_ms();
            }
            sse_kick.notify_waiters();
            load_models(&api, shared).await;
            let _ = refresh_tracked(&api, shared, true).await;
            refresh_catalog(&api, shared).await;
            *catalog_last = Instant::now();
            Some(api)
        }
        Err(err) => {
            if let Some(task) = remote_tunnel.take() {
                task.abort();
            }
            finish_connection(shared, sse_kick, None, Some(err.to_string()));
            None
        }
    }
}

fn reset_connection(
    shared: &Arc<Mutex<Shared>>,
    remote_tunnel: &mut Option<JoinHandle<()>>,
    sse_kick: &Arc<Notify>,
    message: String,
) {
    if let Some(task) = remote_tunnel.take() {
        task.abort();
    }
    {
        let mut sh = shared.lock().unwrap();
        sh.connected = false;
        sh.active_api = None;
        sh.api_generation = sh.api_generation.wrapping_add(1);
        sh.remote_connecting = false;
        sh.remote_connected = false;
        sh.error = Some(message.clone());
        if sh.connection.is_remote() {
            sh.remote_error = Some(message);
        }
    }
    sse_kick.notify_waiters();
}

fn finish_connection(
    shared: &Arc<Mutex<Shared>>,
    sse_kick: &Arc<Notify>,
    api: Option<Api>,
    error: Option<String>,
) {
    {
        let mut sh = shared.lock().unwrap();
        sh.connected = false;
        sh.active_api = api;
        sh.api_generation = sh.api_generation.wrapping_add(1);
        sh.remote_connecting = false;
        sh.remote_connected = false;
        sh.remote_label = None;
        if let Some(error) = &error {
            sh.error = Some(error.clone());
            if sh.connection.is_remote() {
                sh.remote_error = Some(error.clone());
            }
        }
    }
    sse_kick.notify_waiters();
}

fn set_detail_error(shared: &Arc<Mutex<Shared>>, id: &str, message: String) {
    let mut sh = shared.lock().unwrap();
    if let Some(d) = sh.detail.as_mut()
        && d.id == id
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
        connection,
        last_remote,
        theme_override,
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
            sh.connection.clone(),
            sh.last_remote.clone(),
            sh.theme_override.clone(),
        )
    };
    let cfg = config::Config {
        tracked,
        tracked_hosts,
        last_sessions,
        last_directory,
        language: Some(language),
        connection: Some(connection),
        last_remote,
        theme_override,
    };
    config::save(&cfg);
}

async fn load_models(api: &Api, shared: &Arc<Mutex<Shared>>) {
    {
        shared.lock().unwrap().models_loading = true;
    }
    let models = api.list_models().await;
    let default = api.default_model().await.ok().flatten();
    let mut sh = shared.lock().unwrap();
    sh.models_loading = false;
    match models {
        Ok(list) => {
            let mut meta = std::collections::HashMap::new();
            for model in &list {
                let info = ModelMeta {
                    context_limit: model.context_limit,
                };
                meta.insert(model.id.clone(), info.clone());
                if !model.provider_id.is_empty() {
                    meta.insert(format!("{}/{}", model.provider_id, model.id), info);
                }
            }
            sh.model_catalog = list;
            sh.model_meta = meta;
            sh.models_error = None;
        }
        Err(err) => {
            sh.models_error = Some(err.to_string());
        }
    }
    if default.is_some() {
        sh.default_model = default;
    }
}

async fn list_dir(api: &Api, shared: &Arc<Mutex<Shared>>, path: &str) {
    {
        let mut sh = shared.lock().unwrap();
        let parent = std::path::Path::new(path)
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .filter(|p| p != path);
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

async fn refresh_catalog(api: &Api, shared: &Arc<Mutex<Shared>>) {
    {
        let mut sh = shared.lock().unwrap();
        sh.catalog_loading = true;
    }
    match api.list_sessions(500).await {
        Ok(list) => {
            let mut sh = shared.lock().unwrap();
            sh.catalog = list;
            sh.catalog_loading = false;
            sh.catalog_error = None;
        }
        Err(err) => {
            let mut sh = shared.lock().unwrap();
            sh.catalog_loading = false;
            sh.catalog_error = Some(err.to_string());
        }
    }
}

async fn refresh_tracked(
    api: &Api,
    shared: &Arc<Mutex<Shared>>,
    heavy: bool,
) -> Result<(), ApiError> {
    let active = api.active_sessions().await?;
    let ids = {
        let sh = shared.lock().unwrap();
        sh.tracked_ids()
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
        (
            id,
            TrackedFetch {
                info,
                missing,
                children,
                context_tokens,
                permissions,
            },
        )
    }))
    .await;

    let mut sh = shared.lock().unwrap();
    sh.now = now_ms();
    sh.last_sync = sh.now;
    sh.set_active(active);
    sh.connected = true;
    sh.error = None;

    let catalog_parents: Vec<(String, String)> = sh
        .catalog
        .iter()
        .filter_map(|s| s.parent_id.clone().map(|p| (s.id.clone(), p)))
        .collect();
    for (id, parent) in catalog_parents {
        sh.parents.insert(id, parent);
    }
    for (parent_id, fetch) in &fetches {
        for child in &fetch.children {
            sh.parents.insert(child.id.clone(), parent_id.clone());
        }
    }

    sh.refresh_detail_active();
    for (id, fetch) in fetches {
        sh.apply_fetch(&id, fetch);
    }
    Ok(())
}

async fn load_detail(api: &Api, shared: &Arc<Mutex<Shared>>, id: &str) -> Result<(), ApiError> {
    let info = match api.get_session(id).await? {
        Some(info) => info,
        None => {
            shared.lock().unwrap().mark_missing(id);
            return Ok(());
        }
    };
    let messages = api.messages(id, 150).await?;
    let permissions = api.permissions(id).await.unwrap_or_default();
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
        id,
        DetailFetch {
            info: Some(info),
            messages,
            permissions,
            children,
            context_tokens,
            context_limit,
        },
    );
    Ok(())
}

async fn sse_supervisor(shared: Arc<Mutex<Shared>>, kick: Arc<Notify>) {
    loop {
        let (api, generation) = {
            let sh = shared.lock().unwrap();
            (sh.active_api.clone(), sh.api_generation)
        };
        let Some(api) = api else {
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        };
        match api.events().await {
            Ok(resp) => {
                let still_current = { shared.lock().unwrap().api_generation == generation };
                if !still_current {
                    continue;
                }
                shared.lock().unwrap().live = true;
                if let Err(err) = consume_events(resp, &shared, &kick, generation).await {
                    eprintln!("[sse] flux interrompu: {err}");
                }
                shared.lock().unwrap().live = false;
            }
            Err(err) => {
                shared.lock().unwrap().live = false;
                eprintln!("[sse] connexion impossible: {err}");
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn consume_events(
    resp: reqwest::Response,
    shared: &Arc<Mutex<Shared>>,
    kick: &Notify,
    generation: u64,
) -> Result<(), reqwest::Error> {
    let mut stream = resp.bytes_stream();
    let mut buffer: Vec<u8> = Vec::new();
    let mut data_lines: Vec<String> = Vec::new();
    let mut ticker = tokio::time::interval(Duration::from_secs(2));

    loop {
        tokio::select! {
            _ = kick.notified() => return Ok(()),
            _ = ticker.tick() => {
                if shared.lock().unwrap().api_generation != generation {
                    return Ok(());
                }
            }
            chunk = stream.next() => {
                let Some(chunk) = chunk else { break };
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
                                handle_event(shared, &value);
                            }
                        }
                    } else if let Some(rest) = line.strip_prefix("data:") {
                        data_lines.push(rest.trim_start().to_string());
                    }
                }
            }
        }
    }
    Ok(())
}

fn handle_event(shared: &Arc<Mutex<Shared>>, event: &Value) {
    let ty = event["type"].as_str().unwrap_or_default();
    let data = &event["data"];
    let created = event["created"].as_i64().unwrap_or_else(now_ms);
    let Some(sid) = data["sessionID"].as_str() else {
        return;
    };

    let mut sh = shared.lock().unwrap();
    match ty {
        "session.status" => {
            let status = data["status"]["type"].as_str().unwrap_or_default();
            match status {
                "busy" | "running" => sh.set_running(sid, true, created, None),
                "idle" => sh.set_running(sid, false, created, None),
                "retry" => {
                    let attempt = data["status"]["attempt"].as_u64().unwrap_or(0) as u32;
                    let message = data["status"]["message"]
                        .as_str()
                        .unwrap_or(crate::tr!("nouvelle tentative"))
                        .to_string();
                    sh.set_running(sid, true, created, None);
                    sh.set_retry(sid, attempt, message);
                }
                _ => {}
            }
        }
        "session.execution.started" => sh.set_running(sid, true, created, None),
        "session.execution.succeeded" => sh.set_running(sid, false, created, Some("succeeded")),
        "session.execution.failed" => sh.set_running(sid, false, created, Some("failed")),
        "session.execution.interrupted" => sh.set_running(sid, false, created, Some("interrupted")),
        "session.idle" => sh.set_running(sid, false, created, None),
        "session.usage.updated" => {
            let tokens = Tokens::from_value(&data["tokens"]);
            let cost = data["cost"].as_f64().unwrap_or(0.0);
            if let Some(t) = sh.tracked.iter_mut().find(|t| t.id == sid)
                && let Some(info) = &mut t.info
            {
                info.tokens = tokens;
                info.cost = cost;
            }
            if let Some(d) = sh.detail.as_mut()
                && d.id == sid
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
            if let Some(t) = sh.tracked.iter_mut().find(|t| t.id == sid)
                && let Some(info) = &mut t.info
            {
                info.title = title.clone();
            }
            if let Some(info) = sh.catalog.iter_mut().find(|s| s.id == sid) {
                info.title = title.clone();
            }
            if let Some(d) = sh.detail.as_mut()
                && d.id == sid
            {
                let d = Arc::make_mut(d);
                if let Some(info) = &mut d.info {
                    info.title = title;
                }
            }
        }
        "session.deleted" => sh.mark_missing(sid),
        "session.text.delta" => {
            let delta = data["delta"].as_str().unwrap_or_default();
            let msg_id = data["assistantMessageID"].as_str().unwrap_or_default();
            if let Some(d) = sh.detail.as_mut()
                && d.id == sid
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
            {
                Arc::make_mut(d).permissions.retain(|p| p.id != request_id);
            }
        }
        _ => {}
    }
}
