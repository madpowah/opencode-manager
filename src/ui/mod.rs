//! Interface egui : tableau de bord, vue détaillée et sélecteur de sessions.

use std::sync::{Arc, Mutex};
use std::time::Duration;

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
    ModelInfo, ModelRef, PermissionReq, SessionInfo, compact_json, format_ago, format_duration,
    format_tokens, now_ms, truncate_chars,
};
use crate::remote::{ConnectionConfig, RemoteAuth, RemoteConfig};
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
    Detail(String),
}

struct Snapshot {
    connected: bool,
    live: bool,
    service_url: String,
    error: Option<String>,
    tracked: Vec<Tracked>,
    detail: Option<Arc<Detail>>,
    catalog: Vec<SessionInfo>,
    catalog_loading: bool,
    catalog_error: Option<String>,
    now: i64,
    last_sync: i64,
    running_count: usize,
    waiting_count: usize,
    inactive_count: usize,
    active: std::collections::HashSet<String>,
    pending_permissions: std::collections::HashMap<String, usize>,
    models: Vec<ModelInfo>,
    default_model: Option<ModelInfo>,
    models_loading: bool,
    models_error: Option<String>,
    dir_listing: Option<crate::state::DirListing>,
    create_pending: bool,
    create_error: Option<String>,
    last_directory: Option<String>,
    language: Language,
    connection: ConnectionConfig,
    last_remote: Option<RemoteConfig>,
    remote_connected: bool,
    remote_label: Option<String>,
    remote_connecting: bool,
    remote_error: Option<String>,
    current_host: String,
    host_label: String,
    last_sessions: std::collections::HashMap<String, String>,
    theme_override: Option<String>,
    available_themes: Vec<String>,
}

#[derive(Clone)]
enum ModelTarget {
    Create,
    Session(String),
}

#[derive(Clone)]
struct ModelPicker {
    target: ModelTarget,
    search: String,
}

