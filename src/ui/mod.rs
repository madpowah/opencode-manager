//! Interface egui : tableau de bord, vue détaillée et sélecteur de sessions.

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use qrcodegen::{QrCode, QrCodeEcc};

use eframe::egui::{
    self, Align, Align2, Button, CollapsingHeader, Color32, CornerRadius, FontId, Frame, Label,
    Layout, Margin, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, TextStyle,
    TextWrapMode, Ui, UiBuilder, pos2, vec2,
};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use crate::engine::Command;
use crate::i18n::Language;
use crate::model::{
    ModelInfo, ModelRef, PermissionReq, QuestionField, QuestionForm, QuestionKind, SessionInfo,
    UsageLimits, UsageMeter, compact_json, format_ago, format_duration, format_number,
    format_tokens, go_allowance, now_ms, remaining_requests, truncate_chars,
};
use crate::remote::{EnvironmentConfig, RemoteAuth, RemoteConfig};
use crate::state::{Detail, Shared, Tracked};
use crate::theme::{global as cli_theme, pal, tint};
use crate::tr;

const CARD_HEIGHT: f32 = 206.0;
const CARD_MIN_WIDTH: f32 = 330.0;

// ---------------------------------------------------------------------------
// Application
// ---------------------------------------------------------------------------

#[derive(Clone, PartialEq, Eq)]
enum View {
    Dashboard,
    Detail { env: String, id: String },
}

struct EnvSnapshot {
    id: String,
    label: String,
    host_label: String,
    remote: Option<RemoteConfig>,
    is_local: bool,
    connected: bool,
    connecting: bool,
    live: bool,
    error: Option<String>,
    service_url: String,
    usage: Option<UsageLimits>,
    usage_loading: bool,
    usage_error: Option<String>,
    usage_updated: i64,
    tracked: Vec<Tracked>,
    active: std::collections::HashSet<String>,
    pending_permissions: std::collections::HashMap<String, usize>,
    pending_questions: std::collections::HashMap<String, usize>,
    running_count: usize,
    waiting_count: usize,
    inactive_count: usize,
    catalog: Vec<SessionInfo>,
    catalog_loading: bool,
    catalog_error: Option<String>,
    models: Vec<ModelInfo>,
    default_model: Option<ModelInfo>,
    models_loading: bool,
    models_error: Option<String>,
    last_sync: i64,
}

impl EnvSnapshot {
    fn is_empty(&self) -> bool {
        self.tracked.is_empty()
    }
}

struct Snapshot {
    environments: Vec<EnvSnapshot>,
    tracked: Vec<Tracked>,
    detail: Option<Arc<Detail>>,
    now: i64,
    dir_listing: Option<crate::state::DirListing>,
    dir_env: String,
    dir_creating: bool,
    create_pending: bool,
    create_error: Option<String>,
    last_directory: Option<String>,
    language: Language,
    theme_override: Option<String>,
    available_themes: Vec<String>,
    total_running: usize,
    total_waiting: usize,
    total_questions: usize,
    total_tracked: usize,
    connected_envs: usize,
    notifications: bool,
    tray_enabled: bool,
}

impl Snapshot {
    fn env(&self, id: &str) -> Option<&EnvSnapshot> {
        self.environments.iter().find(|env| env.id == id)
    }

    fn first_env_id(&self) -> String {
        self.environments
            .first()
            .map(|env| env.id.clone())
            .unwrap_or_else(|| "local".to_string())
    }
}

#[derive(Clone)]
enum ModelTarget {
    Create,
    Session { env: String, id: String },
}

#[derive(Clone)]
struct ModelPicker {
    target: ModelTarget,
    search: String,
}

#[derive(Clone)]
struct RenameTarget {
    env: String,
    id: String,
}

#[derive(Default, Clone)]
struct FormDraft {
    selected: std::collections::HashMap<String, String>,
    multi: std::collections::HashMap<String, std::collections::HashSet<String>>,
    custom: std::collections::HashMap<String, String>,
}

impl FormDraft {
    fn answer_for(&self, form: &QuestionForm) -> Option<serde_json::Value> {
        let mut answers = serde_json::Map::new();
        for field in &form.fields {
            let custom = self
                .custom
                .get(&field.key)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty());
            match field.kind {
                QuestionKind::Multiple => {
                    let mut values: Vec<String> = self
                        .multi
                        .get(&field.key)
                        .map(|set| set.iter().cloned().collect())
                        .unwrap_or_default();
                    values.sort();
                    if let Some(custom) = custom {
                        values.push(custom);
                    }
                    if values.is_empty() {
                        return None;
                    }
                    answers.insert(
                        field.key.clone(),
                        serde_json::Value::Array(
                            values.into_iter().map(serde_json::Value::String).collect(),
                        ),
                    );
                }
                QuestionKind::Single => {
                    let value = custom.or_else(|| self.selected.get(&field.key).cloned())?;
                    answers.insert(field.key.clone(), serde_json::Value::String(value));
                }
            }
        }
        Some(serde_json::Value::Object(answers))
    }
}

enum PairState {
    Idle,
    Running,
    Ready(crate::pairing::PairInfo),
    Error(String),
}

pub struct ManagerApp {
    shared: Arc<Mutex<Shared>>,
    tx: UnboundedSender<Command>,
    view: View,
    picker_open: bool,
    picker_search: String,
    picker_show_all: bool,
    picker_env: String,
    input: String,
    focus_input: bool,
    confirm_remove: Option<String>,
    confirm_remove_env: Option<String>,
    markdown_cache: CommonMarkCache,
    create_open: bool,
    create_env: String,
    create_dir: String,
    create_model: Option<ModelRef>,
    dir_picker_open: bool,
    dir_path: String,
    dir_new_name: String,
    dir_show_hidden: bool,
    model_picker: Option<ModelPicker>,
    settings_open: bool,
    settings_name: String,
    settings_remote: RemoteConfig,
    available_themes: Vec<String>,
    pending_theme: Option<Option<String>>,
    form_drafts: std::collections::HashMap<String, FormDraft>,
    form_submitted: std::collections::HashSet<String>,
    rename: Option<RenameTarget>,
    rename_input: String,
    rename_focus: bool,
    drafts: std::collections::HashMap<(String, String), String>,
    draft_session: Option<(String, String)>,
    notifier: crate::notify::Notifier,
    tray: Option<crate::tray::Tray>,
    tray_attempted: bool,
    waiting_seen: std::collections::HashSet<(String, String)>,
    running_seen: std::collections::HashSet<(String, String)>,
    notifications_ready: bool,
    usage_open: bool,
    usage_requested: std::collections::HashMap<String, Instant>,
    pair_open: bool,
    pair_state: PairState,
    pair_rx: Option<Receiver<Result<crate::pairing::PairInfo, String>>>,
}

impl ManagerApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        shared: Arc<Mutex<Shared>>,
        tx: UnboundedSender<Command>,
    ) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        configure_style(&cc.egui_ctx);
        let theme = cli_theme();
        crate::theme::install_markdown_colors(&theme);
        let mut markdown_cache = CommonMarkCache::default();
        if let Err(err) = markdown_cache
            .add_syntax_theme_from_bytes(theme.syntax_theme_name.clone(), theme.tm_theme.as_bytes())
        {
            eprintln!(
                "[markdown] thème de coloration syntaxique invalide ({}), repli sur le thème par défaut : {err}",
                theme.name
            );
        }
        let tray_enabled = shared.lock().map(|sh| sh.tray_enabled).unwrap_or(false);
        let tray = if tray_enabled {
            crate::tray::Tray::new(cc.egui_ctx.clone())
        } else {
            None
        };
        Self {
            shared,
            tx,
            view: View::Dashboard,
            picker_open: false,
            picker_search: String::new(),
            picker_show_all: false,
            picker_env: "local".to_string(),
            input: String::new(),
            focus_input: false,
            confirm_remove: None,
            confirm_remove_env: None,
            markdown_cache,
            create_open: false,
            create_env: "local".to_string(),
            create_dir: String::new(),
            create_model: None,
            dir_picker_open: false,
            dir_path: String::new(),
            dir_new_name: String::new(),
            dir_show_hidden: false,
            model_picker: None,
            settings_open: false,
            settings_name: String::new(),
            settings_remote: RemoteConfig::default(),
            available_themes: crate::theme::available_themes(),
            pending_theme: None,
            form_drafts: std::collections::HashMap::new(),
            form_submitted: std::collections::HashSet::new(),
            rename: None,
            rename_input: String::new(),
            rename_focus: false,
            drafts: std::collections::HashMap::new(),
            draft_session: None,
            notifier: crate::notify::Notifier::start(),
            tray,
            tray_attempted: tray_enabled,
            waiting_seen: std::collections::HashSet::new(),
            running_seen: std::collections::HashSet::new(),
            notifications_ready: false,
            usage_open: false,
            usage_requested: std::collections::HashMap::new(),
            pair_open: false,
            pair_state: PairState::Idle,
            pair_rx: None,
        }
    }

    fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }

    fn open_create_dialog(&mut self, snap: &Snapshot, env_id: &str) {
        self.picker_open = false;
        self.create_open = true;
        self.create_env = env_id.to_string();
        self.create_model = None;
        self.create_dir = if env_id == "local" {
            snap.last_directory
                .clone()
                .filter(|dir| !dir.trim().is_empty())
                .or_else(|| {
                    std::env::current_dir()
                        .ok()
                        .map(|p| p.to_string_lossy().to_string())
                })
                .unwrap_or_default()
        } else {
            String::new()
        };
        if let Ok(mut sh) = self.shared.lock() {
            sh.create_error = None;
        }
        self.send(Command::RefreshModels(env_id.to_string()));
    }

    fn open_settings(&mut self, snap: &Snapshot) {
        if self.settings_remote.host.trim().is_empty()
            && let Some(remote) = snap.environments.iter().find_map(|env| env.remote.as_ref())
        {
            self.settings_remote = remote.clone();
        }
        self.settings_open = true;
    }

    fn open_model_picker(&mut self, env: &str, session_id: &str) {
        self.model_picker = Some(ModelPicker {
            target: ModelTarget::Session {
                env: env.to_string(),
                id: session_id.to_string(),
            },
            search: String::new(),
        });
        self.send(Command::RefreshModels(env.to_string()));
    }

    fn open_rename(&mut self, env: &str, id: &str, title: &str) {
        self.rename = Some(RenameTarget {
            env: env.to_string(),
            id: id.to_string(),
        });
        self.rename_input = title.to_string();
        self.rename_focus = true;
    }

    fn open_picker(&mut self, env: &str) {
        self.picker_env = env.to_string();
        self.picker_open = true;
        self.send(Command::RefreshCatalog(env.to_string()));
    }

    fn snapshot(&self) -> Snapshot {
        let sh = self.shared.lock().unwrap();
        let model_env = if self.create_open {
            Some(self.create_env.clone())
        } else {
            self.model_picker
                .as_ref()
                .map(|picker| match &picker.target {
                    ModelTarget::Create => self.create_env.clone(),
                    ModelTarget::Session { env, .. } => env.clone(),
                })
        };
        let mut environments = Vec::with_capacity(sh.environments.len());
        let mut total_running = 0;
        let mut total_waiting = 0;
        let mut total_questions = 0;
        let mut total_tracked = 0;
        let mut connected_envs = 0;
        for env in &sh.environments {
            if env.connected {
                connected_envs += 1;
            }
            let tracked: Vec<Tracked> = sh
                .tracked
                .iter()
                .filter(|tracked| tracked.host == env.config.id)
                .cloned()
                .collect();
            // Une permission demandée par un sous-agent bloque aussi la session
            // parente : on agrège donc les demandes sur tout le sous-arbre suivi.
            let pending_permissions: std::collections::HashMap<String, usize> = tracked
                .iter()
                .filter_map(|tracked| {
                    let count = sh.pending_permission_count(&tracked.id);
                    (count > 0).then(|| (tracked.id.clone(), count))
                })
                .collect();
            let pending_questions: std::collections::HashMap<String, usize> = tracked
                .iter()
                .filter_map(|tracked| {
                    let count = sh.pending_question_count(&tracked.id);
                    (count > 0).then(|| (tracked.id.clone(), count))
                })
                .collect();
            let waiting_count = tracked
                .iter()
                .filter(|t| {
                    !t.missing
                        && (pending_permissions.get(&t.id).copied().unwrap_or(0) > 0
                            || pending_questions.get(&t.id).copied().unwrap_or(0) > 0)
                })
                .count();
            let running_count = tracked
                .iter()
                .filter(|t| {
                    t.running
                        && pending_permissions.get(&t.id).copied().unwrap_or(0) == 0
                        && pending_questions.get(&t.id).copied().unwrap_or(0) == 0
                })
                .count();
            let inactive_count = tracked.len().saturating_sub(waiting_count + running_count);
            total_running += running_count;
            total_waiting += waiting_count;
            total_questions += pending_questions.values().sum::<usize>();
            total_tracked += tracked.len();

            environments.push(EnvSnapshot {
                id: env.config.id.clone(),
                label: env.config.label(),
                host_label: env.config.host_label(),
                remote: env.config.remote.clone(),
                is_local: env.config.is_local(),
                connected: env.connected,
                connecting: env.connecting,
                live: env.live,
                error: env.error.clone(),
                service_url: env.service_url.clone(),
                usage: env.usage.clone(),
                usage_loading: env.usage_loading,
                usage_error: env.usage_error.clone(),
                usage_updated: env.usage_updated,
                tracked,
                active: env.active.clone(),
                pending_permissions,
                pending_questions,
                running_count,
                waiting_count,
                inactive_count,
                catalog: if self.picker_open && self.picker_env == env.config.id {
                    env.catalog.clone()
                } else {
                    Vec::new()
                },
                catalog_loading: env.catalog_loading,
                catalog_error: env.catalog_error.clone(),
                models: if model_env.as_deref() == Some(env.config.id.as_str()) {
                    env.models.clone()
                } else {
                    Vec::new()
                },
                default_model: if model_env.as_deref() == Some(env.config.id.as_str()) {
                    env.default_model.clone()
                } else {
                    None
                },
                models_loading: env.models_loading,
                models_error: env.models_error.clone(),
                last_sync: env.last_sync,
            });
        }
        Snapshot {
            environments,
            tracked: sh.tracked.clone(),
            detail: sh.detail.clone(),
            now: now_ms(),
            dir_listing: if self.dir_picker_open {
                sh.dir_listing.clone()
            } else {
                None
            },
            dir_env: sh.dir_env.clone(),
            dir_creating: sh.dir_creating,
            create_pending: sh.create_pending,
            create_error: sh.create_error.clone(),
            last_directory: sh.last_directory.clone(),
            language: sh.language,
            theme_override: sh.theme_override.clone(),
            available_themes: if self.settings_open {
                self.available_themes.clone()
            } else {
                Vec::new()
            },
            total_running,
            total_waiting,
            total_questions,
            total_tracked,
            connected_envs,
            notifications: sh.notifications,
            tray_enabled: sh.tray_enabled,
        }
    }
}

impl eframe::App for ManagerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Les données arrivent du moteur en arrière-plan : on redessine
        // régulièrement même sans interaction.
        ui.ctx().request_repaint_after(Duration::from_millis(250));

        if let Some(theme_override) = self.pending_theme.take() {
            let ctx = ui.ctx().clone();
            self.apply_theme_override(&ctx, theme_override);
        }

        let created = {
            let mut sh = self.shared.lock().unwrap();
            sh.created_session.take().map(|id| {
                let env = sh
                    .tracked
                    .iter()
                    .find(|tracked| tracked.id == id)
                    .map(|tracked| tracked.host.clone())
                    .unwrap_or_else(|| "local".to_string());
                (env, id)
            })
        };
        let created_dir = { self.shared.lock().unwrap().dir_created.take() };
        if let Some(path) = created_dir {
            self.create_dir = path;
            self.dir_picker_open = false;
            self.create_open = true;
            self.dir_new_name.clear();
        }

        if let Some((env, id)) = created {
            self.create_open = false;
            self.dir_picker_open = false;
            self.model_picker = None;
            self.view = View::Detail {
                env: env.clone(),
                id: id.clone(),
            };
            self.send(Command::Open { env, id });
        }

        if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.pair_open {
                self.pair_open = false;
            } else if self.usage_open {
                self.usage_open = false;
            } else if self.rename.is_some() {
                self.rename = None;
            } else if self.settings_open {
                self.settings_open = false;
            } else if self.model_picker.is_some() {
                self.model_picker = None;
            } else if self.dir_picker_open {
                self.dir_picker_open = false;
            } else if self.create_open {
                self.create_open = false;
            } else if self.picker_open {
                self.picker_open = false;
            } else if self.confirm_remove_env.is_some() {
                self.confirm_remove_env = None;
            } else if self.confirm_remove.is_some() {
                self.confirm_remove = None;
            } else if !matches!(self.view, View::Dashboard) {
                self.view = View::Dashboard;
                self.send(Command::CloseDetail);
            }
        }

        let snap = self.snapshot();
        self.poll_pairing();
        self.sync_draft();
        let focused = ui.ctx().input(|i| i.focused);
        self.check_notifications(&snap, focused);
        self.update_tray(ui.ctx(), &snap);

        self.top_bar(ui, &snap);

        match self.view.clone() {
            View::Dashboard => self.dashboard(ui, &snap),
            View::Detail { env, id } => self.detail_view(ui, &snap, &env, &id),
        }

        let ctx = ui.ctx().clone();
        if self.create_open {
            self.create_dialog(&ctx, &snap);
        }
        if self.dir_picker_open {
            self.dir_picker(&ctx, &snap);
        }
        if self.model_picker.is_some() {
            self.model_picker_window(&ctx, &snap);
        }
        if self.settings_open {
            self.settings_window(&ctx, &snap);
        }
        if self.picker_open {
            self.picker(&ctx, &snap);
        }

        if let Some(id) = self.confirm_remove.clone() {
            self.confirm_remove_dialog(&ctx, &snap, &id);
        }
        if let Some(env) = self.confirm_remove_env.clone() {
            self.confirm_remove_env_dialog(&ctx, &snap, &env);
        }
        if self.rename.is_some() {
            self.rename_dialog(&ctx);
        }
        if self.usage_open {
            self.usage_window(&ctx, &snap);
        }
        if self.pair_open {
            self.pair_window(&ctx);
        }
    }
}

// ---------------------------------------------------------------------------
// Barre supérieure
// ---------------------------------------------------------------------------

