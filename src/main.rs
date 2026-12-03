#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod config;
mod engine;
mod i18n;
mod model;
mod notify;
mod pairing;
mod remote;
mod state;
mod theme;
mod tray;
mod ui;
mod usage;

use std::sync::{Arc, Mutex};

fn main() -> eframe::Result<()> {
    if std::env::args().any(|arg| arg == "--probe") {
        return probe();
    }

    configure_graphics_environment();

    let cfg = config::load();
    let language = cfg.language.unwrap_or_default();
    i18n::set_language(language);
    theme::load_and_set(cfg.theme_override.as_deref());

    let shared = Arc::new(Mutex::new(state::Shared {
        language,
        notifications: cfg.notifications.unwrap_or(true),
        tray_enabled: cfg.tray.unwrap_or(true),
        ..Default::default()
    }));
    let commands = engine::start(shared.clone());

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 840.0])
            .with_min_inner_size([900.0, 600.0])
            .with_title("OpenCode Manager"),
        ..Default::default()
    };

    let result = eframe::run_native(
        "OpenCode Manager",
        options,
        Box::new(move |cc| Ok(Box::new(ui::ManagerApp::new(cc, shared, commands)))),
    );
    if let Err(err) = &result {
        eprintln!("Erreur de démarrage graphique : {err}");
        eprintln!(
            "Essaie OPENCODE_MANAGER_GL=native ou OPENCODE_MANAGER_BACKEND=wayland,              ou lance avec LIBGL_ALWAYS_SOFTWARE=1."
        );
    }
    result
}

/// Sur WSLg, le pilote OpenGL matériel est souvent instable (erreurs EGL,
/// crash au redimensionnement). On privilégie X11 + rendu logiciel par défaut.
/// Ces réglages doivent être appliqués avant la création de la boucle winit.
fn configure_graphics_environment() {
    let is_wsl = std::env::var_os("WSL_DISTRO_NAME").is_some()
        || std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .map(|release| {
                let release = release.to_lowercase();
                release.contains("microsoft") || release.contains("wsl")
            })
            .unwrap_or(false);
    let gl_override = std::env::var("OPENCODE_MANAGER_GL").unwrap_or_default();
    let use_software =
        gl_override.eq_ignore_ascii_case("software") || (is_wsl && gl_override.is_empty());
    if use_software && std::env::var_os("LIBGL_ALWAYS_SOFTWARE").is_none() {
        // Sûr ici : aucune thread n'est encore démarrée.
        unsafe {
            std::env::set_var("LIBGL_ALWAYS_SOFTWARE", "1");
        }
    }

    let backend = std::env::var("OPENCODE_MANAGER_BACKEND").unwrap_or_default();
    let use_x11 = backend.eq_ignore_ascii_case("x11") || (is_wsl && backend.is_empty());
    if use_x11 && std::env::var_os("DISPLAY").is_some() {
        unsafe {
            std::env::remove_var("WAYLAND_DISPLAY");
        }
    }

    if is_wsl {
        eprintln!(
            "[graphics] WSL détecté : rendu={}, backend={}              (OPENCODE_MANAGER_GL / OPENCODE_MANAGER_BACKEND pour modifier)",
            if use_software { "logiciel" } else { "natif" },
            if use_x11 { "X11" } else { "Wayland" }
        );
    }
}

/// Mode diagnostic sans interface : utile pour vérifier la connexion au
/// service OpenCode et l'état des sessions suivies.
fn probe() -> eframe::Result<()> {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    let shared = Arc::new(Mutex::new(state::Shared::default()));
    let commands = engine::start(shared.clone());
    std::thread::sleep(Duration::from_secs(5));

    let theme = theme::global();
    println!(
        "thème CLI     : {} · mode={} · {} · source={}",
        theme.name,
        theme.configured_mode,
        if theme.dark { "dark" } else { "light" },
        theme.source
    );
    println!("config CLI    : {}", theme.config_path.display());

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime diagnostic");
    if let Ok(api) = api::Api::discover() {
        if let Ok(models) = rt.block_on(api.list_models()) {
            let default = rt
                .block_on(api.default_model())
                .ok()
                .flatten()
                .map(|model| model.name)
                .unwrap_or_else(|| "—".to_string());
            println!("modèles       : {} (défaut : {})", models.len(), default);
        }
        let sample_dir = std::env::var("HOME").unwrap_or_else(|_| "/".to_string());
        if let Ok(listing) = rt.block_on(api.fs_list(&sample_dir)) {
            println!(
                "fs.list       : {} sous-dossier(s) dans {}",
                listing.entries.len(),
                listing.path
            );
        }
    }

    let sh = shared.lock().unwrap();
    for env in &sh.environments {
        println!(
            "environnement : {} [{}] connecté={} live={} service={}",
            env.config.label(),
            env.config.id,
            env.connected,
            env.live,
            env.service_url
        );
        if let Some(err) = &env.error {
            println!("  erreur      : {err}");
        }
        if let Some(usage) = &env.usage
            && let Some(go) = &usage.go
        {
            println!(
                "  forfait     : 5h {:.0}% restant · 7j {:.0}% · 30j {:.0}%",
                go.rolling.remaining(),
                go.weekly.remaining(),
                go.monthly.remaining()
            );
        }
        if let Some(err) = &env.usage_error {
            println!("  forfait err : {err}");
        }
        println!("  catalogue   : {} sessions", env.catalog.len());
    }
    println!("suivies       : {}", sh.tracked.len());
    for t in &sh.tracked {
        println!(
            "\n- {} [{} / {}]\n  en cours={} depuis={:?} sous-agents={}/{} contexte={}/{} questions={}",
            t.title(),
            t.host,
            t.id,
            t.running,
            t.running_since,
            t.subagents_running,
            t.subagents_total,
            t.context_tokens,
            t.context_limit,
            sh.pending_question_count(&t.id)
        );
        if let Some(info) = &t.info {
            println!(
                "  dossier={} agent={} modèle={}",
                info.dir_label(),
                info.agent,
                info.model_label()
            );
        }
    }

    if let Some((env, id)) = sh.tracked.first().map(|t| (t.host.clone(), t.id.clone())) {
        drop(sh);
        let _ = commands.send(engine::Command::Open { env, id });
        std::thread::sleep(Duration::from_secs(2));
        let sh = shared.lock().unwrap();
        if let Some(detail) = &sh.detail {
            println!(
                "\ndétail        : {} messages, {} permission(s), {} formulaire(s), {} sous-agent(s), contexte={}/{}",
                detail.messages.len(),
                detail.permissions.len(),
                detail.forms.len(),
                detail.children.len(),
                detail.context_tokens,
                detail.context_limit
            );
        } else {
            println!("\ndétail        : non chargé");
        }
    }
    Ok(())
}