pub struct ManagerApp {
    shared: Arc<Mutex<Shared>>,
    tx: UnboundedSender<Command>,
    view: View,
    picker_open: bool,
    picker_search: String,
    picker_show_all: bool,
    input: String,
    focus_input: bool,
    confirm_remove: Option<String>,
    markdown_cache: CommonMarkCache,
    create_open: bool,
    create_dir: String,
    create_model: Option<ModelRef>,
    dir_picker_open: bool,
    dir_path: String,
    dir_show_hidden: bool,
    model_picker: Option<ModelPicker>,
    settings_open: bool,
    settings_use_remote: bool,
    settings_remote: RemoteConfig,
    active_host: Option<String>,
    pending_restore: Option<String>,
    available_themes: Vec<String>,
    pending_theme: Option<Option<String>>,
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
        Self {
            shared,
            tx,
            view: View::Dashboard,
            picker_open: false,
            picker_search: String::new(),
            picker_show_all: false,
            input: String::new(),
            focus_input: false,
            confirm_remove: None,
            markdown_cache,
            create_open: false,
            create_dir: String::new(),
            create_model: None,
            dir_picker_open: false,
            dir_path: String::new(),
            dir_show_hidden: false,
            model_picker: None,
            settings_open: false,
            settings_use_remote: false,
            settings_remote: RemoteConfig::default(),
            active_host: None,
            pending_restore: None,
            available_themes: crate::theme::available_themes(),
            pending_theme: None,
        }
    }

    fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }

    fn open_create_dialog(&mut self, snap: &Snapshot) {
        self.picker_open = false;
        self.create_open = true;
        self.create_model = None;
        self.create_dir = snap
            .last_directory
            .clone()
            .filter(|dir| !dir.trim().is_empty())
            .or_else(|| {
                std::env::current_dir()
                    .ok()
                    .map(|p| p.to_string_lossy().to_string())
            })
            .unwrap_or_default();
        if let Ok(mut sh) = self.shared.lock() {
            sh.create_error = None;
        }
        self.send(Command::RefreshModels);
    }

    fn open_settings(&mut self, snap: &Snapshot) {
        self.settings_use_remote = snap.connection.is_remote();
        self.settings_remote = match &snap.connection {
            ConnectionConfig::Remote(remote) => remote.clone(),
            ConnectionConfig::Local => snap.last_remote.clone().unwrap_or_default(),
        };
        self.settings_open = true;
    }

    fn open_model_picker(&mut self, session_id: &str) {
        self.model_picker = Some(ModelPicker {
            target: ModelTarget::Session(session_id.to_string()),
            search: String::new(),
        });
        self.send(Command::RefreshModels);
    }

    fn snapshot(&self) -> Snapshot {
        let sh = self.shared.lock().unwrap();
        let current_host = sh.current_host_key();
        let visible: Vec<&Tracked> = sh
            .tracked
            .iter()
            .filter(|tracked| tracked.host == current_host)
            .collect();
        // Une permission demandée par un sous-agent bloque aussi la session
        // parente : on agrège donc les demandes sur tout le sous-arbre suivi.
        let pending_permissions: std::collections::HashMap<String, usize> = visible
            .iter()
            .filter_map(|tracked| {
                let count = sh.pending_permission_count(&tracked.id);
                (count > 0).then(|| (tracked.id.clone(), count))
            })
            .collect();
        let waiting_count = visible
            .iter()
            .filter(|t| !t.missing && pending_permissions.get(&t.id).copied().unwrap_or(0) > 0)
            .count();
        let running_count = visible
            .iter()
            .filter(|t| t.running && pending_permissions.get(&t.id).copied().unwrap_or(0) == 0)
            .count();
        let inactive_count = visible.len().saturating_sub(waiting_count + running_count);
        Snapshot {
            connected: sh.connected,
            live: sh.live,
            service_url: sh.service_url.clone(),
            error: sh.error.clone(),
            tracked: sh.tracked.clone(),
            detail: sh.detail.clone(),
            catalog: if self.picker_open {
                sh.catalog.clone()
            } else {
                Vec::new()
            },
            catalog_loading: sh.catalog_loading,
            catalog_error: sh.catalog_error.clone(),
            now: now_ms(),
            last_sync: sh.last_sync,
            running_count,
            waiting_count,
            inactive_count,
            active: sh.active.clone(),
            pending_permissions,
            models: if self.create_open || self.model_picker.is_some() {
                sh.model_catalog.clone()
            } else {
                Vec::new()
            },
            default_model: sh.default_model.clone(),
            models_loading: sh.models_loading,
            models_error: sh.models_error.clone(),
            dir_listing: if self.dir_picker_open {
                sh.dir_listing.clone()
            } else {
                None
            },
            create_pending: sh.create_pending,
            create_error: sh.create_error.clone(),
            last_directory: sh.last_directory.clone(),
            language: sh.language,
            connection: sh.connection.clone(),
            last_remote: sh.last_remote.clone(),
            remote_connected: sh.remote_connected,
            remote_label: sh.remote_label.clone(),
            remote_connecting: sh.remote_connecting,
            remote_error: sh.remote_error.clone(),
            current_host,
            host_label: sh.connection.host_label(),
            last_sessions: sh.last_sessions.clone(),
            theme_override: sh.theme_override.clone(),
            available_themes: if self.settings_open {
                self.available_themes.clone()
            } else {
                Vec::new()
            },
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

        let created = { self.shared.lock().unwrap().created_session.take() };
        if let Some(id) = created {
            self.create_open = false;
            self.dir_picker_open = false;
            self.model_picker = None;
            self.view = View::Detail(id.clone());
            self.input.clear();
            self.pending_restore = None;
            self.send(Command::Open(id));
        }

        if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.settings_open {
                self.settings_open = false;
            } else if self.model_picker.is_some() {
                self.model_picker = None;
            } else if self.dir_picker_open {
                self.dir_picker_open = false;
            } else if self.create_open {
                self.create_open = false;
            } else if self.picker_open {
                self.picker_open = false;
            } else if self.confirm_remove.is_some() {
                self.confirm_remove = None;
            } else if !matches!(self.view, View::Dashboard) {
                self.view = View::Dashboard;
                self.send(Command::CloseDetail);
            }
        }

        let snap = self.snapshot();

        // Les sessions sont propres à un hôte. On masque automatiquement les
        // autres hôtes et, quand on revient sur un hôte connu, on rouvre sa
        // dernière session.
        let target_host = snap.current_host.clone();
        if self.active_host.as_deref() != Some(target_host.as_str()) {
            self.active_host = Some(target_host.clone());
            self.pending_restore = Some(target_host.clone());
            self.view = View::Dashboard;
            self.input.clear();
            self.create_open = false;
            self.dir_picker_open = false;
            self.model_picker = None;
            self.picker_open = false;
            self.confirm_remove = None;
            self.send(Command::CloseDetail);
        }
        if snap.connected && self.pending_restore.as_deref() == Some(target_host.as_str()) {
            if let Some(last_id) = snap.last_sessions.get(&target_host) {
                self.view = View::Detail(last_id.clone());
                self.input.clear();
                self.send(Command::Open(last_id.clone()));
            }
            self.pending_restore = None;
        }

        self.top_bar(ui, &snap);

        match self.view.clone() {
            View::Dashboard => self.dashboard(ui, &snap),
            View::Detail(id) => self.detail_view(ui, &snap, &id),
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
                    if snap.remote_connecting {
                        pill(ui, "SSH…", pal().amber);
                    } else if snap.remote_connected {
                        pill(ui, "SSH", pal().accent);
                    }
                    if snap.waiting_count > 0 {
                        ui.add_space(6.0);
                        pill(
                            ui,
                            &tr!("{} en attente", snap.waiting_count),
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
                            self.open_create_dialog(snap);
                        }
                        if ui
                            .add(Button::new(RichText::new(tr!("Suivre")).size(12.5)))
                            .on_hover_text(tr!("Suivre une session existante"))
                            .clicked()
                        {
                            self.create_open = false;
                            self.dir_picker_open = false;
                            self.model_picker = None;
                            self.picker_open = true;
                            self.send(Command::RefreshCatalog);
                        }
                        if ui
                            .add(Button::new(RichText::new(tr!("Paramètres")).size(12.5)))
                            .on_hover_text(tr!("Paramètres"))
                            .clicked()
                        {
                            self.open_settings(snap);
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
                if let Some(err) = &snap.error {
                    if error_banner(ui, err, true) {
                        self.send(Command::Retry);
                    }
                    ui.add_space(10.0);
                }

                let visible: Vec<&Tracked> = snap
                    .tracked
                    .iter()
                    .filter(|tracked| tracked.host == snap.current_host)
                    .collect();

                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr!("Sessions suivies")).size(17.0).strong());
                    ui.add_space(4.0);
                    pill(
                        ui,
                        &format!("{}", visible.len()),
                        if visible.is_empty() {
                            pal().muted
                        } else {
                            pal().accent
                        },
                    );
                    pill(ui, &tr!("Hôte : {}", snap.host_label), pal().muted);
                    if snap.waiting_count > 0 {
                        pill(ui, &tr!("{} en attente", snap.waiting_count), pal().amber);
                    }
                    if snap.running_count > 0 {
                        pill(ui, &tr!("{} en cours", snap.running_count), pal().green);
                    }
                    if snap.inactive_count > 0 {
                        pill(ui, &tr!("{} inactive(s)", snap.inactive_count), pal().muted);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let synced = if snap.last_sync == 0 {
                            tr!("synchronisation…").to_string()
                        } else {
                            tr!("synchronisé {}", format_ago(snap.last_sync, snap.now))
                        };
                        ui.label(RichText::new(synced).size(11.0).color(pal().faint));
                    });
                });
                ui.add_space(12.0);

                if visible.is_empty() {
                    self.empty_state(ui, snap, !snap.tracked.is_empty());
                    return;
                }

                ScrollArea::vertical()
                    .id_salt("dashboard_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let spacing = 14.0;
                        let avail = ui.available_width();
                        let cols = (((avail + spacing) / (CARD_MIN_WIDTH + spacing)).floor()
                            as usize)
                            .max(1);
                        let width = if cols <= 1 {
                            avail
                        } else {
                            (avail - spacing * (cols as f32 - 1.0)) / cols as f32
                        };
                        ui.spacing_mut().item_spacing = vec2(spacing, spacing);
                        let mut cards: Vec<(&Tracked, usize)> = visible
                            .iter()
                            .copied()
                            .map(|tracked| {
                                let permissions = snap
                                    .pending_permissions
                                    .get(&tracked.id)
                                    .copied()
                                    .unwrap_or(0);
                                (tracked, permissions)
                            })
                            .collect();
                        // Ordre d'importance : action requise, puis en cours,
                        // puis inactives. Le tri est stable à l'intérieur de
                        // chaque groupe.
                        cards.sort_by_key(|(tracked, permissions)| {
                            card_priority(tracked, *permissions)
                        });
                        ui.horizontal_wrapped(|ui| {
                            for (tracked, permissions) in cards {
                                self.session_card(ui, tracked, width, snap.now, permissions);
                            }
                        });
                    });
            });
    }

    fn empty_state(&mut self, ui: &mut Ui, snap: &Snapshot, other_hosts: bool) {
        ui.add_space(60.0);
        ui.vertical_centered(|ui| {
            let title = if other_hosts {
                tr!("Aucune session suivie sur cet hôte")
            } else {
                tr!("Aucune session suivie")
            };
            ui.label(RichText::new(title).size(23.0).strong().color(pal().text));
            ui.add_space(6.0);
            let description = if other_hosts {
                tr!(
                    "Les sessions des autres hôtes sont masquées. Suis ou crée une session sur cet hôte pour la voir ici."
                )
            } else {
                tr!(
                    "Choisis une ou plusieurs sessions OpenCode à surveiller. Tu pourras voir leur état, leurs sous-agents et leur contexte en un coup d'œil."
                )
            };
            ui.label(RichText::new(description).size(13.5).color(pal().muted));
            ui.add_space(18.0);
            if ui.add(primary_button(tr!("+  Nouvelle session"))).clicked() {
                self.open_create_dialog(snap);
            }
            ui.add_space(6.0);
            if ui.button(tr!("Suivre une session existante")).clicked() {
                self.picker_open = true;
                self.send(Command::RefreshCatalog);
            }
            if !snap.connected {
                ui.add_space(14.0);
                ui.label(
                    RichText::new(
                        "Le service OpenCode n'est pas joignable. Lance `opencode` puis clique sur Réessayer.",
                    )
                    .size(12.5)
                    .color(pal().amber),
                );
                if ui.button(tr!("Réessayer la connexion")).clicked() {
                    self.send(Command::Retry);
                }
            }
        });
    }

    fn session_card(
        &mut self,
        ui: &mut Ui,
        t: &Tracked,
        width: f32,
        now: i64,
        pending_permissions: usize,
    ) {
        let (rect, response) = ui.allocate_exact_size(vec2(width, CARD_HEIGHT), Sense::click());
        let hovered = response.hovered();
        let tone = card_tone(t, pending_permissions);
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
            [inner.width() - 30.0, 22.0],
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
            let (color, label, blink) = card_status(t, pending_permissions);
            status_dot(ui, color, blink);
            pill(ui, label, color);
            if pending_permissions > 0 {
                pill(ui, &tr!("{} PERM.", pending_permissions), pal().amber);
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
        } else if response.clicked() {
            if t.missing {
                self.confirm_remove = Some(t.id.clone());
            } else {
                self.view = View::Detail(t.id.clone());
                self.input.clear();
                self.pending_restore = None;
                self.send(Command::Open(t.id.clone()));
                self.focus_input = true;
            }
        }

        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }

    // -----------------------------------------------------------------------
    // Vue détaillée
    // -----------------------------------------------------------------------

    fn detail_view(&mut self, root: &mut Ui, snap: &Snapshot, id: &str) {
        let detail: Arc<Detail> = snap
            .detail
            .clone()
            .filter(|d| d.id == id)
            .unwrap_or_else(|| Arc::new(Detail::new(id.to_string())));

        let effective_waiting = self
            .shared
            .lock()
            .unwrap()
            .pending_permission_count(&detail.id);
        let child_waiting = effective_waiting.saturating_sub(detail.permissions.len());

        self.detail_side_panel(root, &detail, snap.now, snap.connected, effective_waiting);
        self.composer(root, &detail, snap.now, child_waiting);
        self.detail_chat(root, &detail, snap.now, effective_waiting);
    }

    fn detail_side_panel(
        &mut self,
        root: &mut Ui,
        d: &Detail,
        now: i64,
        connected: bool,
        effective_waiting: usize,
    ) {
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
                                        RichText::new(tr!("Interrompre l'exécution"))
                                            .size(12.5)
                                            .color(pal().amber),
                                    )
                                    .fill(pal().amber.gamma_multiply(0.10))
                                    .corner_radius(7),
                                )
                                .clicked()
                            {
                                self.send(Command::Interrupt(d.id.clone()));
                            }
                            ui.add_space(6.0);
                        }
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
                                self.open_model_picker(&d.id);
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
                                        self.view = View::Detail(child.id.clone());
                                        self.input.clear();
                                        self.focus_input = false;
                                        self.pending_restore = None;
                                        self.send(Command::Open(child.id.clone()));
                                    }
                                    if response.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                });
                            }
                        }

                        if effective_waiting > 0 {
                            ui.add_space(12.0);
                            let own = d.permissions.len();
                            let extra = effective_waiting.saturating_sub(own);
                            let text = if extra > 0 {
                                tr!(
                                    "! {} permission(s) en attente (dont {} via sous-agent)",
                                    effective_waiting,
                                    extra
                                )
                            } else {
                                tr!("! {} permission(s) en attente", effective_waiting)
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
                                    self.open_model_picker(&d.id);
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

    fn composer(&mut self, root: &mut Ui, d: &Detail, _now: i64, child_waiting: usize) {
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

                if !d.permissions.is_empty() {
                    let shown = d.permissions.len().min(2);
                    for permission in d.permissions.iter().take(shown) {
                        permission_card(ui, permission, d.id.as_str(), &self.tx);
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
                                        RichText::new(tr!("Interrompre"))
                                            .size(12.0)
                                            .color(pal().amber),
                                    )
                                    .fill(pal().amber.gamma_multiply(0.10))
                                    .corner_radius(8)
                                    .min_size(vec2(button_width, 26.0)),
                                )
                                .clicked()
                            {
                                self.send(Command::Interrupt(d.id.clone()));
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
                            id: d.id.clone(),
                            text,
                        });
                        self.input.clear();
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
                        "Une nouvelle session OpenCode sera créée dans le répertoire choisi, puis ajoutée au tableau de bord.",
                    ))
                    .size(12.0)
                    .color(pal().muted),
                );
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
                let label = selected_model_label(snap, &self.create_model);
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
                if let Some(default) = &snap.default_model
                    && self.create_model.is_none()
                {
                    ui.label(
                        RichText::new(tr!(
                            "Défaut global : {} — le défaut du projet choisi reste prioritaire.",
                            default.name
                        ))
                        .size(10.5)
                        .color(pal().faint),
                    );
                }
                if snap.models_loading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            RichText::new(tr!("Chargement des modèles…"))
                                .size(10.5)
                                .color(pal().muted),
                        );
                    });
                }
                if let Some(err) = &snap.models_error {
                    ui.label(RichText::new(err).size(10.5).color(pal().red));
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
            self.send(Command::ListDir(start));
        }
        if pick_model {
            self.model_picker = Some(ModelPicker {
                target: ModelTarget::Create,
                search: String::new(),
            });
            self.send(Command::RefreshModels);
        }
        if create {
            self.send(Command::CreateSession {
                directory: self.create_dir.trim().to_string(),
                model: self.create_model.clone(),
            });
        }
        self.create_open = open && !cancel;
    }

    fn dir_picker(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let mut open = self.dir_picker_open;
        let mut cancel = false;
        let mut go: Option<String> = None;
        let mut choose: Option<String> = None;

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
                        && let Ok(home) = std::env::var("HOME")
                    {
                        go = Some(home);
                    }
                    if ui.button(tr!("Racine")).clicked() {
                        go = Some("/".to_string());
                    }
                    ui.checkbox(&mut self.dir_show_hidden, tr!("Dossiers cachés"));
                });
                ui.add_space(6.0);

                let listing = snap.dir_listing.clone();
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

        if let Some(path) = go {
            self.dir_path = path.clone();
            self.send(Command::ListDir(path));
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

        let current = match &picker.target {
            ModelTarget::Create => self.create_model.clone(),
            ModelTarget::Session(id) => current_model_ref(snap, id),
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

                if models_pending(snap) {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            RichText::new(tr!("Chargement…"))
                                .size(11.0)
                                .color(pal().muted),
                        );
                    });
                }
                if let Some(err) = &snap.models_error {
                    ui.label(RichText::new(err).size(10.5).color(pal().red));
                }

                let query = picker.search.trim().to_lowercase();
                ScrollArea::vertical()
                    .id_salt("model_picker_scroll")
                    .auto_shrink([false, false])
                    .max_height(400.0)
                    .show(ui, |ui| {
                        let mut shown = 0usize;
                        for model in &snap.models {
                            if !query.is_empty() {
                                let hay =
                                    format!("{} {} {}", model.name, model.id, model.provider_id)
                                        .to_lowercase();
                                if !hay.contains(&query) {
                                    continue;
                                }
                            }
                            shown += 1;
                            let is_current = current.as_ref() == Some(&model.model_ref());
                            ui.horizontal(|ui| {
                                let response = ui
                                    .selectable_label(
                                        is_current,
                                        RichText::new(&model.name).size(13.0).strong(),
                                    )
                                    .on_hover_text(model.label());
                                if response.clicked() {
                                    chosen = Some(Some(model.model_ref()));
                                }
                                ui.label(
                                    RichText::new(&model.provider_id)
                                        .size(10.0)
                                        .color(pal().faint),
                                );
                                if is_current {
                                    pill(ui, tr!("ACTUEL"), pal().accent);
                                }
                            });
                        }
                        if shown == 0 && !models_pending(snap) {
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
                ModelTarget::Session(id) => {
                    if let Some(model) = choice {
                        self.send(Command::SetModel {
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
        self.send(Command::SaveConfig);
    }

    fn settings_window(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let mut open = self.settings_open;
        let mut close = false;
        let mut language = snap.language;

        egui::Window::new(tr!("Paramètres"))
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
                ScrollArea::vertical()
                    .id_salt("settings_scroll")
                    .auto_shrink([false, false])
                    .max_height(620.0)
                    .show(ui, |ui| {
                        ui.set_width(560.0);

                        // --- Connexion -------------------------------------
                        ui.label(
                            RichText::new(tr!("Connexion"))
                                .size(11.0)
                                .strong()
                                .color(pal().faint),
                        );
                        ui.add_space(6.0);
                        ui.radio_value(&mut self.settings_use_remote, false, tr!("Local"));
                        ui.radio_value(
                            &mut self.settings_use_remote,
                            true,
                            tr!("Distant (SSH)"),
                        );

                        if self.settings_use_remote {
                            let remote = &mut self.settings_remote;
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.label(tr!("Hôte"));
                                ui.add(
                                    TextEdit::singleline(&mut remote.host)
                                        .hint_text(tr!("hôte ou IP"))
                                        .desired_width(240.0),
                                );
                                ui.label(tr!("Port"));
                                ui.add(
                                    egui::DragValue::new(&mut remote.port)
                                        .range(1..=65535),
                                );
                            });
                            ui.horizontal(|ui| {
                                ui.label(tr!("Utilisateur"));
                                ui.add(
                                    TextEdit::singleline(&mut remote.user)
                                        .desired_width(240.0),
                                );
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
                                            *passphrase = if pass.is_empty() {
                                                None
                                            } else {
                                                Some(pass)
                                            };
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

                            ui.add_space(4.0);
                            let mut service_file =
                                remote.service_file.clone().unwrap_or_default();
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
                            ui.label(
                                RichText::new(tr!(
                                    "La clé d'hôte est vérifiée via ~/.ssh/known_hosts (TOFU)."
                                ))
                                .size(10.0)
                                .color(pal().faint),
                            );
                            ui.label(
                                RichText::new(tr!(
                                    "Le mot de passe SSH est stocké dans le fichier de configuration local (chmod 600)."
                                ))
                                .size(10.0)
                                .color(pal().faint),
                            );

                            if snap.remote_connecting {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(
                                        RichText::new(tr!("Connexion SSH…"))
                                            .size(11.0)
                                            .color(pal().muted),
                                    );
                                });
                            }
                            if let Some(err) = &snap.remote_error {
                                ui.label(
                                    RichText::new(format!(
                                        "{} {}",
                                        tr!("Erreur de connexion"),
                                        err
                                    ))
                                    .size(10.5)
                                    .color(pal().red),
                                );
                            } else if snap.remote_connected
                                && let Some(label) = &snap.remote_label
                            {
                                ui.label(
                                    RichText::new(tr!("Connecté à {}", label))
                                        .size(10.5)
                                        .color(pal().green),
                                );
                            }
                        }

                        let connection = if self.settings_use_remote {
                            ConnectionConfig::Remote(self.settings_remote.clone())
                        } else {
                            ConnectionConfig::Local
                        };
                        let can_apply = !snap.remote_connecting
                            && (!self.settings_use_remote
                                || (!self.settings_remote.host.trim().is_empty()
                                    && !self.settings_remote.user.trim().is_empty()));
                        ui.add_space(8.0);
                        if ui
                            .add_enabled(
                                can_apply,
                                primary_button(tr!("Appliquer et se connecter")),
                            )
                            .clicked()
                        {
                            self.send(Command::ApplyConnection(connection));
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
        self.settings_open = open && !close;
    }

    fn picker(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let mut open = self.picker_open;
        let mut add: Option<String> = None;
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
                    ui.add(
                        TextEdit::singleline(&mut self.picker_search)
                            .hint_text(tr!("Rechercher un titre, un dossier, un ID…"))
                            .desired_width(330.0),
                    );
                    if ui.button(tr!("Rafraîchir")).clicked() {
                        self.send(Command::RefreshCatalog);
                    }
                    ui.checkbox(&mut self.picker_show_all, tr!("Inclure les sous-agents"));
                    if snap.catalog_loading {
                        ui.spinner();
                    }
                });
                if let Some(err) = &snap.catalog_error {
                    ui.add_space(4.0);
                    ui.label(RichText::new(err).size(11.5).color(pal().red));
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
                        for session in &snap.catalog {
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
                                .any(|t| t.id == session.id && t.host == snap.current_host);
                            Frame::new()
                                .fill(pal().card)
                                .corner_radius(CornerRadius::same(9))
                                .inner_margin(Margin::symmetric(12, 9))
                                .stroke(Stroke::new(1.0, pal().border))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let (color, label) = catalog_status(session, snap);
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
                                                    add = Some(session.id.clone());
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

        if let Some(id) = add {
            self.send(Command::AddTrack(id));
            open = false;
        }
        self.picker_open = open;
    }

    // -----------------------------------------------------------------------
    // Confirmation de fin de suivi
    // -----------------------------------------------------------------------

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
                if let View::Detail(open_id) = &self.view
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
}

// ---------------------------------------------------------------------------
// Composants et helpers
// ---------------------------------------------------------------------------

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
    let (color, label) = if snap.connected {
        (pal().green, tr!("Connecté"))
    } else {
        (pal().red, tr!("Hors ligne"))
    };
    let response = Frame::new()
        .fill(color.gamma_multiply(0.10))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                status_dot(ui, color, snap.connected);
                ui.label(RichText::new(label).size(10.5).strong().color(color));
                if snap.live {
                    ui.label(
                        RichText::new(tr!("•  temps réel"))
                            .size(9.5)
                            .color(pal().faint),
                    );
                }
            });
        });
    let endpoint = if let Some(label) = &snap.remote_label {
        format!("SSH {label}")
    } else if snap.service_url.is_empty() {
        tr!("URL inconnue").to_string()
    } else {
        snap.service_url.clone()
    };
    response.response.on_hover_text(tr!(
        "{}\nFlux temps réel : {}",
        endpoint,
        if snap.live {
            tr!("connecté")
        } else {
            tr!("déconnecté")
        }
    ));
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

fn models_pending(snap: &Snapshot) -> bool {
    snap.models_loading || (snap.models.is_empty() && snap.models_error.is_none())
}

fn selected_model_label(snap: &Snapshot, model: &Option<ModelRef>) -> String {
    match model {
        None => tr!("Défaut OpenCode").to_string(),
        Some(reference) => snap
            .models
            .iter()
            .find(|model| model.id == reference.id && model.provider_id == reference.provider_id)
            .map(|model| model.name.clone())
            .unwrap_or_else(|| reference.id.clone()),
    }
}

fn current_model_ref(snap: &Snapshot, session_id: &str) -> Option<ModelRef> {
    if let Some(detail) = &snap.detail
        && detail.id == session_id
    {
        return detail.info.as_ref().map(SessionInfo::model_ref);
    }
    snap.tracked
        .iter()
        .find(|tracked| tracked.id == session_id)
        .and_then(|tracked| tracked.info.as_ref())
        .map(SessionInfo::model_ref)
}

fn catalog_status(session: &SessionInfo, snap: &Snapshot) -> (Color32, &'static str) {
    if snap.active.contains(&session.id) {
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