impl ManagerApp {
    fn top_bar(&mut self, root: &mut Ui, snap: &Snapshot) {
        egui::Panel::top("topbar")
            .frame(
                Frame::new()
                    .fill(pal().panel)
                    .inner_margin(Margin::symmetric(16, 10))
                    .stroke(Stroke::new(1.0, pal().border)),
            )
            .show(root, |ui| {
                ui.horizontal(|ui| {
                    if !matches!(self.view, View::Dashboard) {
                        if ui
                            .add(
                                Button::new(RichText::new(tr!("←  Tableau de bord")).size(13.0))
                                    .frame(false),
                            )
                            .clicked()
                        {
                            self.view = View::Dashboard;
                            self.send(Command::CloseDetail);
                        }
                        ui.separator();
                    }

                    let (rect, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(7), pal().accent);
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        "OC",
                        FontId::proportional(12.0),
                        pal().on_accent,
                    );
                    ui.add_space(2.0);
                    ui.label(RichText::new("OpenCode").size(19.0).strong().color(pal().text));
                    ui.label(RichText::new("Manager").size(19.0).color(pal().accent));

                    ui.add_space(12.0);
                    connection_pill(ui, snap);
                    if snap.total_waiting > 0 {
                        ui.add_space(6.0);
                        pill(
                            ui,
                            &tr!("{} en attente", snap.total_waiting),
                            pal().amber,
                        );
                    }
                    if snap.total_questions > 0 {
                        pill(
                            ui,
                            &tr!("{} question(s)", snap.total_questions),
                            pal().amber,
                        );
                    }

                    if ui.available_width() > 420.0 {
                        let theme = cli_theme();
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(tr!(
                                "thème {} · {}",
                                theme.name,
                                if theme.dark { "dark" } else { "light" }
                            ))
                            .size(9.5)
                            .color(pal().faint),
                        )
                        .on_hover_text(tr!(
                            "Configuration OpenCode CLI : {}\nMode demandé : {}\nThème chargé : {}\nFichier de thème : {}",
                            theme.config_path.display(),
                            theme.configured_mode,
                            theme.source,
                            theme
                                .theme_path
                                .as_ref()
                                .map(|p| p.display().to_string())
                                .unwrap_or_else(|| "—".to_string())
                        ));
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(primary_button(tr!("+  Nouvelle")))
                            .on_hover_text(tr!("Créer une nouvelle session OpenCode"))
                            .clicked()
                        {
                            let env = snap.first_env_id();
                            self.open_create_dialog(snap, &env);
                        }
                        if ui
                            .add(Button::new(RichText::new(tr!("Suivre")).size(12.5)))
                            .on_hover_text(tr!("Suivre une session existante"))
                            .clicked()
                        {
                            self.create_open = false;
                            self.dir_picker_open = false;
                            self.model_picker = None;
                            let env = snap.first_env_id();
                            self.open_picker(&env);
                        }
                        if ui
                            .add(Button::new(RichText::new(tr!("Paramètres")).size(12.5)))
                            .on_hover_text(tr!("Paramètres"))
                            .clicked()
                        {
                            self.open_settings(snap);
                        }
                        if ui
                            .add(Button::new(RichText::new(tr!("Appairer")).size(12.5)))
                            .on_hover_text(tr!(
                                "Afficher un QR code pour connecter un téléphone ou une tablette"
                            ))
                            .clicked()
                        {
                            self.pair_open = true;
                        }
                    });
                });
            });
    }

    // -----------------------------------------------------------------------
    // Tableau de bord
    // -----------------------------------------------------------------------

    fn dashboard(&mut self, root: &mut Ui, snap: &Snapshot) {
        egui::CentralPanel::default_margins()
            .frame(
                Frame::new()
                    .fill(pal().bg)
                    .inner_margin(Margin::symmetric(18, 14)),
            )
            .show(root, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr!("Tableau de bord")).size(17.0).strong());
                    ui.add_space(4.0);
                    pill(
                        ui,
                        &format!("{}", snap.total_tracked),
                        if snap.total_tracked == 0 {
                            pal().muted
                        } else {
                            pal().accent
                        },
                    );
                    pill(
                        ui,
                        &tr!(
                            "{} / {} environnement(s) connecté(s)",
                            snap.connected_envs,
                            snap.environments.len()
                        ),
                        if snap.connected_envs == snap.environments.len() {
                            pal().green
                        } else if snap.connected_envs == 0 {
                            pal().red
                        } else {
                            pal().amber
                        },
                    );
                    if snap.total_waiting > 0 {
                        pill(ui, &tr!("{} en attente", snap.total_waiting), pal().amber);
                    }
                    if snap.total_running > 0 {
                        pill(ui, &tr!("{} en cours", snap.total_running), pal().green);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(tr!("Les sessions sont regroupées par environnement"))
                                .size(10.5)
                                .color(pal().faint),
                        );
                    });
                });
                ui.add_space(10.0);

                ScrollArea::vertical()
                    .id_salt("dashboard_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for env in &snap.environments {
                            self.environment_section(ui, env, snap);
                            ui.add_space(16.0);
                        }
                    });
            });
    }

    /// Une section délimitée par environnement : en-tête, actions et grille de
    /// cartes. L'environnement local est toujours affiché en premier.
    fn environment_section(&mut self, ui: &mut Ui, env: &EnvSnapshot, snap: &Snapshot) {
        Frame::new()
            .fill(pal().panel)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(12, 10))
            .stroke(Stroke::new(1.0, pal().border))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());

                let (state_color, state_label, pulse) = if env.connecting {
                    (pal().amber, tr!("Connexion…"), true)
                } else if env.connected {
                    (pal().green, tr!("Connecté"), env.live)
                } else if env.error.is_some() {
                    (pal().red, tr!("Erreur"), false)
                } else {
                    (pal().faint, tr!("Hors ligne"), false)
                };

                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            status_dot(ui, state_color, pulse);
                            ui.label(
                                RichText::new(&env.label)
                                    .size(16.0)
                                    .strong()
                                    .color(pal().text),
                            );
                            pill(
                                ui,
                                if env.is_local {
                                    tr!("LOCAL")
                                } else {
                                    tr!("SSH")
                                },
                                if env.is_local {
                                    pal().accent
                                } else {
                                    pal().muted
                                },
                            );
                            let host = ui.label(
                                RichText::new(&env.host_label).size(10.0).color(pal().faint),
                            );
                            if !env.service_url.is_empty() {
                                host.on_hover_text(&env.service_url);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(state_label)
                                    .size(10.5)
                                    .strong()
                                    .color(state_color),
                            );
                            if env.live {
                                ui.label(
                                    RichText::new(tr!("•  temps réel"))
                                        .size(9.5)
                                        .color(pal().faint),
                                );
                            }
                            if env.waiting_count > 0 {
                                pill(ui, &tr!("{} en attente", env.waiting_count), pal().amber);
                            }
                            let questions: usize = env.pending_questions.values().sum();
                            if questions > 0 {
                                pill(ui, &tr!("{} question(s)", questions), pal().amber);
                            }
                            if env.running_count > 0 {
                                pill(ui, &tr!("{} en cours", env.running_count), pal().green);
                            }
                            if env.inactive_count > 0 {
                                pill(ui, &tr!("{} inactive(s)", env.inactive_count), pal().muted);
                            }
                            if !env.tracked.is_empty() {
                                pill(ui, &format!("{}", env.tracked.len()), pal().accent);
                            }
                            if env.last_sync > 0 {
                                ui.label(
                                    RichText::new(tr!(
                                        "synchronisé {}",
                                        format_ago(env.last_sync, snap.now)
                                    ))
                                    .size(9.5)
                                    .color(pal().faint),
                                );
                            }
                        });
                    });

                    if let Some(usage) = &env.usage
                        && let Some(go) = &usage.go
                    {
                        ui.add_space(12.0);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                if ui
                                    .add(
                                        Button::new(RichText::new(tr!("Forfait")).size(9.5))
                                            .frame(false),
                                    )
                                    .on_hover_text(tr!("Voir le détail du forfait"))
                                    .clicked()
                                {
                                    self.usage_open = true;
                                    self.send(Command::RefreshUsage(env.id.clone()));
                                }
                                if env.usage_loading {
                                    ui.spinner();
                                }
                                if ui
                                    .add(Button::new(RichText::new("↻").size(10.0)).frame(false))
                                    .on_hover_text(tr!("Actualiser le forfait"))
                                    .clicked()
                                {
                                    self.send(Command::RefreshUsage(env.id.clone()));
                                }
                            });
                            ui.add_space(1.0);
                            usage_lines(ui, go, snap.now);
                        });
                    } else if env.usage_loading {
                        ui.add_space(12.0);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(
                                    RichText::new(tr!("Chargement du forfait…"))
                                        .size(9.5)
                                        .color(pal().faint),
                                );
                            });
                        });
                    } else if let Some(err) = &env.usage_error {
                        ui.add_space(12.0);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                if ui
                                    .add(
                                        Button::new(
                                            RichText::new(tr!("Forfait indisponible"))
                                                .size(9.5)
                                                .color(pal().amber),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_text(err)
                                    .clicked()
                                {
                                    self.usage_open = true;
                                }
                                if ui
                                    .add(Button::new(RichText::new("↻").size(10.0)).frame(false))
                                    .on_hover_text(tr!("Actualiser le forfait"))
                                    .clicked()
                                {
                                    self.send(Command::RefreshUsage(env.id.clone()));
                                }
                            });
                        });
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !env.is_local {
                            if ui
                                .add(
                                    Button::new(
                                        RichText::new(tr!("Quitter")).size(11.5).color(pal().red),
                                    )
                                    .fill(pal().red.gamma_multiply(0.08))
                                    .corner_radius(7),
                                )
                                .on_hover_text(tr!(
                                    "Retirer cet environnement et ses sessions du tableau de bord"
                                ))
                                .clicked()
                            {
                                self.confirm_remove_env = Some(env.id.clone());
                            }
                            if env.connected {
                                if ui
                                    .add(Button::new(RichText::new(tr!("Déconnecter")).size(11.5)))
                                    .on_hover_text(tr!(
                                        "Couper la connexion sans oublier les sessions suivies"
                                    ))
                                    .clicked()
                                {
                                    self.send(Command::DisconnectEnvironment(env.id.clone()));
                                }
                            } else if ui
                                .add(Button::new(RichText::new(tr!("Reconnecter")).size(11.5)))
                                .clicked()
                            {
                                self.send(Command::ConnectEnvironment(env.id.clone()));
                            }
                        }
                        if ui
                            .add(Button::new(RichText::new(tr!("Suivre")).size(11.5)))
                            .clicked()
                        {
                            self.open_picker(&env.id);
                        }
                        if ui.add(primary_button(tr!("+  Nouvelle"))).clicked() {
                            self.open_create_dialog(snap, &env.id);
                        }
                    });
                });

                if let Some(err) = &env.error {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            Label::new(RichText::new(err).size(11.0).color(pal().red))
                                .wrap_mode(TextWrapMode::Wrap),
                        );
                        if ui
                            .add(Button::new(RichText::new(tr!("Réessayer")).size(11.0)))
                            .clicked()
                        {
                            self.send(Command::Retry(env.id.clone()));
                        }
                    });
                }

                ui.add_space(8.0);

                if env.is_empty() {
                    Frame::new()
                        .fill(pal().bg)
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(tr!("Aucune session suivie sur cet environnement."))
                                    .size(12.0)
                                    .color(pal().muted),
                            );
                        });
                    return;
                }

                let spacing = 14.0;
                let avail = ui.available_width();
                let cols =
                    (((avail + spacing) / (CARD_MIN_WIDTH + spacing)).floor() as usize).max(1);
                let width = if cols <= 1 {
                    avail
                } else {
                    (avail - spacing * (cols as f32 - 1.0)) / cols as f32
                };
                ui.spacing_mut().item_spacing = vec2(spacing, spacing);
                let mut cards: Vec<(&Tracked, usize, usize)> = env
                    .tracked
                    .iter()
                    .map(|tracked| {
                        let permissions = env
                            .pending_permissions
                            .get(&tracked.id)
                            .copied()
                            .unwrap_or(0);
                        let questions =
                            env.pending_questions.get(&tracked.id).copied().unwrap_or(0);
                        (tracked, permissions, questions)
                    })
                    .collect();
                // Ordre d'importance : action requise, puis en cours,
                // puis inactives. Le tri est stable à l'intérieur de chaque groupe.
                cards.sort_by_key(|(tracked, permissions, questions)| {
                    card_sort_key(tracked, *permissions + *questions)
                });
                ui.horizontal_wrapped(|ui| {
                    for (tracked, permissions, questions) in cards {
                        self.session_card(ui, tracked, width, snap.now, permissions, questions);
                    }
                });
            });
    }

    fn session_card(
        &mut self,
        ui: &mut Ui,
        t: &Tracked,
        width: f32,
        now: i64,
        pending_permissions: usize,
        pending_questions: usize,
    ) {
        let has_draft = self.drafts.contains_key(&(t.host.clone(), t.id.clone()));
        let (rect, response) = ui.allocate_exact_size(vec2(width, CARD_HEIGHT), Sense::click());
        let hovered = response.hovered();
        let actions = pending_permissions + pending_questions;
        let tone = card_tone(t, actions);
        let tone_color = match tone {
            CardTone::Waiting => pal().amber,
            CardTone::Running => pal().green,
            CardTone::Inactive => pal().border,
        };
        let base_fill = if hovered {
            pal().card_hover
        } else {
            pal().card
        };
        let fill = match tone {
            CardTone::Waiting => tint(base_fill, pal().amber, 0.10),
            CardTone::Running => tint(base_fill, pal().green, 0.055),
            CardTone::Inactive => base_fill,
        };
        let border = match tone {
            CardTone::Waiting => tint(pal().border, pal().amber, 0.78),
            CardTone::Running => tint(pal().border, pal().green, 0.55),
            CardTone::Inactive => {
                if hovered {
                    pal().accent.gamma_multiply(0.65)
                } else {
                    pal().border
                }
            }
        };
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(12),
            fill,
            Stroke::new(if tone == CardTone::Waiting { 1.6 } else { 1.0 }, border),
            StrokeKind::Inside,
        );
        // Bande verticale de code couleur : ambre = action requise,
        // vert = en cours, gris = inactive.
        let stripe = Rect::from_min_max(
            pos2(rect.left() + 1.0, rect.top() + 10.0),
            pos2(rect.left() + 5.0, rect.bottom() - 10.0),
        );
        painter.rect_filled(stripe, CornerRadius::same(2), tone_color);

        let inner = rect.shrink2(vec2(14.0, 12.0));
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(inner)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_width(inner.width());
        child.spacing_mut().item_spacing.y = 3.0;

        child.add_sized(
            [inner.width() - 62.0, 22.0],
            Label::new(
                RichText::new(t.title())
                    .size(15.0)
                    .strong()
                    .color(pal().text),
            )
            .truncate(),
        );
        let info_line = match &t.info {
            Some(info) => format!(
                "{}  ·  {}  ·  {}",
                info.dir_short(),
                if info.agent.is_empty() {
                    tr!("agent ?")
                } else {
                    &info.agent
                },
                info.model_label()
            ),
            None => t.id.clone(),
        };
        child.add_sized(
            [inner.width(), 16.0],
            Label::new(RichText::new(info_line).size(11.5).color(pal().muted)).truncate(),
        );

        child.add_space(9.0);
        child.horizontal(|ui| {
            let (color, label, blink) = card_status(t, actions);
            status_dot(ui, color, blink);
            pill(ui, label, color);
            if pending_permissions > 0 {
                pill(ui, &tr!("{} PERM.", pending_permissions), pal().amber);
            }
            if pending_questions > 0 {
                pill(ui, &tr!("{} QUESTION(S)", pending_questions), pal().amber);
            }
            if has_draft {
                pill(ui, tr!("BROUILLON"), pal().accent);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let right = if t.running {
                    tr!(
                        "depuis {}",
                        format_duration(now - t.running_since.unwrap_or(now))
                    )
                } else {
                    format_ago(t.last_activity, now)
                };
                ui.label(RichText::new(right).size(11.5).color(pal().faint));
            });
        });

        child.add_space(7.0);
        child.horizontal(|ui| {
            ui.label(
                RichText::new(tr!("Sous-agents"))
                    .size(11.5)
                    .color(pal().muted),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (text, color) = if t.subagents_total == 0 {
                    (tr!("aucun").to_string(), pal().faint)
                } else {
                    (
                        tr!(
                            "{} actif{} · {} au total",
                            t.subagents_running,
                            if t.subagents_running > 1 { "s" } else { "" },
                            t.subagents_total
                        ),
                        if t.subagents_running > 0 {
                            pal().green
                        } else {
                            pal().text
                        },
                    )
                };
                ui.label(RichText::new(text).size(11.5).strong().color(color));
            });
        });

        child.add_space(7.0);
        context_block(&mut child, t.context_tokens, t.context_limit, inner.width());

        child.add_space(7.0);
        child.horizontal(|ui| {
            let (mut left, color) = if t.missing {
                (tr!("session supprimée").to_string(), pal().red)
            } else if let Some(message) = &t.retry_message {
                (
                    tr!(
                        "tentative {} · {}",
                        t.retry.unwrap_or(0),
                        truncate_chars(message, 52)
                    ),
                    pal().amber,
                )
            } else if t.unseen {
                (tr!("terminée · non consultée").to_string(), pal().accent)
            } else {
                (
                    tr!("activité {}", format_ago(t.last_activity, now)),
                    pal().faint,
                )
            };
            if let Some(info) = &t.info
                && info.cost > 0.0
            {
                left.push_str(&format!("  ·  ${:.4}", info.cost));
            }
            ui.label(RichText::new(left).size(10.5).color(color));
        });

        // Bouton de renommage
        let rename_rect = Rect::from_min_size(
            pos2(rect.right() - 62.0, rect.top() + 8.0),
            vec2(24.0, 24.0),
        );
        let rename = ui
            .interact(
                rename_rect,
                ui.scope_id().with(("rename", t.id.as_str())),
                Sense::click(),
            )
            .on_hover_text(tr!("Renommer cette session"));
        if rename.hovered() {
            ui.painter().circle_filled(
                rename_rect.center(),
                11.0,
                pal().accent.gamma_multiply(0.18),
            );
        }
        ui.painter().text(
            rename_rect.center(),
            Align2::CENTER_CENTER,
            "✏",
            FontId::proportional(12.0),
            if rename.hovered() {
                pal().accent
            } else {
                pal().faint
            },
        );

        // Bouton de fermeture du suivi
        let close_rect = Rect::from_min_size(
            pos2(rect.right() - 34.0, rect.top() + 8.0),
            vec2(24.0, 24.0),
        );
        let close = ui
            .interact(
                close_rect,
                ui.scope_id().with(("close", t.id.as_str())),
                Sense::click(),
            )
            .on_hover_text(tr!("Ne plus suivre cette session"));
        if close.hovered() {
            ui.painter()
                .circle_filled(close_rect.center(), 11.0, pal().red.gamma_multiply(0.18));
        }
        ui.painter().text(
            close_rect.center(),
            Align2::CENTER_CENTER,
            "×",
            FontId::proportional(12.0),
            if close.hovered() {
                pal().red
            } else {
                pal().faint
            },
        );

        if close.clicked() {
            self.confirm_remove = Some(t.id.clone());
        } else if rename.clicked() {
            self.open_rename(&t.host, &t.id, &t.title());
        } else if response.clicked() {
            if t.missing {
                self.confirm_remove = Some(t.id.clone());
            } else {
                self.view = View::Detail {
                    env: t.host.clone(),
                    id: t.id.clone(),
                };
                self.send(Command::Open {
                    env: t.host.clone(),
                    id: t.id.clone(),
                });
                self.focus_input = true;
            }
        }

        if hovered || close.hovered() || rename.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }

    // -----------------------------------------------------------------------
    // Vue détaillée
    // -----------------------------------------------------------------------

    fn detail_view(&mut self, root: &mut Ui, snap: &Snapshot, env: &str, id: &str) {
        let detail: Arc<Detail> = snap
            .detail
            .clone()
            .filter(|d| d.id == id && d.host == env)
            .unwrap_or_else(|| Arc::new(Detail::new(env.to_string(), id.to_string())));

        let (permissions, questions) = {
            let shared = self.shared.lock().unwrap();
            (
                shared.pending_permission_count(&detail.id),
                shared.pending_question_count(&detail.id),
            )
        };
        let child_waiting = permissions.saturating_sub(detail.permissions.len());
        let child_questions = questions.saturating_sub(detail.forms.len());
        let effective_waiting = permissions + questions;
        let env_snap = snap.env(env);
        let connected = env_snap.is_some_and(|e| e.connected);
        if let Some(env_snap) = env_snap {
            self.maybe_refresh_usage(
                env,
                env_snap.usage_updated,
                env_snap.usage_loading,
                snap.now,
            );
        }

        // Nettoie les brouillons des formulaires déjà répondus ou annulés.
        let form_ids: std::collections::HashSet<String> =
            detail.forms.iter().map(|form| form.id.clone()).collect();
        self.form_drafts.retain(|id, _| form_ids.contains(id));
        self.form_submitted.retain(|id| form_ids.contains(id));

        self.detail_side_panel(
            root,
            &detail,
            snap.now,
            connected,
            (permissions, questions),
            env_snap,
        );
        self.composer(root, &detail, snap.now, child_waiting, child_questions);
        self.detail_chat(root, &detail, snap.now, effective_waiting);
    }

    fn detail_side_panel(
        &mut self,
        root: &mut Ui,
        d: &Detail,
        now: i64,
        connected: bool,
        actions: (usize, usize),
        env_snap: Option<&EnvSnapshot>,
    ) {
        let (permissions, questions) = actions;
        let effective_waiting = permissions + questions;
        egui::Panel::right("detail_side")
            .resizable(false)
            .exact_size(292.0)
            .frame(
                Frame::new()
                    .fill(pal().panel)
                    .inner_margin(Margin::symmetric(16, 14))
                    .stroke(Stroke::new(1.0, pal().border)),
            )
            .show(root, |ui| {
                ScrollArea::vertical()
                    .id_salt("detail_side_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(tr!("SESSION"))
                                .size(10.5)
                                .strong()
                                .color(pal().faint),
                        );
                        ui.add_space(6.0);

                        let (color, label, blink) = detail_status(d, effective_waiting);
                        ui.horizontal(|ui| {
                            status_dot(ui, color, blink);
                            pill(ui, label, color);
                            if !connected {
                                pill(ui, tr!("HORS LIGNE"), pal().red);
                            }
                        });
                        if d.running {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(tr!(
                                    "En cours depuis {}",
                                    format_duration(now - d.running_since.unwrap_or(now))
                                ))
                                .size(12.0)
                                .color(pal().muted),
                            );
                        }
                        ui.add_space(10.0);

                        if d.running {
                            if ui
                                .add(
                                    Button::new(
                                        RichText::new(tr!("Mettre en arrière-plan")).size(12.5),
                                    )
                                    .fill(pal().accent.gamma_multiply(0.10))
                                    .corner_radius(7),
                                )
                                .on_hover_text(tr!(
                                    "Déplacer la tâche bloquante en arrière-plan et continuer la session"
                                ))
                                .clicked()
                            {
                                self.send(Command::Background {
                                    env: d.host.clone(),
                                    id: d.id.clone(),
                                });
                            }
                            ui.add_space(4.0);
                            if ui
                                .add(
                                    Button::new(
                                        RichText::new(tr!("Interrompre l'exécution"))
                                            .size(12.5)
                                            .color(pal().amber),
                                    )
                                    .fill(pal().amber.gamma_multiply(0.10))
                                    .corner_radius(7),
                                )
                                .clicked()
                            {
                                self.send(Command::Interrupt {
                                    env: d.host.clone(),
                                    id: d.id.clone(),
                                });
                            }
                            ui.add_space(6.0);
                        }
                        if ui
                            .add(
                                Button::new(
                                    RichText::new(tr!("✏  Renommer la session")).size(12.5),
                                )
                                .fill(pal().accent.gamma_multiply(0.10))
                                .corner_radius(7),
                            )
                            .clicked()
                        {
                            self.open_rename(&d.host, &d.id, &d.title());
                        }
                        ui.add_space(4.0);
                        if ui
                            .add(
                                Button::new(
                                    RichText::new(tr!("×  Ne plus suivre cette session"))
                                        .size(12.5)
                                        .color(pal().red),
                                )
                                .fill(pal().red.gamma_multiply(0.08))
                                .corner_radius(7),
                            )
                            .clicked()
                        {
                            self.confirm_remove = Some(d.id.clone());
                        }

                        ui.add_space(14.0);
                        ui.separator();
                        ui.add_space(10.0);

                        ui.label(
                            RichText::new(tr!("CONTEXTE"))
                                .size(10.5)
                                .strong()
                                .color(pal().faint),
                        );
                        ui.add_space(6.0);
                        context_block(ui, d.context_tokens, d.context_limit, ui.available_width());

                        if let Some(env) = env_snap {
                            ui.add_space(14.0);
                            ui.separator();
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(tr!("FORFAIT"))
                                        .size(10.5)
                                        .strong()
                                        .color(pal().faint),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add(
                                            Button::new(RichText::new("↻").size(10.0)).frame(false),
                                        )
                                        .on_hover_text(tr!("Actualiser le forfait"))
                                        .clicked()
                                    {
                                        self.send(Command::RefreshUsage(env.id.clone()));
                                    }
                                    if ui
                                        .add(
                                            Button::new(RichText::new(tr!("Détails")).size(10.0))
                                                .frame(false),
                                        )
                                        .clicked()
                                    {
                                        self.usage_open = true;
                                    }
                                });
                            });
                            if let Some(usage) = &env.usage
                                && let Some(go) = &usage.go
                            {
                                ui.add_space(2.0);
                                usage_lines(ui, go, now);
                                if env.usage_updated > 0 {
                                    ui.label(
                                        RichText::new(tr!(
                                            "actualisé {}",
                                            format_ago(env.usage_updated, now)
                                        ))
                                        .size(9.0)
                                        .color(pal().faint),
                                    );
                                }
                            } else if env.usage_loading {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(
                                        RichText::new(tr!("Chargement du forfait…"))
                                            .size(9.5)
                                            .color(pal().muted),
                                    );
                                });
                            } else {
                                let response = ui.label(
                                    RichText::new(tr!("Forfait indisponible"))
                                        .size(9.5)
                                        .color(pal().amber),
                                );
                                if let Some(err) = &env.usage_error {
                                    response.on_hover_text(err);
                                }
                            }
                        }

                        ui.add_space(14.0);
                        ui.separator();
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(tr!("DÉTAILS"))
                                .size(10.5)
                                .strong()
                                .color(pal().faint),
                        );
                        ui.add_space(6.0);

                        if let Some(info) = &d.info {
                            detail_row(ui, tr!("Titre"), &info.display_title());
                            detail_row(ui, tr!("Répertoire"), &info.dir_label());
                            detail_row(
                                ui,
                                tr!("Agent"),
                                if info.agent.is_empty() {
                                    "—"
                                } else {
                                    &info.agent
                                },
                            );
                            ui.add_space(3.0);
                            ui.label(RichText::new(tr!("Modèle")).size(10.0).color(pal().faint));
                            let model = info.model_label();
                            let response = ui
                                .add(
                                    Label::new(
                                        RichText::new(&model)
                                            .size(11.5)
                                            .color(pal().accent)
                                            .underline(),
                                    )
                                    .sense(Sense::click()),
                                )
                                .on_hover_text(tr!("Changer de modèle"));
                            if response.clicked() {
                                self.open_model_picker(&d.host, &d.id);
                            }
                            if response.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if info.created > 0 {
                                detail_row(ui, tr!("Créée"), &format_ago(info.created, now));
                            }
                            if info.cost > 0.0 {
                                detail_row(ui, tr!("Coût"), &format!("${:.4}", info.cost));
                            }
                        }
                        detail_row(ui, tr!("Session"), &d.id);
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(tr!("ID copiable avec Ctrl+C"))
                                .size(10.0)
                                .color(pal().faint),
                        );

                        if !d.children.is_empty() {
                            ui.add_space(14.0);
                            ui.separator();
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new(tr!("SOUS-AGENTS ({})", d.children.len()))
                                    .size(10.5)
                                    .strong()
                                    .color(pal().faint),
                            );
                            ui.add_space(4.0);
                            let waiting_children: std::collections::HashSet<String> = {
                                let shared = self.shared.lock().unwrap();
                                d.children
                                    .iter()
                                    .filter(|(child, _)| {
                                        shared
                                            .pending_permissions
                                            .get(&child.id)
                                            .is_some_and(|list| !list.is_empty())
                                    })
                                    .map(|(child, _)| child.id.clone())
                                    .collect()
                            };
                            for (child, running) in &d.children {
                                let title = child.display_title();
                                let waiting = waiting_children.contains(&child.id);
                                ui.horizontal(|ui| {
                                    status_dot(
                                        ui,
                                        if waiting {
                                            pal().amber
                                        } else if *running {
                                            pal().green
                                        } else {
                                            pal().faint
                                        },
                                        waiting,
                                    );
                                    let response = ui
                                        .add(
                                            Label::new(
                                                RichText::new(truncate_chars(&title, 30))
                                                    .size(11.5)
                                                    .color(if waiting {
                                                        pal().amber
                                                    } else if *running {
                                                        pal().text
                                                    } else {
                                                        pal().muted
                                                    }),
                                            )
                                            .truncate()
                                            .sense(Sense::click()),
                                        )
                                        .on_hover_text(format!(
                                            "{title}\n{}",
                                            tr!("Ouvrir cette sous-session")
                                        ));
                                    if response.clicked() {
                                        self.view = View::Detail {
                                            env: d.host.clone(),
                                            id: child.id.clone(),
                                        };
                                        self.focus_input = false;
                                        self.send(Command::Open {
                                            env: d.host.clone(),
                                            id: child.id.clone(),
                                        });
                                    }
                                    if response.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                });
                            }
                        }

                        if permissions > 0 {
                            ui.add_space(12.0);
                            let own = d.permissions.len();
                            let extra = permissions.saturating_sub(own);
                            let text = if extra > 0 {
                                tr!(
                                    "! {} permission(s) en attente (dont {} via sous-agent)",
                                    permissions,
                                    extra
                                )
                            } else {
                                tr!("! {} permission(s) en attente", permissions)
                            };
                            ui.label(RichText::new(text).size(11.5).color(pal().amber));
                        }
                        if questions > 0 {
                            ui.add_space(6.0);
                            let own = d.forms.len();
                            let extra = questions.saturating_sub(own);
                            let text = if extra > 0 {
                                tr!(
                                    "! {} question(s) en attente (dont {} via sous-agent)",
                                    questions,
                                    extra
                                )
                            } else {
                                tr!("! {} question(s) en attente", questions)
                            };
                            ui.label(RichText::new(text).size(11.5).color(pal().amber));
                        }

                        if d.missing {
                            ui.add_space(12.0);
                            ui.label(
                                RichText::new(tr!("Session introuvable côté OpenCode."))
                                    .size(11.5)
                                    .color(pal().red),
                            );
                        }
                    });
            });
    }

    fn detail_chat(&mut self, root: &mut Ui, d: &Detail, now: i64, effective_waiting: usize) {
        egui::CentralPanel::default_margins()
            .frame(
                Frame::new()
                    .fill(pal().bg)
                    .inner_margin(Margin::symmetric(16, 12)),
            )
            .show(root, |ui| {
                // Rappel visuel de l'état de la session ouverte.
                let (state_color, _, _) = detail_status(d, effective_waiting);
                let (line, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 3.0), Sense::hover());
                ui.painter()
                    .rect_filled(line, CornerRadius::same(2), state_color);
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.add(
                            Label::new(
                                RichText::new(d.title())
                                    .size(16.5)
                                    .strong()
                                    .color(pal().text),
                            )
                            .truncate(),
                        );
                        if let Some(info) = &d.info {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{}  ·  {}  ·",
                                        info.dir_label(),
                                        info.agent
                                    ))
                                    .size(11.0)
                                    .color(pal().faint),
                                );
                                let model = info.model_label();
                                let response = ui
                                    .add(
                                        Label::new(
                                            RichText::new(&model)
                                                .size(11.0)
                                                .color(pal().accent)
                                                .underline(),
                                        )
                                        .sense(Sense::click()),
                                    )
                                    .on_hover_text(tr!("Changer de modèle"));
                                if response.clicked() {
                                    self.open_model_picker(&d.host, &d.id);
                                }
                                if response.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                            });
                        } else {
                            ui.label(RichText::new(&d.id).size(11.0).color(pal().faint));
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (color, label, blink) = detail_status(d, effective_waiting);
                        status_dot(ui, color, blink);
                        ui.label(RichText::new(label).size(11.0).strong().color(color));
                    });
                });
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                if let Some(err) = &d.error {
                    error_banner(ui, err, false);
                    ui.add_space(8.0);
                }

                if d.loading && d.messages.is_empty() {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| {
                        ui.spinner();
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(tr!("Chargement de la session…"))
                                .size(12.5)
                                .color(pal().muted),
                        );
                    });
                    return;
                }

                let markdown_cache = &mut self.markdown_cache;
                ScrollArea::vertical()
                    .id_salt(("chat", d.id.as_str()))
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if d.messages.len() >= 150 {
                            ui.label(
                                RichText::new(tr!("Les 150 derniers messages sont affichés."))
                                    .size(10.0)
                                    .color(pal().faint),
                            );
                            ui.add_space(4.0);
                        }
                        for msg in &d.messages {
                            render_message(ui, msg, now, markdown_cache);
                        }
                        if !d.streaming_reasoning.is_empty() {
                            CollapsingHeader::new(
                                RichText::new(tr!("Réflexion en cours…"))
                                    .size(11.5)
                                    .color(pal().muted),
                            )
                            .id_salt(("live_reasoning", d.id.as_str()))
                            .default_open(false)
                            .show(ui, |ui| {
                                render_text(ui, &d.streaming_reasoning, markdown_cache);
                            });
                        }
                        if !d.streaming.is_empty() {
                            assistant_header(ui, "", "", 0, now);
                            render_text(ui, &d.streaming, markdown_cache);
                            ui.label(RichText::new("…").size(13.0).color(pal().accent));
                            ui.add_space(10.0);
                        } else if d.running {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(
                                    RichText::new(tr!("L'agent travaille…"))
                                        .size(12.0)
                                        .color(pal().muted),
                                );
                            });
                            ui.add_space(8.0);
                        } else if d.messages.is_empty() && d.error.is_none() {
                            ui.add_space(30.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new(tr!("Aucun message dans cette session."))
                                        .size(12.5)
                                        .color(pal().muted),
                                );
                            });
                        }
                    });
            });
    }

    fn question_forms(&mut self, ui: &mut Ui, d: &Detail) {
        for form in &d.forms {
            self.question_form(ui, d, form);
            ui.add_space(6.0);
        }
    }

    fn question_form(&mut self, ui: &mut Ui, d: &Detail, form: &QuestionForm) {
        let submitted = self.form_submitted.contains(&form.id);
        let mut submit = false;
        let mut cancel = false;
        let accent = pal().amber;

        Frame::new()
            .fill(accent.gamma_multiply(0.07))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::symmetric(12, 9))
            .stroke(Stroke::new(1.2, accent.gamma_multiply(0.55)))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("?").size(14.0).strong().color(accent));
                    ui.label(
                        RichText::new(tr!("Question de l'agent"))
                            .size(12.5)
                            .strong()
                            .color(accent),
                    );
                    ui.label(RichText::new(&form.title).size(10.5).color(pal().muted));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        pill(ui, tr!("QUESTION"), accent);
                    });
                });
                ui.label(
                    RichText::new(tr!("L'agent attend ta réponse avant de continuer."))
                        .size(10.5)
                        .color(pal().muted),
                );

                for field in &form.fields {
                    self.question_field(ui, form, field, submitted);
                }

                let answer = self
                    .form_drafts
                    .get(&form.id)
                    .and_then(|draft| draft.answer_for(form));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if submitted {
                        ui.label(
                            RichText::new(tr!("Réponse envoyée, en attente de l'agent…"))
                                .size(11.0)
                                .color(pal().muted),
                        );
                        if answer.is_some()
                            && ui
                                .add(Button::new(RichText::new(tr!("Renvoyer")).size(11.0)))
                                .clicked()
                        {
                            submit = true;
                        }
                        if ui
                            .add(
                                Button::new(
                                    RichText::new(tr!("Refuser")).size(11.0).color(pal().red),
                                )
                                .frame(false),
                            )
                            .clicked()
                        {
                            cancel = true;
                        }
                    } else {
                        let can_answer = answer.is_some();
                        if ui
                            .add_enabled(can_answer, primary_button(tr!("Répondre")))
                            .on_hover_text(tr!("Toutes les questions doivent avoir une réponse"))
                            .clicked()
                        {
                            submit = true;
                        }
                        if ui
                            .add(
                                Button::new(
                                    RichText::new(tr!("Refuser")).size(12.0).color(pal().red),
                                )
                                .fill(pal().red.gamma_multiply(0.08))
                                .corner_radius(7),
                            )
                            .on_hover_text(tr!(
                                "Annuler la demande : l'agent continuera sans réponse"
                            ))
                            .clicked()
                        {
                            cancel = true;
                        }
                    }
                });
            });

        if submit
            && let Some(answer) = self
                .form_drafts
                .get(&form.id)
                .and_then(|draft| draft.answer_for(form))
        {
            self.send(Command::ReplyForm {
                env: d.host.clone(),
                session_id: form.session_id.clone(),
                form_id: form.id.clone(),
                answer,
            });
            self.form_submitted.insert(form.id.clone());
        }
        if cancel {
            self.send(Command::CancelForm {
                env: d.host.clone(),
                session_id: form.session_id.clone(),
                form_id: form.id.clone(),
            });
            self.form_submitted.insert(form.id.clone());
        }
    }

    fn question_field(
        &mut self,
        ui: &mut Ui,
        form: &QuestionForm,
        field: &QuestionField,
        disabled: bool,
    ) {
        ui.add_space(6.0);
        ui.label(
            RichText::new(&field.title)
                .size(12.0)
                .strong()
                .color(pal().text),
        );
        if !field.description.trim().is_empty() {
            ui.add(
                Label::new(
                    RichText::new(&field.description)
                        .size(11.0)
                        .color(pal().muted),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
        }

        let draft = self.form_drafts.entry(form.id.clone()).or_default();
        match field.kind {
            QuestionKind::Single => {
                for option in &field.options {
                    let selected = draft
                        .selected
                        .get(&field.key)
                        .is_some_and(|value| value == &option.value);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                !disabled,
                                egui::Button::selectable(selected, &option.label),
                            )
                            .clicked()
                        {
                            draft
                                .selected
                                .insert(field.key.clone(), option.value.clone());
                        }
                        if !option.description.trim().is_empty() {
                            ui.add(
                                Label::new(
                                    RichText::new(&option.description)
                                        .size(10.0)
                                        .color(pal().faint),
                                )
                                .wrap_mode(TextWrapMode::Wrap),
                            );
                        }
                    });
                }
            }
            QuestionKind::Multiple => {
                let set = draft.multi.entry(field.key.clone()).or_default();
                for option in &field.options {
                    let mut checked = set.contains(&option.value);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                !disabled,
                                egui::Checkbox::new(&mut checked, &option.label),
                            )
                            .changed()
                        {
                            if checked {
                                set.insert(option.value.clone());
                            } else {
                                set.remove(&option.value);
                            }
                        }
                        if !option.description.trim().is_empty() {
                            ui.add(
                                Label::new(
                                    RichText::new(&option.description)
                                        .size(10.0)
                                        .color(pal().faint),
                                )
                                .wrap_mode(TextWrapMode::Wrap),
                            );
                        }
                    });
                }
            }
        }

        if field.custom {
            ui.add_space(2.0);
            let custom = draft.custom.entry(field.key.clone()).or_default();
            ui.add_enabled(
                !disabled,
                TextEdit::singleline(custom)
                    .hint_text(tr!("Autre réponse…"))
                    .desired_width(ui.available_width().min(520.0)),
            );
        }
    }

    fn composer(
        &mut self,
        root: &mut Ui,
        d: &Detail,
        now: i64,
        child_waiting: usize,
        child_questions: usize,
    ) {
        egui::Panel::bottom("composer")
            .frame(
                Frame::new()
                    .fill(pal().panel)
                    .inner_margin(Margin::symmetric(16, 10))
                    .stroke(Stroke::new(1.0, pal().border)),
            )
            .show(root, |ui| {
                if child_waiting > 0 {
                    Frame::new()
                        .fill(pal().amber.gamma_multiply(0.08))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(10, 8))
                        .stroke(Stroke::new(1.0, pal().amber.gamma_multiply(0.4)))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(tr!(
                                    "! {} action(s) requise(s) dans un sous-agent. Ouvre-le depuis le panneau de droite pour répondre.",
                                    child_waiting
                                ))
                                .size(11.5)
                                .color(pal().amber),
                            );
                        });
                    ui.add_space(6.0);
                }
                if child_questions > 0 {
                    Frame::new()
                        .fill(pal().amber.gamma_multiply(0.08))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(10, 8))
                        .stroke(Stroke::new(1.0, pal().amber.gamma_multiply(0.4)))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(tr!(
                                    "! {} question(s) en attente dans un sous-agent. Ouvre-le depuis le panneau de droite pour répondre.",
                                    child_questions
                                ))
                                .size(11.5)
                                .color(pal().amber),
                            );
                        });
                    ui.add_space(6.0);
                }

                if let Some((message, until)) = &d.notice
                    && *until > now
                {
                    Frame::new()
                        .fill(pal().green.gamma_multiply(0.08))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(10, 8))
                        .stroke(Stroke::new(1.0, pal().green.gamma_multiply(0.4)))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(message).size(11.5).color(pal().green),
                            );
                        });
                    ui.add_space(6.0);
                }

                if !d.forms.is_empty() {
                    ScrollArea::vertical()
                        .id_salt("forms_scroll")
                        .max_height(360.0)
                        .show(ui, |ui| {
                            self.question_forms(ui, d);
                        });
                    ui.add_space(6.0);
                }

                if !d.permissions.is_empty() {
                    let shown = d.permissions.len().min(2);
                    for permission in d.permissions.iter().take(shown) {
                        permission_card(ui, permission, &d.host, d.id.as_str(), &self.tx);
                    }
                    if d.permissions.len() > shown {
                        ui.label(
                            RichText::new(tr!(
                                "… et {} autre(s) demande(s) de permission",
                                d.permissions.len() - shown
                            ))
                            .size(11.0)
                            .color(pal().amber),
                        );
                    }
                    ui.add_space(6.0);
                }

                let mut send = false;
                ui.horizontal(|ui| {
                    let button_width = 104.0;
                    let text_width = (ui.available_width() - button_width - 10.0).max(120.0);
                    let enter_pressed = ui.input(|i| {
                        i.key_pressed(egui::Key::Enter) && !i.modifiers.shift
                    });
                    let response = ui.add_sized(
                        [text_width, 74.0],
                        TextEdit::multiline(&mut self.input)
                            .hint_text(tr!(
                                "Écrire un message…  (Entrée pour envoyer, Maj+Entrée pour un saut de ligne)"
                            ))
                            .return_key(egui::KeyboardShortcut::new(
                                egui::Modifiers::SHIFT,
                                egui::Key::Enter,
                            ))
                            .desired_rows(3),
                    );
                    if self.focus_input {
                        response.request_focus();
                        self.focus_input = false;
                    }
                    if response.has_focus() && enter_pressed {
                        send = true;
                    }

                    ui.vertical(|ui| {
                        let can_send = !self.input.trim().is_empty() && !d.missing;
                        let btn =
                            Button::new(RichText::new(tr!("Envoyer")).size(13.0).strong().color(
                                if can_send {
                                    pal().on_accent
                                } else {
                                    pal().faint
                                },
                            ))
                            .fill(if can_send { pal().accent } else { pal().card })
                            .corner_radius(8)
                            .min_size(vec2(button_width, 32.0));
                        if ui.add_enabled(can_send, btn).clicked() {
                            send = true;
                        }
                        ui.add_space(4.0);
                        if d.running {
                            if ui
                                .add(
                                    Button::new(
                                        RichText::new(tr!("Arrière-plan"))
                                            .size(11.0)
                                            .color(pal().accent),
                                    )
                                    .fill(pal().accent.gamma_multiply(0.10))
                                    .corner_radius(8)
                                    .min_size(vec2(button_width, 24.0)),
                                )
                                .on_hover_text(tr!(
                                    "Déplacer la tâche bloquante en arrière-plan et continuer la session"
                                ))
                                .clicked()
                            {
                                self.send(Command::Background {
                                    env: d.host.clone(),
                                    id: d.id.clone(),
                                });
                            }
                            ui.add_space(3.0);
                            if ui
                                .add(
                                    Button::new(
                                        RichText::new(tr!("Interrompre"))
                                            .size(12.0)
                                            .color(pal().amber),
                                    )
                                    .fill(pal().amber.gamma_multiply(0.10))
                                    .corner_radius(8)
                                    .min_size(vec2(button_width, 24.0)),
                                )
                                .clicked()
                            {
                                self.send(Command::Interrupt {
                                    env: d.host.clone(),
                                    id: d.id.clone(),
                                });
                            }
                        } else {
                            ui.label(
                                RichText::new(tr!("Entrée"))
                                    .size(9.5)
                                    .color(pal().faint),
                            );
                        }
                    });
                });

                if send {
                    let text = self.input.trim().to_string();
                    if !text.is_empty() {
                        self.send(Command::Send {
                            env: d.host.clone(),
                            id: d.id.clone(),
                            text,
                        });
                        self.input.clear();
                        if let Some(key) = self.draft_session.clone() {
                            self.drafts.remove(&key);
                        }
                    }
                }
            });
    }

    // -----------------------------------------------------------------------
    // Sélecteur de sessions
    // -----------------------------------------------------------------------

    fn create_dialog(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let mut open = self.create_open;
        let mut cancel = false;
        let mut browse = false;
        let mut pick_model = false;
        let mut create = false;
        let mut switch_env: Option<String> = None;
        let mut reload_models = false;

        egui::Window::new(tr!("Nouvelle session"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(620.0)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .frame(
                Frame::new()
                    .fill(pal().panel)
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(16))
                    .stroke(Stroke::new(1.0, pal().border)),
            )
            .show(ctx, |ui| {
                ui.set_width(570.0);
                ui.label(
                    RichText::new(tr!(
                        "La session sera créée sur l'environnement et dans le répertoire choisis, puis ajoutée au tableau de bord.",
                    ))
                    .size(12.0)
                    .color(pal().muted),
                );
                ui.add_space(12.0);

                ui.label(
                    RichText::new(tr!("ENVIRONNEMENT"))
                        .size(10.5)
                        .strong()
                        .color(pal().faint),
                );
                ui.add_space(4.0);
                let selected_label = snap
                    .env(&self.create_env)
                    .map(|env| env.label.clone())
                    .unwrap_or_else(|| self.create_env.clone());
                egui::ComboBox::from_id_salt("create_env_choice")
                    .selected_text(selected_label)
                    .width(430.0)
                    .show_ui(ui, |ui| {
                        for env in &snap.environments {
                            let label = format!(
                                "{}  ({})",
                                env.label,
                                if env.is_local { tr!("local") } else { tr!("SSH") }
                            );
                            if ui
                                .selectable_label(env.id == self.create_env, label)
                                .clicked()
                                && env.id != self.create_env
                            {
                                switch_env = Some(env.id.clone());
                            }
                        }
                    });
                let env_snap = snap.env(&self.create_env);
                if let Some(env) = env_snap {
                    ui.label(
                        RichText::new(env.host_label.clone())
                            .size(10.0)
                            .color(pal().faint),
                    );
                    if !env.connected {
                        ui.label(
                            RichText::new(tr!(
                                "Cet environnement n'est pas connecté : la création échouera tant que la connexion n'est pas rétablie."
                            ))
                            .size(10.5)
                            .color(pal().amber),
                        );
                    }
                }

                ui.add_space(12.0);
                ui.label(
                    RichText::new(tr!("RÉPERTOIRE DE TRAVAIL"))
                        .size(10.5)
                        .strong()
                        .color(pal().faint),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.create_dir)
                            .hint_text(tr!("/chemin/absolu/du/projet"))
                            .desired_width(430.0),
                    );
                    if ui.button(tr!("Parcourir…")).clicked() {
                        browse = true;
                    }
                });

                ui.add_space(12.0);
                ui.label(
                    RichText::new(tr!("MODÈLE"))
                        .size(10.5)
                        .strong()
                        .color(pal().faint),
                );
                ui.add_space(4.0);
                let label = selected_model_label(snap, &self.create_env, &self.create_model);
                if ui
                    .add(
                        Button::new(
                            RichText::new(format!("{label}   ▾"))
                                .size(12.5)
                                .color(pal().text),
                        )
                        .min_size(vec2(430.0, 30.0))
                        .corner_radius(8),
                    )
                    .clicked()
                {
                    pick_model = true;
                }
                if let Some(env) = env_snap {
                    if let Some(default) = &env.default_model
                        && self.create_model.is_none()
                    {
                        ui.label(
                            RichText::new(tr!(
                                "Défaut de cet environnement : {} — le défaut du projet choisi reste prioritaire.",
                                default.name
                            ))
                            .size(10.5)
                            .color(pal().faint),
                        );
                    }
                    if env.models_loading {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                RichText::new(tr!("Chargement des modèles…"))
                                    .size(10.5)
                                    .color(pal().muted),
                            );
                        });
                    }
                    if let Some(err) = &env.models_error {
                        ui.label(RichText::new(err).size(10.5).color(pal().red));
                    }
                }

                if let Some(err) = &snap.create_error {
                    ui.add_space(10.0);
                    error_banner(ui, err, false);
                }

                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    let can_create = !self.create_dir.trim().is_empty() && !snap.create_pending;
                    if ui
                        .add_enabled(can_create, primary_button(tr!("Créer la session")))
                        .clicked()
                    {
                        create = true;
                    }
                    if ui.button(tr!("Annuler")).clicked() {
                        cancel = true;
                    }
                    if snap.create_pending {
                        ui.spinner();
                        ui.label(
                            RichText::new(tr!("Création en cours…"))
                                .size(11.0)
                                .color(pal().muted),
                        );
                    }
                });
            });

        if let Some(env) = switch_env {
            if env != self.create_env {
                self.create_dir.clear();
            }
            self.create_env = env;
            self.create_model = None;
            reload_models = true;
        }
        if reload_models {
            self.send(Command::RefreshModels(self.create_env.clone()));
        }
        if browse {
            let start = if self.create_dir.trim().is_empty() {
                std::env::current_dir()
                    .ok()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| "/".to_string())
            } else {
                self.create_dir.clone()
            };
            self.dir_picker_open = true;
            self.dir_path = start.clone();
            self.send(Command::ListDir {
                env: self.create_env.clone(),
                path: start,
            });
        }
        if pick_model {
            self.model_picker = Some(ModelPicker {
                target: ModelTarget::Create,
                search: String::new(),
            });
            self.send(Command::RefreshModels(self.create_env.clone()));
        }
        if create {
            self.send(Command::CreateSession {
                env: self.create_env.clone(),
                directory: self.create_dir.trim().to_string(),
                model: self.create_model.clone(),
            });
        }
        self.create_open = open && !cancel;
    }

    fn dir_picker(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let env_id = self.create_env.clone();
        let env_label = snap
            .env(&env_id)
            .map(|env| format!("{} · {}", env.label, env.host_label))
            .unwrap_or_else(|| env_id.clone());
        let home_dir = snap
            .env(&env_id)
            .and_then(|env| env.remote.as_ref())
            .map(|remote| {
                if remote.user.trim() == "root" {
                    "/root".to_string()
                } else {
                    format!("/home/{}", remote.user.trim())
                }
            })
            .or_else(|| std::env::var("HOME").ok());
        let mut open = self.dir_picker_open;
        let mut cancel = false;
        let mut go: Option<String> = None;
        let mut choose: Option<String> = None;
        let mut create_folder = false;

        egui::Window::new(tr!("Choisir un répertoire"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(600.0)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .frame(
                Frame::new()
                    .fill(pal().panel)
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(16))
                    .stroke(Stroke::new(1.0, pal().border)),
            )
            .show(ctx, |ui| {
                ui.set_width(550.0);
                ui.label(
                    RichText::new(tr!("Environnement : {}", env_label))
                        .size(10.5)
                        .color(pal().faint),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let response = ui.add(
                        TextEdit::singleline(&mut self.dir_path)
                            .hint_text(tr!("/chemin/absolu"))
                            .desired_width(410.0),
                    );
                    if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        go = Some(self.dir_path.clone());
                    }
                    if ui.button(tr!("Aller")).clicked() {
                        go = Some(self.dir_path.clone());
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("..").clicked()
                        && let Some(parent) = snap
                            .dir_listing
                            .as_ref()
                            .and_then(|listing| listing.parent.clone())
                    {
                        go = Some(parent);
                    }
                    if ui.button(tr!("Maison")).clicked()
                        && let Some(home) = home_dir.clone()
                    {
                        go = Some(home);
                    }
                    if ui.button(tr!("Racine")).clicked() {
                        go = Some("/".to_string());
                    }
                    ui.checkbox(&mut self.dir_show_hidden, tr!("Dossiers cachés"));
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr!("Nouveau dossier"))
                            .size(10.5)
                            .color(pal().faint),
                    );
                    ui.add(
                        TextEdit::singleline(&mut self.dir_new_name)
                            .hint_text(tr!("Nom du dossier"))
                            .desired_width(260.0),
                    );
                    let valid = valid_new_dir_name(&self.dir_new_name);
                    if ui
                        .add_enabled(
                            valid && !snap.dir_creating,
                            primary_button(tr!("Créer le dossier")),
                        )
                        .clicked()
                    {
                        create_folder = true;
                    }
                    if snap.dir_creating {
                        ui.spinner();
                    }
                });
                if !self.dir_new_name.trim().is_empty() && !valid_new_dir_name(&self.dir_new_name) {
                    ui.label(
                        RichText::new(tr!("Nom de dossier invalide (évite /, \\ et ..)."))
                            .size(10.0)
                            .color(pal().red),
                    );
                }
                ui.add_space(6.0);

                let listing = snap
                    .dir_listing
                    .clone()
                    .filter(|_| snap.dir_env == self.create_env);
                if let Some(listing) = &listing {
                    ui.label(
                        RichText::new(&listing.path)
                            .monospace()
                            .size(10.5)
                            .color(pal().faint),
                    );
                    if listing.loading {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                RichText::new(tr!("Lecture du répertoire…"))
                                    .size(10.5)
                                    .color(pal().muted),
                            );
                        });
                    }
                    if let Some(err) = &listing.error {
                        ui.label(RichText::new(err).size(10.5).color(pal().red));
                    }
                    ScrollArea::vertical()
                        .id_salt("dir_picker_scroll")
                        .auto_shrink([false, false])
                        .max_height(330.0)
                        .show(ui, |ui| {
                            let mut shown = 0usize;
                            for entry in &listing.entries {
                                if !self.dir_show_hidden && entry.name.starts_with('.') {
                                    continue;
                                }
                                shown += 1;
                                let response = ui.add(
                                    Button::new(
                                        RichText::new(format!("→  {}", entry.name))
                                            .size(12.5)
                                            .color(pal().text),
                                    )
                                    .frame(false)
                                    .min_size(vec2(ui.available_width(), 24.0)),
                                );
                                if response.clicked() {
                                    go = Some(entry.path.clone());
                                }
                            }
                            if shown == 0 && !listing.loading {
                                ui.label(
                                    RichText::new(tr!("Aucun sous-dossier."))
                                        .size(11.0)
                                        .color(pal().muted),
                                );
                            }
                        });
                } else {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            RichText::new(tr!("Chargement…"))
                                .size(11.0)
                                .color(pal().muted),
                        );
                    });
                }

                ui.add_space(8.0);
                ui.separator();
                ui.horizontal(|ui| {
                    let can_choose = listing
                        .as_ref()
                        .is_some_and(|listing| !listing.loading && listing.error.is_none());
                    if ui
                        .add_enabled(can_choose, primary_button(tr!("Choisir ce dossier")))
                        .clicked()
                        && let Some(listing) = &listing
                    {
                        choose = Some(listing.path.clone());
                    }
                    if ui.button(tr!("Annuler")).clicked() {
                        cancel = true;
                    }
                });
            });

        if create_folder {
            let name = self.dir_new_name.trim();
            if valid_new_dir_name(name) {
                let base = snap
                    .dir_listing
                    .as_ref()
                    .filter(|_| snap.dir_env == self.create_env)
                    .map(|listing| listing.path.clone())
                    .unwrap_or_else(|| self.dir_path.clone());
                let path = std::path::Path::new(&base)
                    .join(name)
                    .to_string_lossy()
                    .to_string();
                self.dir_path = path.clone();
                self.send(Command::CreateDir {
                    env: env_id.clone(),
                    path,
                });
            }
        }
        if let Some(path) = go {
            self.dir_path = path.clone();
            self.send(Command::ListDir { env: env_id, path });
        }
        if let Some(path) = choose {
            self.create_dir = path;
            self.create_open = true;
            self.dir_picker_open = false;
        } else if !open || cancel {
            self.dir_picker_open = false;
        }
    }

    fn model_picker_window(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let Some(mut picker) = self.model_picker.clone() else {
            return;
        };
        let mut open = true;
        let mut chosen: Option<Option<ModelRef>> = None;

        let target_env = match &picker.target {
            ModelTarget::Create => self.create_env.clone(),
            ModelTarget::Session { env, .. } => env.clone(),
        };
        let env_snap = snap.env(&target_env);
        let models: &[ModelInfo] = env_snap.map(|env| env.models.as_slice()).unwrap_or(&[]);
        let loading = env_snap
            .map(|env| env.models_loading || (env.models.is_empty() && env.models_error.is_none()))
            .unwrap_or(false);
        let models_error = env_snap.and_then(|env| env.models_error.clone());

        let current = match &picker.target {
            ModelTarget::Create => self.create_model.clone(),
            ModelTarget::Session { env, id } => current_model_ref(snap, env, id),
        };

        egui::Window::new(tr!("Choisir un modèle"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(600.0)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .frame(
                Frame::new()
                    .fill(pal().panel)
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(16))
                    .stroke(Stroke::new(1.0, pal().border)),
            )
            .show(ctx, |ui| {
                ui.set_width(550.0);
                ui.label(
                    RichText::new(tr!(
                        "Environnement : {}",
                        env_snap
                            .map(|env| env.label.clone())
                            .unwrap_or(target_env.clone())
                    ))
                    .size(10.5)
                    .color(pal().faint),
                );
                ui.add_space(4.0);
                ui.add(
                    TextEdit::singleline(&mut picker.search)
                        .hint_text(tr!("Rechercher un modèle, un provider…"))
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(6.0);

                if matches!(picker.target, ModelTarget::Create) {
                    let selected = self.create_model.is_none();
                    if ui
                        .selectable_label(
                            selected,
                            RichText::new(tr!("Défaut OpenCode")).size(13.0).strong(),
                        )
                        .on_hover_text(tr!("OpenCode choisit le modèle par défaut du projet"))
                        .clicked()
                    {
                        chosen = Some(None);
                    }
                    ui.label(
                        RichText::new(tr!(
                            "Modèle par défaut du répertoire de création, recommandé."
                        ))
                        .size(10.5)
                        .color(pal().faint),
                    );
                    ui.separator();
                } else if let Some(model) = &current {
                    ui.label(
                        RichText::new(tr!("Modèle actuel : {}", model.id))
                            .size(10.5)
                            .color(pal().faint),
                    );
                }

                if let Some(usage) = env_snap.and_then(|env| env.usage.as_ref())
                    && let Some(go) = &usage.go
                {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(tr!("Forfait")).size(10.0).color(pal().faint));
                        usage_chip(ui, tr!("5h"), &go.rolling, snap.now, false);
                        usage_chip(ui, tr!("7j"), &go.weekly, snap.now, false);
                        usage_chip(ui, tr!("30j"), &go.monthly, snap.now, false);
                    });
                    ui.add_space(2.0);
                }

                if loading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            RichText::new(tr!("Chargement…"))
                                .size(11.0)
                                .color(pal().muted),
                        );
                    });
                }
                if let Some(err) = &models_error {
                    ui.label(RichText::new(err).size(10.5).color(pal().red));
                }

                let query = picker.search.trim().to_lowercase();
                let mut groups: std::collections::BTreeMap<String, Vec<&ModelInfo>> =
                    std::collections::BTreeMap::new();
                for model in models {
                    if !query.is_empty() {
                        let hay = format!("{} {} {}", model.name, model.id, model.provider_id)
                            .to_lowercase();
                        if !hay.contains(&query) {
                            continue;
                        }
                    }
                    groups
                        .entry(model.provider_id.clone())
                        .or_default()
                        .push(model);
                }
                if let Some(items) = groups.get_mut("opencode-go") {
                    items.sort_by_key(|model| go_request_rank(go_allowance(&model.id)));
                }
                let max_go = models
                    .iter()
                    .filter_map(|model| go_allowance(&model.id).and_then(|a| a.go_requests))
                    .max()
                    .unwrap_or(1)
                    .max(1);
                let max_plus = models
                    .iter()
                    .filter_map(|model| go_allowance(&model.id).and_then(|a| a.go_plus_requests))
                    .max()
                    .unwrap_or(1)
                    .max(1);
                let shown: usize = groups.values().map(Vec::len).sum();
                let go_meter = env_snap
                    .and_then(|env| env.usage.as_ref())
                    .and_then(|usage| usage.go.as_ref());

                ScrollArea::vertical()
                    .id_salt("model_picker_scroll")
                    .auto_shrink([false, false])
                    .max_height(430.0)
                    .show(ui, |ui| {
                        for (provider, items) in &groups {
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                status_dot(ui, pal().accent, false);
                                ui.label(
                                    RichText::new(provider)
                                        .size(12.0)
                                        .strong()
                                        .color(pal().text),
                                );
                                pill(ui, &format!("{}", items.len()), pal().muted);
                                if provider == "opencode-go" {
                                    pill(ui, tr!("GO"), pal().green);
                                    ui.label(
                                        RichText::new(tr!("barres = requêtes / 5 h"))
                                            .size(9.0)
                                            .color(pal().faint),
                                    );
                                }
                            });
                            ui.add_space(2.0);
                            for model in items {
                                let is_current = current.as_ref() == Some(&model.model_ref());
                                let allowance = if provider == "opencode-go" {
                                    go_allowance(&model.id)
                                } else {
                                    None
                                };
                                let mut hover = model.label();
                                if let Some(allowance) = allowance {
                                    let monthly_go = allowance
                                        .go_monthly_usd
                                        .map(|value| format!("${value}"))
                                        .unwrap_or_else(|| "∞".to_string());
                                    let monthly_plus = allowance
                                        .go_plus_monthly_usd
                                        .map(|value| format!("${value}"))
                                        .unwrap_or_else(|| "∞".to_string());
                                    hover = format!(
                                        "{hover}\n{}\n{}",
                                        allowance.name,
                                        tr!(
                                            "Limite mensuelle : Go {} · Go Plus {}",
                                            monthly_go,
                                            monthly_plus
                                        )
                                    );
                                }
                                ui.horizontal(|ui| {
                                    let response = ui
                                        .selectable_label(
                                            is_current,
                                            RichText::new(&model.name).size(13.0).strong(),
                                        )
                                        .on_hover_text(hover);
                                    if response.clicked() {
                                        chosen = Some(Some(model.model_ref()));
                                    }
                                    if is_current {
                                        pill(ui, tr!("ACTUEL"), pal().accent);
                                    }
                                    if let (Some(allowance), Some(go)) = (allowance, go_meter) {
                                        let remaining_go = allowance
                                            .go_requests
                                            .map(|estimate| {
                                                remaining_requests(estimate, &go.rolling)
                                            })
                                            .map(format_number)
                                            .unwrap_or_else(|| "∞".to_string());
                                        let remaining_plus = allowance
                                            .go_plus_requests
                                            .map(|estimate| {
                                                remaining_requests(estimate, &go.rolling)
                                            })
                                            .map(format_number)
                                            .unwrap_or_else(|| "∞".to_string());
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                pill(
                                                    ui,
                                                    &tr!(
                                                        "reste ~{} / {}",
                                                        remaining_go,
                                                        remaining_plus
                                                    ),
                                                    usage_color(
                                                        go.rolling.remaining(),
                                                        go.rolling.limited,
                                                    ),
                                                );
                                            },
                                        );
                                    }
                                });
                                if let Some(allowance) = allowance {
                                    ui.horizontal(|ui| {
                                        ui.add_space(8.0);
                                        request_bar(
                                            ui,
                                            "Go",
                                            allowance.go_requests,
                                            max_go,
                                            pal().accent,
                                            go_meter,
                                        );
                                        ui.add_space(12.0);
                                        request_bar(
                                            ui,
                                            "Go+",
                                            allowance.go_plus_requests,
                                            max_plus,
                                            pal().green,
                                            go_meter,
                                        );
                                    });
                                }
                            }
                        }
                        if shown == 0 && !loading {
                            ui.label(
                                RichText::new(tr!("Aucun modèle ne correspond."))
                                    .size(11.0)
                                    .color(pal().muted),
                            );
                        }
                    });
            });

        if let Some(choice) = chosen {
            match &picker.target {
                ModelTarget::Create => self.create_model = choice,
                ModelTarget::Session { env, id } => {
                    if let Some(model) = choice {
                        self.send(Command::SetModel {
                            env: env.clone(),
                            session_id: id.clone(),
                            model,
                        });
                    }
                }
            }
            self.model_picker = None;
        } else if !open {
            self.model_picker = None;
        }
    }

    fn apply_theme_override(&mut self, ctx: &egui::Context, theme_override: Option<String>) {
        let loaded = crate::theme::load_and_set(theme_override.as_deref());
        crate::theme::install_markdown_colors(&loaded);
        if let Ok(mut shared) = self.shared.lock() {
            shared.theme_override = theme_override;
        }
        self.send(Command::SaveConfig);
        configure_style(ctx);
        let mut cache = CommonMarkCache::default();
        if let Err(err) = cache.add_syntax_theme_from_bytes(
            loaded.syntax_theme_name.clone(),
            loaded.tm_theme.as_bytes(),
        ) {
            eprintln!(
                "[markdown] thème de coloration invalide ({}), repli sur le thème par défaut : {err}",
                loaded.name
            );
        }
        self.markdown_cache = cache;
        self.available_themes = crate::theme::available_themes();
        ctx.request_repaint();
    }

    fn apply_language(&mut self, language: Language) {
        crate::i18n::set_language(language);
        if let Ok(mut shared) = self.shared.lock() {
            shared.language = language;
        }
        if let Some(tray) = &self.tray {
            tray.set_language();
        }
        self.send(Command::SaveConfig);
    }

    fn update_tray(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        if !snap.tray_enabled {
            self.tray = None;
            self.tray_attempted = false;
            return;
        }
        if self.tray.is_none() && !self.tray_attempted {
            self.tray_attempted = true;
            self.tray = crate::tray::Tray::new(ctx.clone());
        }
        if let Some(tray) = &mut self.tray {
            tray.set_status(snap.total_waiting, snap.total_tracked);
        }
        let Some(action) = self.tray.as_ref().and_then(|tray| tray.poll()) else {
            return;
        };
        match action {
            crate::tray::TrayAction::Show => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            crate::tray::TrayAction::Quit => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// Détecte les transitions vers « action requise » et « terminée » pour
    /// envoyer une notification de bureau unique par session.
    fn check_notifications(&mut self, snap: &Snapshot, focused: bool) {
        use std::collections::HashSet;

        let mut waiting = HashSet::new();
        let mut running = HashSet::new();
        for env in &snap.environments {
            for tracked in &env.tracked {
                let key = (env.id.clone(), tracked.id.clone());
                let actions = env
                    .pending_permissions
                    .get(&tracked.id)
                    .copied()
                    .unwrap_or(0)
                    + env.pending_questions.get(&tracked.id).copied().unwrap_or(0);
                if actions > 0 && !tracked.missing {
                    waiting.insert(key);
                } else if tracked.running {
                    running.insert(key);
                }
            }
        }

        if !self.notifications_ready {
            self.waiting_seen = waiting;
            self.running_seen = running;
            self.notifications_ready = true;
            return;
        }

        let open_key = match &self.view {
            View::Detail { env, id } => Some((env.clone(), id.clone())),
            View::Dashboard => None,
        };
        let should_notify = |key: &(String, String)| !(focused && open_key.as_ref() == Some(key));

        if snap.notifications {
            let mut new_waiting: Vec<(String, String)> = waiting
                .difference(&self.waiting_seen)
                .filter(|key| should_notify(key))
                .cloned()
                .collect();
            new_waiting.sort();
            for key in new_waiting.iter().take(3) {
                if let Some((env, tracked)) = find_tracked(snap, key) {
                    self.notifier.send(
                        tr!("Action requise : {}", truncate_chars(&tracked.title(), 80)),
                        format!("{}\n{}", env.label, tr!("attend une réponse")),
                    );
                }
            }
            if new_waiting.len() > 3 {
                self.notifier.send(
                    tr!("{} sessions nécessitent une action", new_waiting.len()),
                    tr!("Ouvre OpenCode Manager pour répondre."),
                );
            }

            let mut finished: Vec<(String, String)> = self
                .running_seen
                .difference(&running)
                .filter(|key| !waiting.contains(*key))
                .filter(|key| should_notify(key))
                .cloned()
                .collect();
            finished.sort();
            for key in finished.iter().take(3) {
                if let Some((env, tracked)) = find_tracked(snap, key) {
                    let summary = if tracked.outcome.as_deref() == Some("failed") {
                        tr!(
                            "Session en échec : {}",
                            truncate_chars(&tracked.title(), 80)
                        )
                    } else {
                        tr!(
                            "Session terminée : {}",
                            truncate_chars(&tracked.title(), 80)
                        )
                    };
                    self.notifier.send(summary, env.label.clone());
                }
            }
        }

        self.waiting_seen = waiting;
        self.running_seen = running;
    }

    fn apply_notifications(&mut self, enabled: bool) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.notifications = enabled;
        }
        self.send(Command::SaveConfig);
    }

    fn apply_tray(&mut self, enabled: bool) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.tray_enabled = enabled;
        }
        self.send(Command::SaveConfig);
    }

    /// Sauvegarde le brouillon de la session quittée et restaure celui de la
    /// session ouverte. Appelé à chaque frame : les changements de vue faits
    /// pendant le rendu sont ainsi pris en compte sans code spécial.
    fn sync_draft(&mut self) {
        let current = match &self.view {
            View::Detail { env, id } => Some((env.clone(), id.clone())),
            View::Dashboard => None,
        };
        if current == self.draft_session {
            return;
        }
        if let Some(previous) = self.draft_session.take() {
            if self.input.trim().is_empty() {
                self.drafts.remove(&previous);
            } else {
                self.drafts.insert(previous, self.input.clone());
            }
        }
        self.input = current
            .as_ref()
            .and_then(|key| self.drafts.get(key).cloned())
            .unwrap_or_default();
        self.draft_session = current;
    }

    fn settings_window(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let mut open = self.settings_open;
        let mut close = false;
        let mut language = snap.language;
        let mut notifications = snap.notifications;
        let mut tray_enabled = snap.tray_enabled;
        let mut add_env = false;
        let mut remove_env: Option<String> = None;
        let mut connect_env: Option<String> = None;
        let mut disconnect_env: Option<String> = None;

        egui::Window::new(tr!("Paramètres"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(640.0)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .frame(
                Frame::new()
                    .fill(pal().panel)
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(16))
                    .stroke(Stroke::new(1.0, pal().border)),
            )
            .show(ctx, |ui| {
                ScrollArea::vertical()
                    .id_salt("settings_scroll")
                    .auto_shrink([false, false])
                    .max_height(650.0)
                    .show(ui, |ui| {
                        ui.set_width(590.0);

                        // --- Environnements --------------------------------
                        ui.label(
                            RichText::new(tr!("Environnements"))
                                .size(11.0)
                                .strong()
                                .color(pal().faint),
                        );
                        ui.label(
                            RichText::new(tr!(
                                "Le local est toujours présent. Chaque environnement SSH ajoute ses propres sessions, affichées dans une section séparée."
                            ))
                            .size(10.5)
                            .color(pal().muted),
                        );
                        ui.add_space(6.0);

                        for env in &snap.environments {
                            Frame::new()
                                .fill(pal().bg)
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(10, 7))
                                .stroke(Stroke::new(1.0, pal().border))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let (color, pulse) = if env.connecting {
                                            (pal().amber, true)
                                        } else if env.connected {
                                            (pal().green, env.live)
                                        } else if env.error.is_some() {
                                            (pal().red, false)
                                        } else {
                                            (pal().faint, false)
                                        };
                                        status_dot(ui, color, pulse);
                                        ui.label(
                                            RichText::new(&env.label)
                                                .size(13.0)
                                                .strong()
                                                .color(pal().text),
                                        );
                                        pill(
                                            ui,
                                            if env.is_local { tr!("LOCAL") } else { tr!("SSH") },
                                            if env.is_local { pal().accent } else { pal().muted },
                                        );
                                        ui.label(
                                            RichText::new(&env.host_label)
                                                .size(10.0)
                                                .color(pal().faint),
                                        );
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if !env.is_local {
                                                    if ui
                                                        .add(
                                                            Button::new(
                                                                RichText::new(tr!("Retirer"))
                                                                    .size(11.0)
                                                                    .color(pal().red),
                                                            )
                                                            .fill(pal().red.gamma_multiply(0.08))
                                                            .corner_radius(6),
                                                        )
                                                        .clicked()
                                                    {
                                                        remove_env = Some(env.id.clone());
                                                    }
                                                    if env.connected {
                                                        if ui
                                                            .add(Button::new(
                                                                RichText::new(tr!("Déconnecter"))
                                                                    .size(11.0),
                                                            ))
                                                            .clicked()
                                                        {
                                                            disconnect_env = Some(env.id.clone());
                                                        }
                                                    } else if ui
                                                        .add(Button::new(
                                                            RichText::new(tr!("Connecter"))
                                                                .size(11.0),
                                                        ))
                                                        .clicked()
                                                    {
                                                        connect_env = Some(env.id.clone());
                                                    }
                                                }
                                            },
                                        );
                                    });
                                    if let Some(err) = &env.error {
                                        ui.label(
                                            RichText::new(err).size(10.0).color(pal().red),
                                        );
                                    }
                                });
                            ui.add_space(4.0);
                        }

                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(tr!("Ajouter un environnement SSH"))
                                .size(11.0)
                                .strong()
                                .color(pal().faint),
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(tr!("Nom"));
                            ui.add(
                                TextEdit::singleline(&mut self.settings_name)
                                    .hint_text(tr!("facultatif (ex. serveur de build)"))
                                    .desired_width(300.0),
                            );
                        });
                        remote_form(ui, &mut self.settings_remote);
                        ui.label(
                            RichText::new(tr!(
                                "La clé d'hôte est vérifiée via ~/.ssh/known_hosts (TOFU). Le mot de passe SSH est stocké dans le fichier de configuration local (chmod 600)."
                            ))
                            .size(10.0)
                            .color(pal().faint),
                        );

                        let can_add = self.settings_remote.validate().is_ok();
                        ui.add_space(6.0);
                        if ui
                            .add_enabled(
                                can_add,
                                primary_button(tr!("Ajouter et connecter")),
                            )
                            .clicked()
                        {
                            add_env = true;
                        }
                        if !can_add
                            && !self.settings_remote.host.trim().is_empty()
                            && let Err(err) = self.settings_remote.validate()
                        {
                            ui.label(RichText::new(err.to_string()).size(10.0).color(pal().red));
                        }

                        ui.add_space(12.0);
                        ui.separator();
                        ui.add_space(10.0);

                        // --- Notifications --------------------------------
                        ui.label(
                            RichText::new(tr!("Notifications"))
                                .size(11.0)
                                .strong()
                                .color(pal().faint),
                        );
                        ui.add_space(6.0);
                        ui.checkbox(
                            &mut notifications,
                            tr!("Notifications de bureau (question, permission, fin de session)"),
                        );
                        ui.checkbox(
                            &mut tray_enabled,
                            tr!("Icône dans la barre système"),
                        );
                        if ui
                            .add(Button::new(
                                RichText::new(tr!("Tester les notifications")).size(11.0),
                            ))
                            .clicked()
                        {
                            self.notifier.send(
                                tr!("OpenCode Manager"),
                                tr!("Ceci est une notification de test."),
                            );
                        }

                        ui.add_space(12.0);
                        ui.separator();
                        ui.add_space(10.0);

                        // --- Langue ----------------------------------------
                        ui.label(
                            RichText::new(tr!("Langue"))
                                .size(11.0)
                                .strong()
                                .color(pal().faint),
                        );
                        ui.add_space(6.0);
                        ui.radio_value(
                            &mut language,
                            Language::Fr,
                            crate::i18n::tr(Language::Fr.label()),
                        );
                        ui.radio_value(
                            &mut language,
                            Language::En,
                            crate::i18n::tr(Language::En.label()),
                        );

                        ui.add_space(12.0);
                        ui.separator();
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(Button::new(
                                    RichText::new(tr!("Rafraîchir")).size(12.0),
                                ))
                                .on_hover_text(tr!(
                                    "Recharger l'état de toutes les sessions"
                                ))
                                .clicked()
                            {
                                self.send(Command::RefreshAll);
                            }
                            ui.label(
                                RichText::new(format!(
                                    "{} {}",
                                    tr!("Version"),
                                    env!("CARGO_PKG_VERSION")
                                ))
                                .size(10.5)
                                .color(pal().faint),
                            );
                        });
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(tr!("Thème"))
                                .size(11.0)
                                .strong()
                                .color(pal().faint),
                        );
                        let followed = crate::theme::followed_theme_name();
                        let mut selected_theme = snap.theme_override.clone();
                        let selected_label = match &selected_theme {
                            None => tr!("Suivre OpenCode ({})", followed),
                            Some(name) => name.clone(),
                        };
                        ui.horizontal(|ui| {
                            egui::ComboBox::from_id_salt("theme_choice")
                                .selected_text(selected_label)
                                .width(320.0)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut selected_theme,
                                        None,
                                        tr!("Suivre OpenCode ({})", followed),
                                    );
                                    ScrollArea::vertical()
                                        .id_salt("theme_choice_scroll")
                                        .max_height(280.0)
                                        .show(ui, |ui| {
                                            for name in &snap.available_themes {
                                                ui.selectable_value(
                                                    &mut selected_theme,
                                                    Some(name.clone()),
                                                    name,
                                                );
                                            }
                                        });
                                });
                            if ui
                                .add(Button::new(RichText::new(tr!("Recharger")).size(11.5)))
                                .clicked()
                            {
                                self.pending_theme = Some(snap.theme_override.clone());
                            }
                        });
                        if selected_theme != snap.theme_override {
                            self.pending_theme = Some(selected_theme);
                        }
                        ui.label(
                            RichText::new(format!(
                                "{} · {}",
                                cli_theme().name,
                                if cli_theme().dark { "dark" } else { "light" }
                            ))
                            .size(11.5)
                            .color(pal().text),
                        );

                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(tr!(
                                "D'autres options seront ajoutées prochainement."
                            ))
                            .size(11.0)
                            .color(pal().muted),
                        );
                    });

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);
                if ui.button(tr!("Fermer")).clicked() {
                    close = true;
                }
            });

        if language != snap.language {
            self.apply_language(language);
        }
        if notifications != snap.notifications {
            self.apply_notifications(notifications);
        }
        if tray_enabled != snap.tray_enabled {
            self.apply_tray(tray_enabled);
        }
        if let Some(env) = connect_env {
            self.send(Command::ConnectEnvironment(env));
        }
        if let Some(env) = disconnect_env {
            self.send(Command::DisconnectEnvironment(env));
        }
        if let Some(env) = remove_env {
            self.confirm_remove_env = Some(env);
        }
        if add_env {
            let config = EnvironmentConfig::from_remote(
                self.settings_remote.clone(),
                Some(self.settings_name.clone()),
            );
            self.settings_name.clear();
            self.send(Command::AddEnvironment(config));
        }
        self.settings_open = open && !close;
    }

    fn picker(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let mut open = self.picker_open;
        let mut add: Option<(String, String)> = None;
        let mut switch_env: Option<String> = None;
        let env_id = self.picker_env.clone();
        let env_snap = snap.env(&env_id);
        let env_label = env_snap
            .map(|env| env.label.clone())
            .unwrap_or_else(|| env_id.clone());
        egui::Window::new(tr!("Suivre une session"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size(vec2(780.0, 600.0))
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .frame(
                Frame::new()
                    .fill(pal().panel)
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(14))
                    .stroke(Stroke::new(1.0, pal().border)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(tr!("Environnement"));
                    egui::ComboBox::from_id_salt("picker_env_choice")
                        .selected_text(env_label)
                        .width(220.0)
                        .show_ui(ui, |ui| {
                            for env in &snap.environments {
                                let label = format!(
                                    "{}  ({})",
                                    env.label,
                                    if env.is_local { tr!("local") } else { tr!("SSH") }
                                );
                                if ui
                                    .selectable_label(env.id == self.picker_env, label)
                                    .clicked()
                                    && env.id != self.picker_env
                                {
                                    switch_env = Some(env.id.clone());
                                }
                            }
                        });
                    ui.add(
                        TextEdit::singleline(&mut self.picker_search)
                            .hint_text(tr!("Rechercher un titre, un dossier, un ID…"))
                            .desired_width(260.0),
                    );
                    if ui.button(tr!("Rafraîchir")).clicked() {
                        self.send(Command::RefreshCatalog(env_id.clone()));
                    }
                    ui.checkbox(&mut self.picker_show_all, tr!("Inclure les sous-agents"));
                    if env_snap.is_some_and(|env| env.catalog_loading) {
                        ui.spinner();
                    }
                });
                if let Some(err) = env_snap.and_then(|env| env.catalog_error.clone()) {
                    ui.add_space(4.0);
                    ui.label(RichText::new(err).size(11.5).color(pal().red));
                }
                if let Some(env) = env_snap
                    && !env.connected
                {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(tr!(
                            "Cet environnement n'est pas connecté. Reconnecte-le pour lister ses sessions."
                        ))
                        .size(11.0)
                        .color(pal().amber),
                    );
                }
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(6.0);

                let query = self.picker_search.trim().to_lowercase();
                let mut shown = 0usize;
                ScrollArea::vertical()
                    .id_salt("picker_scroll")
                    .auto_shrink([false, false])
                    .max_height(480.0)
                    .show(ui, |ui| {
                        let catalog = env_snap
                            .map(|env| env.catalog.as_slice())
                            .unwrap_or(&[]);
                        for session in catalog {
                            if !self.picker_show_all && session.parent_id.is_some() {
                                continue;
                            }
                            if !query.is_empty() {
                                let hay = format!(
                                    "{} {} {} {}",
                                    session.title, session.directory, session.id, session.agent
                                )
                                .to_lowercase();
                                if !hay.contains(&query) {
                                    continue;
                                }
                            }
                            shown += 1;
                            let tracked = snap
                                .tracked
                                .iter()
                                .any(|t| t.id == session.id && t.host == env_id);
                            Frame::new()
                                .fill(pal().card)
                                .corner_radius(CornerRadius::same(9))
                                .inner_margin(Margin::symmetric(12, 9))
                                .stroke(Stroke::new(1.0, pal().border))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let (color, label) = catalog_status(session, env_snap);
                                        status_dot(ui, color, false);
                                        ui.vertical(|ui| {
                                            ui.add(
                                                Label::new(
                                                    RichText::new(session.display_title())
                                                        .size(13.5)
                                                        .strong()
                                                        .color(pal().text),
                                                )
                                                .truncate(),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "{}  ·  {}  ·  {}",
                                                    session.dir_label(),
                                                    session.agent,
                                                    session.short_id()
                                                ))
                                                .size(10.5)
                                                .color(pal().muted),
                                            );
                                        });
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if tracked {
                                                    pill(ui, tr!("SUIVIE"), pal().accent);
                                                } else if ui
                                                    .add(
                                                        Button::new(
                                                            RichText::new(tr!("Suivre"))
                                                                .size(12.0)
                                                                .strong()
                                                                .color(pal().on_accent),
                                                        )
                                                        .fill(pal().accent)
                                                        .corner_radius(7),
                                                    )
                                                    .clicked()
                                                {
                                                    add = Some((env_id.clone(), session.id.clone()));
                                                }
                                                ui.label(
                                                    RichText::new(label).size(10.0).color(color),
                                                );
                                            },
                                        );
                                    });
                                });
                            ui.add_space(6.0);
                        }
                        if shown == 0 {
                            ui.add_space(24.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new(tr!("Aucune session ne correspond."))
                                        .size(12.0)
                                        .color(pal().muted),
                                );
                            });
                        }
                    });
            });

        if let Some(env) = switch_env {
            self.picker_env = env.clone();
            self.send(Command::RefreshCatalog(env));
        }
        if let Some((env, id)) = add {
            self.send(Command::AddTrack { env, id });
            open = false;
        }
        self.picker_open = open;
    }

    // -----------------------------------------------------------------------
    // Confirmation de fin de suivi
    // -----------------------------------------------------------------------

    fn maybe_refresh_usage(
        &mut self,
        env_id: &str,
        usage_updated: i64,
        usage_loading: bool,
        now: i64,
    ) {
        if usage_loading {
            return;
        }
        let stale = usage_updated == 0 || now.saturating_sub(usage_updated) > 60_000;
        let recent = self
            .usage_requested
            .get(env_id)
            .is_some_and(|requested| requested.elapsed() < Duration::from_secs(30));
        if stale && !recent {
            self.usage_requested
                .insert(env_id.to_string(), Instant::now());
            self.send(Command::RefreshUsage(env_id.to_string()));
        }
    }

    fn start_pairing(&mut self) {
        let (tx, rx) = mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("opencode-pair".into())
            .spawn(move || {
                let _ = tx.send(crate::pairing::run(true));
            });
        self.pair_rx = Some(rx);
        self.pair_state = PairState::Running;
    }

    fn poll_pairing(&mut self) {
        let Some(rx) = &self.pair_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(info)) => {
                self.pair_state = PairState::Ready(info);
                self.pair_rx = None;
            }
            Ok(Err(err)) => {
                self.pair_state = PairState::Error(err);
                self.pair_rx = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.pair_state = PairState::Error(
                    tr!("La commande d'appairage s'est arrêtée de façon inattendue.").to_string(),
                );
                self.pair_rx = None;
            }
        }
    }

    fn pair_window(&mut self, ctx: &egui::Context) {
        let mut open = self.pair_open;
        let mut start = false;
        let mut close = false;
        let running = matches!(self.pair_state, PairState::Running);

        egui::Window::new(tr!("Connecter un appareil"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(500.0)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .frame(
                Frame::new()
                    .fill(pal().panel)
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(16))
                    .stroke(Stroke::new(1.0, pal().border)),
            )
            .show(ctx, |ui| {
                ui.set_width(470.0);
                ui.label(
                    RichText::new(tr!(
                        "Génère un lien et un QR code pour connecter un téléphone ou une tablette à OpenCode."
                    ))
                    .size(12.0)
                    .color(pal().muted),
                );
                ui.label(
                    RichText::new(tr!(
                        "L'appairage utilise le service OpenCode local de cette machine."
                    ))
                    .size(10.0)
                    .color(pal().faint),
                );
                ui.add_space(8.0);
                Frame::new()
                    .fill(pal().amber.gamma_multiply(0.08))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(10, 8))
                    .stroke(Stroke::new(1.0, pal().amber.gamma_multiply(0.4)))
                    .show(ui, |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(tr!(
                                    "Le mode --remote expose temporairement ton serveur sur Internet via OpenTunnel. Les liens sont à usage unique et expirent après 5 minutes."
                                ))
                                .size(10.5)
                                .color(pal().amber),
                            )
                            .wrap_mode(TextWrapMode::Wrap),
                        );
                    });
                ui.add_space(10.0);

                match &self.pair_state {
                    PairState::Idle => {
                        ui.label(
                            RichText::new(tr!("Aucun lien généré pour l'instant."))
                                .size(11.0)
                                .color(pal().muted),
                        );
                    }
                    PairState::Running => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                RichText::new(tr!("Création du lien distant…"))
                                    .size(11.5)
                                    .color(pal().muted),
                            );
                        });
                    }
                    PairState::Ready(info) => {
                        let remaining = info.remaining();
                        if remaining.is_zero() {
                            ui.label(
                                RichText::new(tr!("Lien expiré, régénère-le."))
                                    .size(11.5)
                                    .color(pal().red),
                            );
                        } else {
                            ui.vertical_centered(|ui| {
                                qr_widget(ui, &info.url, 260.0);
                            });
                            ui.add_space(4.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new(tr!("Scanne ce QR code avec ton téléphone."))
                                        .size(11.0)
                                        .color(pal().muted),
                                );
                            });
                        }
                        ui.add_space(6.0);
                        Frame::new()
                            .fill(pal().bg)
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(8, 6))
                            .stroke(Stroke::new(1.0, pal().border))
                            .show(ui, |ui| {
                                ui.add(
                                    Label::new(
                                        RichText::new(&info.url)
                                            .monospace()
                                            .size(10.0)
                                            .color(pal().text),
                                    )
                                    .wrap_mode(TextWrapMode::Wrap),
                                );
                            });
                        ui.horizontal(|ui| {
                            if ui.button(tr!("Copier le lien")).clicked() {
                                ui.ctx().copy_text(info.url.clone());
                            }
                            if !remaining.is_zero() {
                                ui.label(
                                    RichText::new(tr!(
                                        "Expire dans {}",
                                        format_duration(remaining.as_millis() as i64)
                                    ))
                                    .size(10.0)
                                    .color(pal().faint),
                                );
                            }
                        });
                        if info.urls.len() > 1 {
                            CollapsingHeader::new(
                                RichText::new(tr!("Autres liens")).size(10.5),
                            )
                            .id_salt("pair_other_links")
                            .show(ui, |ui| {
                                for url in &info.urls {
                                    ui.add(
                                        Label::new(
                                            RichText::new(url)
                                                .monospace()
                                                .size(9.5)
                                                .color(pal().muted),
                                        )
                                        .wrap_mode(TextWrapMode::Wrap),
                                    );
                                }
                            });
                        }
                    }
                    PairState::Error(err) => {
                        ui.add(
                            Label::new(RichText::new(err).size(11.0).color(pal().red))
                                .wrap_mode(TextWrapMode::Wrap),
                        );
                    }
                }

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let label = match self.pair_state {
                        PairState::Idle => tr!("Générer le QR code"),
                        _ => tr!("Régénérer"),
                    };
                    if ui
                        .add_enabled(!running, primary_button(label))
                        .clicked()
                    {
                        start = true;
                    }
                    if ui.button(tr!("Fermer")).clicked() {
                        close = true;
                    }
                    if let PairState::Ready(info) = &self.pair_state
                        && !info.remaining().is_zero()
                    {
                        ui.label(
                            RichText::new(tr!("Prêt à scanner."))
                                .size(10.0)
                                .color(pal().green),
                        );
                    }
                });
            });

        if start {
            self.start_pairing();
        }
        self.pair_open = open && !close;
    }

    fn usage_window(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let mut open = self.usage_open;
        let mut refresh: Option<String> = None;

        egui::Window::new(tr!("Forfait OpenCode Go"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(620.0)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .frame(
                Frame::new()
                    .fill(pal().panel)
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(16))
                    .stroke(Stroke::new(1.0, pal().border)),
            )
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(tr!(
                        "Quotas OpenCode Go sur les fenêtres 5 h, hebdomadaire et mensuelle. Le pourcentage affiché est le reste disponible."
                    ))
                    .size(11.0)
                    .color(pal().muted),
                );
                ui.add_space(8.0);
                ScrollArea::vertical()
                    .id_salt("usage_scroll")
                    .max_height(520.0)
                    .show(ui, |ui| {
                        for env in &snap.environments {
                            let usage = env.usage.as_ref();
                            Frame::new()
                                .fill(pal().bg)
                                .corner_radius(CornerRadius::same(9))
                                .inner_margin(Margin::symmetric(12, 10))
                                .stroke(Stroke::new(1.0, pal().border))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&env.label)
                                                .size(13.5)
                                                .strong()
                                                .color(pal().text),
                                        );
                                        pill(
                                            ui,
                                            if env.is_local { tr!("LOCAL") } else { tr!("SSH") },
                                            if env.is_local { pal().accent } else { pal().muted },
                                        );
                                        if let Some(usage) = usage
                                            && let Some(name) = &usage.workspace_name
                                        {
                                            ui.label(
                                                RichText::new(name).size(10.0).color(pal().faint),
                                            );
                                        }
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if ui
                                                    .add(Button::new(
                                                        RichText::new(tr!("Actualiser")).size(11.0),
                                                    ))
                                                    .clicked()
                                                {
                                                    refresh = Some(env.id.clone());
                                                }
                                                if env.usage_loading {
                                                    ui.spinner();
                                                }
                                            },
                                        );
                                    });

                                    if let Some(usage) = usage
                                        && let Some(go) = &usage.go
                                    {
                                        usage_meter_row(ui, tr!("5 heures"), &go.rolling, snap.now);
                                        usage_meter_row(ui, tr!("Hebdomadaire"), &go.weekly, snap.now);
                                        usage_meter_row(ui, tr!("Mensuel"), &go.monthly, snap.now);
                                        ui.add_space(3.0);
                                        ui.horizontal(|ui| {
                                            if let Some(url) = &usage.usage_url {
                                                ui.hyperlink_to(
                                                    tr!("Ouvrir le suivi sur opencode.ai"),
                                                    url,
                                                );
                                            } else {
                                                ui.hyperlink_to(
                                                    tr!("Voir les forfaits OpenCode Go"),
                                                    "https://opencode.ai/go",
                                                );
                                            }
                                            if env.usage_updated > 0 {
                                                ui.label(
                                                    RichText::new(tr!(
                                                        "actualisé {}",
                                                        format_ago(env.usage_updated, snap.now)
                                                    ))
                                                    .size(9.5)
                                                    .color(pal().faint),
                                                );
                                            }
                                        });
                                    } else if env.usage_loading {
                                        ui.horizontal(|ui| {
                                            ui.spinner();
                                            ui.label(
                                                RichText::new(tr!("Chargement du forfait…"))
                                                    .size(11.0)
                                                    .color(pal().muted),
                                            );
                                        });
                                    } else {
                                        ui.label(
                                            RichText::new(tr!(
                                                "Forfait indisponible : connecte-toi à OpenCode Console (ou ta clé OpenCode Go a peut-être expiré)."
                                            ))
                                            .size(10.5)
                                            .color(pal().amber),
                                        );
                                    }
                                    if let Some(err) = &env.usage_error {
                                        ui.label(
                                            RichText::new(err).size(10.0).color(pal().red),
                                        );
                                    }
                                });
                            ui.add_space(8.0);
                        }
                    });
            });

        if let Some(env) = refresh {
            self.send(Command::RefreshUsage(env));
        }
        self.usage_open = open;
    }

    fn rename_dialog(&mut self, ctx: &egui::Context) {
        let Some(target) = self.rename.clone() else {
            return;
        };
        let mut open = true;
        let mut submit = false;
        let mut cancel = false;

        egui::Window::new(tr!("Renommer la session"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(460.0)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .frame(
                Frame::new()
                    .fill(pal().panel)
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(16))
                    .stroke(Stroke::new(1.0, pal().border)),
            )
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(
                    RichText::new(tr!("Le nouveau titre est enregistré dans OpenCode."))
                        .size(11.0)
                        .color(pal().muted),
                );
                ui.add_space(6.0);
                let response = ui.add(
                    TextEdit::singleline(&mut self.rename_input)
                        .hint_text(tr!("Titre de la session"))
                        .desired_width(f32::INFINITY),
                );
                if self.rename_focus {
                    response.request_focus();
                    self.rename_focus = false;
                }
                if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    submit = true;
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let can = !self.rename_input.trim().is_empty();
                    if ui
                        .add_enabled(can, primary_button(tr!("Renommer")))
                        .clicked()
                    {
                        submit = true;
                    }
                    if ui.button(tr!("Annuler")).clicked() {
                        cancel = true;
                    }
                });
            });

        if submit {
            let title = self.rename_input.trim().to_string();
            if !title.is_empty() {
                self.send(Command::RenameSession {
                    env: target.env,
                    id: target.id,
                    title,
                });
            }
            self.rename = None;
        } else if !open || cancel {
            self.rename = None;
        }
    }

    fn confirm_remove_dialog(&mut self, ctx: &egui::Context, snap: &Snapshot, id: &str) {
        let title = snap
            .tracked
            .iter()
            .find(|t| t.id == id)
            .map(Tracked::title)
            .or_else(|| snap.detail.as_ref().map(|d| d.title()))
            .unwrap_or_else(|| id.to_string());

        let mut open = true;
        let mut decide = None;
        egui::Window::new(tr!("Ne plus suivre cette session ?"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .frame(
                Frame::new()
                    .fill(pal().panel)
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(16))
                    .stroke(Stroke::new(1.0, pal().border)),
            )
            .show(ctx, |ui| {
                ui.set_max_width(360.0);
                ui.label(RichText::new(title).size(14.0).strong().color(pal().text));
                ui.add_space(6.0);
                ui.label(
                        RichText::new(tr!("La session continue de tourner dans OpenCode. Elle disparaîtra simplement de ton tableau de bord.",))
                    .size(12.0)
                    .color(pal().muted),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            Button::new(
                                RichText::new(tr!("Ne plus suivre"))
                                    .size(13.0)
                                    .strong()
                                    .color(pal().on_destructive),
                            )
                            .fill(pal().red)
                            .corner_radius(8)
                            .min_size(vec2(0.0, 30.0)),
                        )
                        .clicked()
                    {
                        decide = Some(true);
                    }
                    if ui.button(tr!("Annuler")).clicked() {
                        decide = Some(false);
                    }
                });
            });

        match decide {
            Some(true) => {
                self.send(Command::RemoveTrack(id.to_string()));
                if let View::Detail { id: open_id, .. } = &self.view
                    && open_id == id
                {
                    self.view = View::Dashboard;
                }
                self.confirm_remove = None;
            }
            Some(false) => self.confirm_remove = None,
            None => {
                if !open {
                    self.confirm_remove = None;
                }
            }
        }
    }

    fn confirm_remove_env_dialog(&mut self, ctx: &egui::Context, snap: &Snapshot, env_id: &str) {
        let label = snap
            .env(env_id)
            .map(|env| env.label.clone())
            .unwrap_or_else(|| env_id.to_string());
        let sessions = snap.env(env_id).map(|env| env.tracked.len()).unwrap_or(0);

        let mut open = true;
        let mut decide = None;
        egui::Window::new(tr!("Quitter cet environnement ?"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .frame(
                Frame::new()
                    .fill(pal().panel)
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(16))
                    .stroke(Stroke::new(1.0, pal().border)),
            )
            .show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.label(RichText::new(label).size(14.0).strong().color(pal().text));
                ui.add_space(6.0);
                ui.label(
                    RichText::new(tr!(
                        "La connexion sera fermée et les {} session(s) suivie(s) sur cet environnement disparaîtront du tableau de bord. Les sessions continuent d'exister côté OpenCode.",
                        sessions
                    ))
                    .size(12.0)
                    .color(pal().muted),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            Button::new(
                                RichText::new(tr!("Quitter"))
                                    .size(13.0)
                                    .strong()
                                    .color(pal().on_destructive),
                            )
                            .fill(pal().red)
                            .corner_radius(8)
                            .min_size(vec2(0.0, 30.0)),
                        )
                        .clicked()
                    {
                        decide = Some(true);
                    }
                    if ui.button(tr!("Annuler")).clicked() {
                        decide = Some(false);
                    }
                });
            });

        match decide {
            Some(true) => {
                self.send(Command::RemoveEnvironment(env_id.to_string()));
                if let View::Detail { env, .. } = &self.view
                    && env == env_id
                {
                    self.view = View::Dashboard;
                    self.send(Command::CloseDetail);
                }
                self.confirm_remove_env = None;
            }
            Some(false) => self.confirm_remove_env = None,
            None => {
                if !open {
                    self.confirm_remove_env = None;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Composants et helpers
// ---------------------------------------------------------------------------

fn qr_widget(ui: &mut Ui, text: &str, target: f32) {
    let Ok(qr) = QrCode::encode_text(text, QrCodeEcc::Medium) else {
        ui.label(
            RichText::new(tr!("Impossible de générer le QR code."))
                .size(11.0)
                .color(pal().red),
        );
        return;
    };
    let modules = qr.size();
    let quiet = 4;
    let total = modules + quiet * 2;
    let module = (target / total as f32).floor().max(1.0);
    let side = module * total as f32;
    let (rect, _) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(3), Color32::WHITE);
    for y in 0..modules {
        for x in 0..modules {
            if qr.get_module(x, y) {
                let min = rect.min + vec2((x + quiet) as f32 * module, (y + quiet) as f32 * module);
                painter.rect_filled(
                    Rect::from_min_size(min, vec2(module, module)),
                    CornerRadius::same(0),
                    Color32::BLACK,
                );
            }
        }
    }
}

fn go_request_rank(allowance: Option<&crate::model::GoModelAllowance>) -> (u8, u64) {
    match allowance {
        Some(allowance) => match allowance.go_requests {
            None => (0u8, 0u64),
            Some(requests) => (1u8, u64::MAX - requests),
        },
        None => (2u8, 0u64),
    }
}

fn request_bar(
    ui: &mut Ui,
    label: &str,
    estimate: Option<u64>,
    max: u64,
    color: Color32,
    meter: Option<&crate::model::GoUsage>,
) {
    let fraction = estimate
        .map(|value| (value as f32 / max.max(1) as f32).clamp(0.0, 1.0))
        .unwrap_or(1.0);
    ui.label(RichText::new(label).size(9.0).strong().color(color));
    let (rect, _) = ui.allocate_exact_size(vec2(118.0, 7.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(3), pal().border);
    if fraction > 0.0 {
        let filled = Rect::from_min_size(rect.min, vec2(rect.width() * fraction, rect.height()));
        ui.painter()
            .rect_filled(filled, CornerRadius::same(3), color);
    }
    let number = estimate
        .map(format_number)
        .unwrap_or_else(|| "∞".to_string());
    let response = ui.label(RichText::new(number).size(9.0).color(pal().muted));
    if let (Some(estimate), Some(go)) = (estimate, meter) {
        let plan = if label == "Go" { "Go" } else { "Go Plus" };
        let remaining = remaining_requests(estimate, &go.rolling);
        response.on_hover_text(tr!(
            "{} : {} requêtes / 5 h — reste ~{}",
            plan,
            format_number(estimate),
            format_number(remaining)
        ));
    }
}

fn usage_color(remaining: f32, limited: bool) -> Color32 {
    if limited || remaining <= 10.0 {
        pal().red
    } else if remaining <= 30.0 {
        pal().amber
    } else {
        pal().green
    }
}

fn quota_reset_label(resets_at: Option<i64>, now: i64) -> Option<String> {
    let resets_at = resets_at?;
    if resets_at <= now {
        Some(tr!("reset imminent").to_string())
    } else {
        Some(tr!("reste {}", format_duration(resets_at - now)))
    }
}

fn valid_new_dir_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty() && name != "." && name != ".." && !name.contains('/') && !name.contains('\\')
}

fn usage_lines(ui: &mut Ui, go: &crate::model::GoUsage, now: i64) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        usage_line(ui, tr!("5h"), &go.rolling, now);
        usage_line(ui, tr!("7j"), &go.weekly, now);
        usage_line(ui, tr!("30j"), &go.monthly, now);
    });
}

fn usage_line(ui: &mut Ui, label: &str, meter: &UsageMeter, now: i64) {
    let remaining = meter.remaining();
    let color = usage_color(remaining, meter.limited);
    ui.horizontal(|ui| {
        ui.add_sized(
            [34.0, 16.0],
            Label::new(RichText::new(label).size(10.0).strong().color(color)),
        );
        let percent = format!("{remaining:.0}%");
        ui.label(
            RichText::new(tr!("{} restant", percent))
                .size(10.0)
                .strong()
                .color(color),
        );
        if let Some(reset) = quota_reset_label(meter.resets_at, now) {
            ui.label(
                RichText::new(format!("· {reset}"))
                    .size(9.5)
                    .color(pal().faint),
            );
        }
    });
}

fn usage_chip(ui: &mut Ui, label: &str, meter: &UsageMeter, now: i64, show_reset: bool) {
    let remaining = meter.remaining();
    let color = usage_color(remaining, meter.limited);
    let mut text = format!("{label} {remaining:.0}%");
    if show_reset && let Some(reset) = quota_reset_label(meter.resets_at, now) {
        text.push_str(" · ");
        text.push_str(&reset);
    }
    pill(ui, &text, color);
}

fn usage_meter_row(ui: &mut Ui, label: &str, meter: &UsageMeter, now: i64) {
    let remaining = meter.remaining();
    let color = usage_color(remaining, meter.limited);
    ui.add_space(5.0);
    ui.horizontal(|ui| {
        ui.add_sized(
            [104.0, 16.0],
            Label::new(RichText::new(label).size(11.0).strong().color(pal().text)),
        );
        let bar_width = (ui.available_width() - 96.0).max(80.0);
        let (rect, _) = ui.allocate_exact_size(vec2(bar_width, 8.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), pal().border);
        if remaining > 0.0 {
            let filled = Rect::from_min_size(
                rect.min,
                vec2(rect.width() * remaining / 100.0, rect.height()),
            );
            ui.painter()
                .rect_filled(filled, CornerRadius::same(4), color);
        }
        ui.label(
            RichText::new(format!("{remaining:.0}%"))
                .size(11.0)
                .strong()
                .color(color),
        );
    });
    ui.horizontal_wrapped(|ui| {
        let used = format!("{:.0}%", meter.percent);
        ui.label(
            RichText::new(tr!("utilisé {}", used))
                .size(9.5)
                .color(pal().faint),
        );
        if meter.limited {
            pill(ui, tr!("LIMITE ATTEINTE"), pal().red);
        }
        if let Some(reset) = meter.resets_at {
            let text = if reset > now {
                tr!("réinitialisation dans {}", format_duration(reset - now))
            } else {
                tr!("réinitialisation imminente").to_string()
            };
            ui.label(RichText::new(text).size(9.5).color(pal().faint));
        }
    });
}

fn find_tracked<'a>(
    snap: &'a Snapshot,
    key: &(String, String),
) -> Option<(&'a EnvSnapshot, &'a Tracked)> {
    let env = snap.env(&key.0)?;
    let tracked = env.tracked.iter().find(|tracked| tracked.id == key.1)?;
    Some((env, tracked))
}

fn remote_form(ui: &mut Ui, remote: &mut RemoteConfig) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(tr!("Hôte"));
        ui.add(
            TextEdit::singleline(&mut remote.host)
                .hint_text(tr!("hôte ou IP"))
                .desired_width(240.0),
        );
        ui.label(tr!("Port"));
        ui.add(egui::DragValue::new(&mut remote.port).range(1..=65535));
    });
    ui.horizontal(|ui| {
        ui.label(tr!("Utilisateur"));
        ui.add(TextEdit::singleline(&mut remote.user).desired_width(240.0));
    });

    ui.add_space(6.0);
    ui.label(
        RichText::new(tr!("Authentification"))
            .size(10.0)
            .color(pal().faint),
    );
    let is_key = matches!(remote.auth, RemoteAuth::Key { .. });
    let mut key_auth = is_key;
    ui.radio_value(&mut key_auth, true, tr!("Clé privée"));
    ui.radio_value(&mut key_auth, false, tr!("Mot de passe"));
    if key_auth != is_key {
        remote.auth = if key_auth {
            RemoteAuth::Key {
                path: "~/.ssh/id_ed25519".to_string(),
                passphrase: None,
            }
        } else {
            RemoteAuth::Password {
                password: String::new(),
            }
        };
    }

    match &mut remote.auth {
        RemoteAuth::Key { path, passphrase } => {
            ui.horizontal(|ui| {
                ui.label(tr!("Clé privée"));
                ui.add(
                    TextEdit::singleline(path)
                        .hint_text("~/.ssh/id_ed25519")
                        .desired_width(330.0),
                );
            });
            let mut pass = passphrase.clone().unwrap_or_default();
            ui.horizontal(|ui| {
                ui.label(tr!("Phrase de passe"));
                if ui
                    .add(
                        TextEdit::singleline(&mut pass)
                            .password(true)
                            .desired_width(300.0),
                    )
                    .changed()
                {
                    *passphrase = if pass.is_empty() { None } else { Some(pass) };
                }
            });
        }
        RemoteAuth::Password { password } => {
            ui.horizontal(|ui| {
                ui.label(tr!("Mot de passe"));
                ui.add(
                    TextEdit::singleline(password)
                        .password(true)
                        .desired_width(330.0),
                );
            });
        }
    }

    let mut service_file = remote.service_file.clone().unwrap_or_default();
    ui.horizontal(|ui| {
        ui.label(tr!("Fichier service distant"));
        if ui
            .add(
                TextEdit::singleline(&mut service_file)
                    .hint_text("auto")
                    .desired_width(330.0),
            )
            .changed()
        {
            remote.service_file = if service_file.trim().is_empty() {
                None
            } else {
                Some(service_file)
            };
        }
    });
}

fn configure_style(ctx: &egui::Context) {
    let theme = cli_theme();
    let egui_theme = if theme.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.set_theme(egui_theme);
    let mut style = (*ctx.style_of(egui_theme)).clone();

    let mut visuals = if theme.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.panel_fill = pal().bg;
    visuals.window_fill = pal().panel;
    visuals.extreme_bg_color = pal().input_bg;
    visuals.faint_bg_color = pal().card;
    visuals.override_text_color = Some(pal().text);
    visuals.selection.bg_fill = pal().accent.gamma_multiply(0.35);
    visuals.hyperlink_color = theme.markdown.link_text;
    visuals.code_bg_color = theme.markdown.code_bg;
    visuals.warn_fg_color = pal().amber;
    visuals.error_fg_color = pal().red;
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.widgets.noninteractive.bg_fill = pal().panel;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal().border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, pal().text);
    visuals.widgets.inactive.bg_fill = pal().card;
    visuals.widgets.inactive.weak_bg_fill = pal().card;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, pal().border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, pal().text);
    visuals.widgets.hovered.bg_fill = pal().card_hover;
    visuals.widgets.hovered.weak_bg_fill = pal().card_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, pal().accent.gamma_multiply(0.6));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, pal().text);
    visuals.widgets.active.bg_fill = pal().accent.gamma_multiply(0.7);
    visuals.widgets.active.weak_bg_fill = pal().accent.gamma_multiply(0.7);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, pal().text);
    visuals.window_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(120),
    };
    style.visuals = visuals;

    style
        .text_styles
        .insert(TextStyle::Heading, FontId::proportional(20.0));
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(14.0));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::proportional(13.0));
    style
        .text_styles
        .insert(TextStyle::Small, FontId::proportional(11.0));
    style
        .text_styles
        .insert(TextStyle::Monospace, FontId::monospace(12.0));
    style.spacing.item_spacing = vec2(8.0, 8.0);
    style.spacing.button_padding = vec2(10.0, 5.0);
    style.spacing.scroll = egui::style::ScrollStyle::solid();

    ctx.set_style_of(egui::Theme::Dark, style);
}

fn primary_button(text: &str) -> Button<'static> {
    Button::new(
        RichText::new(text)
            .size(13.0)
            .strong()
            .color(pal().on_accent),
    )
    .fill(pal().accent)
    .corner_radius(8)
    .min_size(vec2(0.0, 30.0))
}

fn connection_pill(ui: &mut Ui, snap: &Snapshot) {
    let connected = snap.environments.iter().filter(|env| env.connected).count();
    let total = snap.environments.len();
    let connecting = snap.environments.iter().any(|env| env.connecting);
    let (color, label) = if connecting {
        (pal().amber, tr!("Connexion…").to_string())
    } else if connected == 0 {
        (pal().red, tr!("Hors ligne").to_string())
    } else if connected < total {
        (pal().amber, tr!("{} / {} connectés", connected, total))
    } else {
        (pal().green, tr!("Connecté").to_string())
    };
    let response = Frame::new()
        .fill(color.gamma_multiply(0.10))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                status_dot(ui, color, connecting || connected > 0);
                ui.label(RichText::new(label).size(10.5).strong().color(color));
                let live = snap.environments.iter().filter(|env| env.live).count();
                if live > 0 {
                    ui.label(
                        RichText::new(tr!("•  temps réel ({})", live))
                            .size(9.5)
                            .color(pal().faint),
                    );
                }
            });
        });
    let detail = snap
        .environments
        .iter()
        .map(|env| {
            format!(
                "{} — {}",
                env.label,
                if env.connecting {
                    tr!("connexion…").to_string()
                } else if env.connected {
                    tr!("connecté").to_string()
                } else {
                    tr!("hors ligne").to_string()
                }
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    response.response.on_hover_text(detail);
}

fn pill(ui: &mut Ui, text: &str, color: Color32) {
    Frame::new()
        .fill(color.gamma_multiply(0.12))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(9.5).strong().color(color));
        });
}

fn status_dot(ui: &mut Ui, color: Color32, pulse: bool) {
    let size = 9.0;
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let center = rect.center();
    if pulse {
        ui.painter()
            .circle_filled(center, 4.8, color.gamma_multiply(0.20));
    }
    ui.painter().circle_filled(center, 3.2, color);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CardTone {
    Waiting,
    Running,
    Inactive,
}

fn card_tone(t: &Tracked, pending_permissions: usize) -> CardTone {
    if pending_permissions > 0 && !t.missing {
        CardTone::Waiting
    } else if t.running || t.retry.is_some() {
        CardTone::Running
    } else {
        CardTone::Inactive
    }
}

fn card_priority(t: &Tracked, pending_permissions: usize) -> u8 {
    match card_tone(t, pending_permissions) {
        CardTone::Waiting => 0,
        CardTone::Running => 1,
        CardTone::Inactive => 2,
    }
}

/// Ordre d'affichage : statut, puis dernière utilisation décroissante, puis
/// titre. Deux sessions de même statut restent donc triées de la plus récente
/// à la plus ancienne, y compris juste après la fin d'une exécution.
fn card_sort_key(t: &Tracked, pending: usize) -> (u8, std::cmp::Reverse<i64>, String) {
    (
        card_priority(t, pending),
        std::cmp::Reverse(t.last_activity),
        t.title().to_lowercase(),
    )
}

fn card_status(t: &Tracked, pending_permissions: usize) -> (Color32, &'static str, bool) {
    if pending_permissions > 0 && !t.missing {
        (pal().amber, tr!("ACTION REQUISE"), true)
    } else if t.missing {
        (pal().red, tr!("SUPPRIMÉE"), false)
    } else if t.running {
        (pal().green, tr!("EN COURS"), true)
    } else if t.retry.is_some() {
        (pal().amber, tr!("NOUVELLE TENTATIVE"), true)
    } else if t.outcome.as_deref() == Some("failed") {
        (pal().red, tr!("ÉCHEC"), false)
    } else if t.outcome.as_deref() == Some("interrupted") {
        (pal().amber, tr!("INTERROMPU"), false)
    } else if t.unseen {
        (pal().accent, tr!("TERMINÉE"), false)
    } else {
        (pal().muted, tr!("INACTIVE"), false)
    }
}

fn detail_status(d: &Detail, effective_waiting: usize) -> (Color32, &'static str, bool) {
    if effective_waiting > 0 && !d.missing {
        (pal().amber, tr!("ACTION REQUISE"), true)
    } else if d.missing {
        (pal().red, tr!("SUPPRIMÉE"), false)
    } else if d.running {
        (pal().green, tr!("EN COURS"), true)
    } else if d
        .info
        .as_ref()
        .and_then(|i| i.outcome.as_deref())
        .is_some_and(|o| o == "failed")
    {
        (pal().red, tr!("ÉCHEC"), false)
    } else if d
        .info
        .as_ref()
        .and_then(|i| i.outcome.as_deref())
        .is_some_and(|o| o == "interrupted")
    {
        (pal().amber, tr!("INTERROMPU"), false)
    } else {
        (pal().muted, tr!("INACTIVE"), false)
    }
}

fn selected_model_label(snap: &Snapshot, env_id: &str, model: &Option<ModelRef>) -> String {
    match model {
        None => tr!("Défaut OpenCode").to_string(),
        Some(reference) => snap
            .env(env_id)
            .map(|env| env.models.as_slice())
            .unwrap_or(&[])
            .iter()
            .find(|model| model.id == reference.id && model.provider_id == reference.provider_id)
            .map(|model| model.name.clone())
            .unwrap_or_else(|| reference.id.clone()),
    }
}

fn current_model_ref(snap: &Snapshot, env_id: &str, session_id: &str) -> Option<ModelRef> {
    if let Some(detail) = &snap.detail
        && detail.id == session_id
        && detail.host == env_id
    {
        return detail.info.as_ref().map(SessionInfo::model_ref);
    }
    snap.tracked
        .iter()
        .find(|tracked| tracked.id == session_id && tracked.host == env_id)
        .and_then(|tracked| tracked.info.as_ref())
        .map(SessionInfo::model_ref)
}

fn catalog_status(session: &SessionInfo, env: Option<&EnvSnapshot>) -> (Color32, &'static str) {
    if env.is_some_and(|env| env.active.contains(&session.id)) {
        (pal().green, tr!("en cours"))
    } else if session.outcome.as_deref() == Some("failed") {
        (pal().red, tr!("échec"))
    } else if session.outcome.as_deref() == Some("interrupted") {
        (pal().amber, tr!("interrompu"))
    } else {
        (pal().muted, tr!("inactive"))
    }
}

fn context_block(ui: &mut Ui, used: u64, limit: u64, width: f32) {
    let ratio = if limit == 0 {
        None
    } else {
        Some((used as f32 / limit as f32).clamp(0.0, 1.0))
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr!("Contexte")).size(11.5).color(pal().muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let text = match ratio {
                Some(r) => format!(
                    "{:.0}%  ·  {} / {}",
                    r * 100.0,
                    format_tokens(used),
                    format_tokens(limit)
                ),
                None => "—".to_string(),
            };
            ui.label(RichText::new(text).size(11.0).color(pal().faint));
        });
    });
    ui.add_space(3.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 6.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(3), pal().border);
    if let Some(r) = ratio
        && r > 0.0
    {
        let color = if r < 0.6 {
            pal().green
        } else if r < 0.85 {
            pal().amber
        } else {
            pal().red
        };
        let filled = Rect::from_min_size(rect.min, vec2(rect.width() * r, rect.height()));
        ui.painter()
            .rect_filled(filled, CornerRadius::same(3), color);
    }
}

fn detail_row(ui: &mut Ui, label: &str, value: &str) {
    ui.add_space(3.0);
    ui.label(RichText::new(label).size(10.0).color(pal().faint));
    ui.add(
        Label::new(RichText::new(value).size(11.5).color(pal().text)).wrap_mode(TextWrapMode::Wrap),
    );
}

fn error_banner(ui: &mut Ui, message: &str, retry: bool) -> bool {
    let mut clicked = false;
    Frame::new()
        .fill(pal().red.gamma_multiply(0.09))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 8))
        .stroke(Stroke::new(1.0, pal().red.gamma_multiply(0.35)))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("!").size(12.0).color(pal().red));
                ui.add(
                    Label::new(RichText::new(message).size(11.5).color(pal().red))
                        .wrap_mode(TextWrapMode::Wrap),
                );
                if retry
                    && ui
                        .button(RichText::new(tr!("Réessayer")).size(11.5))
                        .clicked()
                {
                    clicked = true;
                }
            });
        });
    clicked
}

fn permission_card(
    ui: &mut Ui,
    permission: &PermissionReq,
    env_id: &str,
    session_id: &str,
    tx: &UnboundedSender<Command>,
) {
    Frame::new()
        .fill(pal().amber.gamma_multiply(0.08))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 8))
        .stroke(Stroke::new(1.0, pal().amber.gamma_multiply(0.4)))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("!").size(12.0).color(pal().amber));
                ui.label(
                    RichText::new(tr!("Permission demandée : {}", permission.action))
                        .size(12.0)
                        .strong()
                        .color(pal().amber),
                );
            });
            if let Some(message) = &permission.message {
                ui.label(RichText::new(message).size(11.0).color(pal().muted));
            }
            for resource in permission.resources.iter().take(4) {
                ui.add(
                    Label::new(
                        RichText::new(truncate_chars(resource, 140))
                            .monospace()
                            .size(10.5)
                            .color(pal().muted),
                    )
                    .wrap_mode(TextWrapMode::Wrap),
                );
            }
            if permission.resources.len() > 4 {
                ui.label(
                    RichText::new(tr!(
                        "… et {} autre(s) ressource(s)",
                        permission.resources.len() - 4
                    ))
                    .size(10.0)
                    .color(pal().faint),
                );
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for (label, decision, color) in [
                    (tr!("Autoriser une fois"), "once", pal().green),
                    (tr!("Toujours autoriser"), "always", pal().accent),
                    (tr!("Refuser"), "reject", pal().red),
                ] {
                    if ui
                        .add(
                            Button::new(RichText::new(label).size(11.0).color(color))
                                .fill(color.gamma_multiply(0.10))
                                .corner_radius(6),
                        )
                        .clicked()
                    {
                        let _ = tx.send(Command::ReplyPermission {
                            env: env_id.to_string(),
                            session_id: session_id.to_string(),
                            request_id: permission.id.clone(),
                            decision: decision.to_string(),
                        });
                    }
                }
            });
        });
}

// ---------------------------------------------------------------------------
// Rendu des messages
// ---------------------------------------------------------------------------

fn render_message(ui: &mut Ui, msg: &Value, now: i64, cache: &mut CommonMarkCache) {
    let ty = msg["type"].as_str().unwrap_or_default();
    let id = msg["id"].as_str().unwrap_or_default();
    match ty {
        "user" => {
            ui.push_id(("msg", id), |ui| render_user(ui, msg, now, cache));
        }
        "assistant" => {
            ui.push_id(("msg", id), |ui| render_assistant(ui, msg, now, cache));
        }
        "shell" => {
            ui.push_id(("msg", id), |ui| render_shell(ui, msg, now));
        }
        "compaction" => {
            ui.push_id(("msg", id), |ui| {
                let status = msg["status"].as_str().unwrap_or("compaction");
                ui.label(
                    RichText::new(tr!("Compaction du contexte · {}", status))
                        .size(11.0)
                        .color(pal().muted),
                );
            });
        }
        _ => {}
    }
}

fn render_user(ui: &mut Ui, msg: &Value, now: i64, cache: &mut CommonMarkCache) {
    let text = msg["text"].as_str().unwrap_or_default();
    let created = msg["time"]["created"].as_i64().unwrap_or(0);
    ui.add_space(6.0);
    Frame::new()
        .fill(pal().accent.gamma_multiply(0.10))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 9))
        .stroke(Stroke::new(1.0, pal().accent.gamma_multiply(0.22)))
        .show(ui, |ui| {
            ui.set_max_width((ui.available_width() * 0.86).max(240.0));
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr!("Vous"))
                        .size(10.5)
                        .strong()
                        .color(pal().accent),
                );
                ui.label(
                    RichText::new(format_ago(created, now))
                        .size(9.5)
                        .color(pal().faint),
                );
            });
            ui.add_space(2.0);
            render_text(ui, text, cache);
            if let Some(files) = msg["files"].as_array()
                && !files.is_empty()
            {
                ui.label(
                    RichText::new(tr!("{} fichier(s) joint(s)", files.len()))
                        .size(10.0)
                        .color(pal().muted),
                );
            }
        });
    ui.add_space(6.0);
}

fn render_assistant(ui: &mut Ui, msg: &Value, now: i64, cache: &mut CommonMarkCache) {
    let agent = msg["agent"].as_str().unwrap_or("assistant");
    let model = msg["model"]["id"].as_str().unwrap_or_default();
    let msg_id = msg["id"].as_str().unwrap_or_default();
    let created = msg["time"]["created"].as_i64().unwrap_or(0);
    assistant_header(ui, agent, model, created, now);
    if let Some(content) = msg["content"].as_array() {
        for (idx, part) in content.iter().enumerate() {
            render_part(ui, part, msg_id, idx, cache);
        }
    }
    if let Some(err) = msg["error"]["message"].as_str() {
        ui.label(
            RichText::new(tr!("Erreur : {}", err))
                .size(11.5)
                .color(pal().red),
        );
    }
    ui.add_space(10.0);
}

fn assistant_header(ui: &mut Ui, agent: &str, model: &str, created: i64, now: i64) {
    ui.horizontal(|ui| {
        status_dot(ui, pal().accent, false);
        ui.label(
            RichText::new(tr!("Assistant"))
                .size(11.5)
                .strong()
                .color(pal().text),
        );
        if !agent.is_empty() {
            ui.label(RichText::new(agent).size(10.5).color(pal().muted));
        }
        if !model.is_empty() {
            ui.label(RichText::new(model).size(10.0).color(pal().faint));
        }
        if created > 0 {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format_ago(created, now))
                        .size(9.5)
                        .color(pal().faint),
                );
            });
        }
    });
    ui.add_space(2.0);
}

fn render_part(ui: &mut Ui, part: &Value, msg_id: &str, idx: usize, cache: &mut CommonMarkCache) {
    match part["type"].as_str().unwrap_or_default() {
        "text" => {
            let text = part["text"].as_str().unwrap_or_default();
            if !text.trim().is_empty() {
                render_text(ui, text, cache);
            }
        }
        "reasoning" => {
            let text = part["text"].as_str().unwrap_or_default();
            if !text.trim().is_empty() {
                CollapsingHeader::new(
                    RichText::new(tr!("Réflexion"))
                        .size(10.5)
                        .color(pal().faint),
                )
                .id_salt(("reasoning", msg_id, idx))
                .default_open(false)
                .show(ui, |ui| {
                    render_text(ui, text, cache);
                });
            }
        }
        "tool" => render_tool(ui, part),
        _ => {}
    }
}

fn render_tool(ui: &mut Ui, part: &Value) {
    let name = part["name"].as_str().unwrap_or(tr!("outil"));
    let state = &part["state"];
    let status = state["status"].as_str().unwrap_or("inconnu");
    let (color, label) = match status {
        "running" => (pal().amber, tr!("en cours")),
        "completed" => (pal().green, tr!("terminé")),
        "error" => (pal().red, tr!("erreur")),
        "streaming" => (pal().muted, tr!("préparation")),
        other => (pal().muted, other),
    };
    let input = &state["input"];
    let summary = tool_summary(input);
    let header = if summary.is_empty() {
        format!("{name}  ·  {label}")
    } else {
        format!("{name}  ·  {label}  ·  {summary}")
    };
    let id = part["id"].as_str().unwrap_or_default();
    CollapsingHeader::new(RichText::new(header).size(11.0).color(color))
        .id_salt(("tool", id))
        .default_open(false)
        .show(ui, |ui| {
            let input_text = if let Some(s) = input.as_str() {
                s.to_string()
            } else if input.is_null() {
                String::new()
            } else {
                serde_json::to_string_pretty(input).unwrap_or_default()
            };
            if !input_text.is_empty() {
                ui.label(RichText::new(tr!("Entrée")).size(9.5).color(pal().faint));
                code_block(ui, &truncate_chars(&input_text, 6000));
            }
            if let Some(content) = state["content"].as_array() {
                let mut out = String::new();
                for item in content {
                    match item["type"].as_str().unwrap_or_default() {
                        "text" => {
                            if let Some(text) = item["text"].as_str() {
                                out.push_str(text);
                                out.push('\n');
                            }
                        }
                        "file" => {
                            out.push_str(&format!(
                                "{}\n",
                                tr!("[fichier] {}", item["uri"].as_str().unwrap_or_default())
                            ));
                        }
                        _ => {}
                    }
                }
                if !out.trim().is_empty() {
                    ui.label(RichText::new(tr!("Sortie")).size(9.5).color(pal().faint));
                    code_block(ui, &truncate_chars(out.trim_end(), 8000));
                }
            }
            if let Some(err) = state["error"]["message"].as_str() {
                ui.label(
                    RichText::new(tr!("Erreur : {}", err))
                        .size(11.0)
                        .color(pal().red),
                );
            }
        });
}

fn tool_summary(input: &Value) -> String {
    if let Some(command) = input["command"].as_str() {
        return truncate_chars(command, 60);
    }
    if let Some(path) = input["path"].as_str() {
        return truncate_chars(path, 60);
    }
    if let Some(query) = input["query"].as_str() {
        return truncate_chars(query, 60);
    }
    if let Some(url) = input["url"].as_str() {
        return truncate_chars(url, 60);
    }
    if input.is_null() || input.as_object().is_some_and(|o| o.is_empty()) {
        return String::new();
    }
    compact_json(input, 60)
}

fn render_shell(ui: &mut Ui, msg: &Value, _now: i64) {
    let command = msg["command"].as_str().unwrap_or_default();
    let status = msg["status"].as_str().unwrap_or_default();
    let color = match status {
        "running" => pal().amber,
        "exited" if msg["exit"].as_i64().unwrap_or(0) == 0 => pal().green,
        "exited" => pal().red,
        _ => pal().muted,
    };
    CollapsingHeader::new(
        RichText::new(format!("$ {}  ·  {status}", truncate_chars(command, 80)))
            .monospace()
            .size(10.5)
            .color(color),
    )
    .id_salt(("shell", msg["id"].as_str().unwrap_or_default()))
    .default_open(false)
    .show(ui, |ui| {
        code_block(ui, command);
        if let Some(output) = msg["output"]["output"].as_str()
            && !output.trim().is_empty()
        {
            code_block(ui, &truncate_chars(output, 8000));
        }
    });
}

fn render_text(ui: &mut Ui, text: &str, cache: &mut CommonMarkCache) {
    let theme = cli_theme();
    ui.scope(|ui| {
        let style = ui.style_mut();
        style.visuals.hyperlink_color = theme.markdown.link_text;
        style.visuals.code_bg_color = theme.markdown.code_bg;
        style.visuals.override_text_color = Some(theme.markdown.text);
        style.visuals.widgets.noninteractive.fg_stroke.color = theme.markdown.text;
        style.visuals.widgets.inactive.fg_stroke.color = theme.markdown.text;
        style.visuals.widgets.hovered.fg_stroke.color = theme.markdown.link_text;

        let width = ui.available_width().max(120.0) as usize;
        CommonMarkViewer::new()
            .default_width(Some(width))
            .max_image_width(Some(width))
            .syntax_theme_dark(theme.syntax_theme_name.clone())
            .syntax_theme_light(theme.syntax_theme_name.clone())
            .show(ui, cache, text);
    });
}

fn code_block(ui: &mut Ui, code: &str) {
    let theme = cli_theme();
    Frame::new()
        .fill(theme.markdown.code_bg)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 6))
        .stroke(Stroke::new(1.0, pal().border))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                Label::new(
                    RichText::new(code)
                        .monospace()
                        .size(11.0)
                        .color(theme.markdown.code_block),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
        });
    ui.add_space(4.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_are_ordered_by_urgency() {
        let inactive = Tracked::new("inactive".into(), "local".into());
        let mut running = Tracked::new("running".into(), "local".into());
        running.running = true;
        let mut waiting = Tracked::new("waiting".into(), "local".into());
        waiting.running = true;
        let mut retry = Tracked::new("retry".into(), "local".into());
        retry.retry = Some(2);

        assert_eq!(card_tone(&waiting, 2), CardTone::Waiting);
        assert_eq!(card_tone(&running, 0), CardTone::Running);
        assert_eq!(card_tone(&retry, 0), CardTone::Running);
        assert_eq!(card_tone(&inactive, 0), CardTone::Inactive);

        let mut cards = [(&inactive, 0), (&running, 0), (&waiting, 2), (&retry, 0)];
        cards.sort_by_key(|(tracked, permissions)| card_priority(tracked, *permissions));
        let order: Vec<&str> = cards
            .iter()
            .map(|(tracked, _)| tracked.id.as_str())
            .collect();
        assert_eq!(order, vec!["waiting", "running", "retry", "inactive"]);
    }

    fn test_app() -> (ManagerApp, tokio::sync::mpsc::UnboundedReceiver<Command>) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let app = ManagerApp {
            shared: Arc::new(Mutex::new(Shared::default())),
            tx,
            view: View::Dashboard,
            picker_open: false,
            picker_search: String::new(),
            picker_show_all: false,
            picker_env: "local".into(),
            input: String::new(),
            focus_input: false,
            confirm_remove: None,
            confirm_remove_env: None,
            markdown_cache: CommonMarkCache::default(),
            create_open: false,
            create_env: "local".into(),
            create_dir: String::new(),
            create_model: None,
            dir_picker_open: false,
            dir_path: String::new(),
            dir_new_name: String::new(),
            dir_show_hidden: false,
            model_picker: None,
            settings_open: false,
            settings_name: String::new(),
            settings_remote: RemoteConfig::default(),
            available_themes: Vec::new(),
            pending_theme: None,
            form_drafts: std::collections::HashMap::new(),
            form_submitted: std::collections::HashSet::new(),
            rename: None,
            rename_input: String::new(),
            rename_focus: false,
            drafts: std::collections::HashMap::new(),
            draft_session: None,
            notifier: crate::notify::Notifier::start(),
            tray: None,
            tray_attempted: false,
            waiting_seen: std::collections::HashSet::new(),
            running_seen: std::collections::HashSet::new(),
            notifications_ready: false,
            usage_open: false,
            usage_requested: std::collections::HashMap::new(),
            pair_open: false,
            pair_state: PairState::Idle,
            pair_rx: None,
        };
        (app, rx)
    }

    #[test]
    fn drafts_are_kept_per_session() {
        let (mut app, _rx) = test_app();
        app.view = View::Detail {
            env: "local".into(),
            id: "ses_a".into(),
        };
        app.sync_draft();
        app.input = "brouillon A".into();

        app.view = View::Detail {
            env: "local".into(),
            id: "ses_b".into(),
        };
        app.sync_draft();
        assert!(app.input.is_empty());

        app.input = "brouillon B".into();
        app.view = View::Detail {
            env: "local".into(),
            id: "ses_a".into(),
        };
        app.sync_draft();
        assert_eq!(app.input, "brouillon A");

        app.view = View::Dashboard;
        app.sync_draft();
        assert!(app.input.is_empty());
        assert_eq!(app.drafts.len(), 2);
    }

    #[test]
    fn go_models_sort_by_descending_requests() {
        let mut ids = ["kimi-k3", "hy4-flash", "beam-contributor", "hy4"];
        ids.sort_by_key(|id| go_request_rank(go_allowance(id)));
        assert_eq!(ids, ["beam-contributor", "hy4-flash", "hy4", "kimi-k3"]);
    }

    #[test]
    fn renders_pairing_qr_without_panic() {
        egui::__run_test_ui(|ui| {
            qr_widget(ui, "https://example.com/auth/connect/abc123", 180.0);
        });
    }

    #[test]
    fn quota_reset_label_shows_remaining_time() {
        let now = 1_000_000;
        assert_eq!(
            quota_reset_label(Some(now + 3_600_000), now).as_deref(),
            Some("reste 1 h 00 min")
        );
        assert_eq!(
            quota_reset_label(Some(now + 90_000_000), now).as_deref(),
            Some("reste 1 j 1 h")
        );
        assert_eq!(
            quota_reset_label(Some(now - 1), now).as_deref(),
            Some("reset imminent")
        );
        assert_eq!(quota_reset_label(None, now), None);
    }

    #[test]
    fn renders_quota_lines_without_panic() {
        egui::__run_test_ui(|ui| {
            let meter = UsageMeter {
                percent: 82.0,
                limited: false,
                resets_at: Some(now_ms() + 90_000_000),
            };
            usage_line(ui, "30j", &meter, now_ms());
        });
    }

    #[test]
    fn renders_request_bars_without_panic() {
        egui::__run_test_ui(|ui| {
            request_bar(ui, "Go", Some(60_700), 60_700, pal().accent, None);
            request_bar(ui, "Go+", None, 121_000, pal().green, None);
        });
    }

    #[test]
    fn same_priority_sorts_by_last_activity_descending() {
        let mut older = Tracked::new("older".into(), "local".into());
        older.last_activity = 100;
        let mut newer = Tracked::new("newer".into(), "local".into());
        newer.last_activity = 300;
        let mut alpha = Tracked::new("alpha".into(), "local".into());
        alpha.last_activity = 300;

        let mut cards = [(&older, 0, 0), (&alpha, 0, 0), (&newer, 0, 0)];
        cards.sort_by_key(|(tracked, permissions, questions)| {
            card_sort_key(tracked, *permissions + *questions)
        });
        let order: Vec<&str> = cards
            .iter()
            .map(|(tracked, _, _)| tracked.id.as_str())
            .collect();
        assert_eq!(order, vec!["alpha", "newer", "older"]);
    }

    #[test]
    fn renders_question_form_without_panic() {
        let (mut app, _rx) = test_app();
        let detail = Detail::new("local".into(), "ses_1".into());
        let form = QuestionForm {
            id: "frm_1".into(),
            session_id: "ses_1".into(),
            title: "Questions".into(),
            fields: vec![
                QuestionField {
                    key: "q0".into(),
                    title: "Couleurs".into(),
                    description: "Choisis une ou plusieurs couleurs.".into(),
                    kind: QuestionKind::Multiple,
                    options: vec![crate::model::QuestionOption {
                        value: "Rouge".into(),
                        label: "Rouge".into(),
                        description: "rouge".into(),
                    }],
                    custom: true,
                },
                QuestionField {
                    key: "q1".into(),
                    title: "Taille".into(),
                    description: String::new(),
                    kind: QuestionKind::Single,
                    options: vec![crate::model::QuestionOption {
                        value: "Grand".into(),
                        label: "Grand".into(),
                        description: String::new(),
                    }],
                    custom: true,
                },
            ],
        };
        egui::__run_test_ui(|ui| {
            app.question_form(ui, &detail, &form);
        });
        assert!(app.form_drafts.contains_key("frm_1"));
    }

    #[test]
    fn form_draft_builds_answers() {
        let form = QuestionForm {
            id: "frm_1".into(),
            session_id: "ses_1".into(),
            title: "Questions".into(),
            fields: vec![
                QuestionField {
                    key: "q0".into(),
                    title: "Couleurs".into(),
                    description: String::new(),
                    kind: QuestionKind::Multiple,
                    options: vec![],
                    custom: true,
                },
                QuestionField {
                    key: "q1".into(),
                    title: "Taille".into(),
                    description: String::new(),
                    kind: QuestionKind::Single,
                    options: vec![],
                    custom: true,
                },
            ],
        };
        let mut draft = FormDraft::default();
        assert!(draft.answer_for(&form).is_none());

        draft
            .multi
            .entry("q0".into())
            .or_default()
            .insert("Bleu".into());
        draft
            .multi
            .entry("q0".into())
            .or_default()
            .insert("Rouge".into());
        draft.custom.insert("q0".into(), "  Violet  ".into());
        draft.selected.insert("q1".into(), "Grand".into());

        let answer = draft.answer_for(&form).expect("answer");
        assert_eq!(answer["q0"], serde_json::json!(["Bleu", "Rouge", "Violet"]));
        assert_eq!(answer["q1"], serde_json::json!("Grand"));

        draft.custom.insert("q1".into(), "Moyen".into());
        assert_eq!(
            draft.answer_for(&form).expect("answer")["q1"],
            serde_json::json!("Moyen")
        );
    }

    #[test]
    fn markdown_elements_use_theme_colors() {
        let theme = cli_theme();
        crate::theme::install_markdown_colors(&theme);
        egui::__run_test_ui(|ui| {
            let heading = egui_commonmark_backend::misc::Style {
                heading: Some(0),
                ..Default::default()
            }
            .to_richtext(ui, "Heading");
            assert_eq!(heading.color_override(), Some(theme.markdown.heading));

            let strong = egui_commonmark_backend::misc::Style {
                strong: true,
                ..Default::default()
            }
            .to_richtext(ui, "Strong");
            assert_eq!(strong.color_override(), Some(theme.markdown.strong));

            let code = egui_commonmark_backend::misc::Style {
                code: true,
                ..Default::default()
            }
            .to_richtext(ui, "code");
            assert_eq!(code.color_override(), Some(theme.markdown.code));
        });
    }

    #[test]
    fn renders_full_markdown_without_panic() {
        let theme = cli_theme();
        egui::__run_test_ui(|ui| {
            let mut cache = CommonMarkCache::default();
            cache
                .add_syntax_theme_from_bytes(
                    theme.syntax_theme_name.clone(),
                    theme.tm_theme.as_bytes(),
                )
                .expect("thème syntaxique");
            render_text(
                ui,
                "# Titre\n\nDu **gras**, de l'*italique*, du `code`.\n\n\
                 > Une citation\n\n\
                 1. un\n2. deux\n\n\
                 | a | b |\n|---|---|\n| 1 | 2 |\n\n\
                 ```rust\nfn main() { println!(\"ok\"); }\n```\n",
                &mut cache,
            );
        });
    }
}
