#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod config;
mod engine;
mod i18n;
mod model;
mod remote;
mod state;
mod theme;
mod ui;

use std::sync::{Arc, Mutex};

fn main() -> eframe::Result<()> {
    if std::env::args().any(|arg| arg == "--probe") {
        return probe();
    }

    let cfg = config::load();
    let language = cfg.language.unwrap_or_default();
    i18n::set_language(language);

    let shared = Arc::new(Mutex::new(state::Shared {
        language,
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

    eframe::run_native(
        "OpenCode Manager",
        options,
        Box::new(move |cc| Ok(Box::new(ui::ManagerApp::new(cc, shared, commands)))),
    )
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
    println!("connecté      : {}", sh.connected);
    println!("flux SSE      : {}", sh.live);
    println!("service       : {}", sh.service_url);
    if let Some(label) = &sh.remote_label {
        println!("SSH           : {label}");
    }
    if let Some(err) = &sh.remote_error {
        println!("SSH erreur    : {err}");
    }
    if let Some(err) = &sh.error {
        println!("erreur        : {err}");
    }
    println!("catalogue     : {} sessions", sh.catalog.len());
    println!("suivies       : {}", sh.tracked.len());
    for t in &sh.tracked {
        println!(
            "\n- {} [{}]\n  en cours={} depuis={:?} sous-agents={}/{} contexte={}/{}",
            t.title(),
            t.id,
            t.running,
            t.running_since,
            t.subagents_running,
            t.subagents_total,
            t.context_tokens,
            t.context_limit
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

    if let Some(id) = sh.tracked.first().map(|t| t.id.clone()) {
        drop(sh);
        let _ = commands.send(engine::Command::Open(id.clone()));
        std::thread::sleep(Duration::from_secs(2));
        let sh = shared.lock().unwrap();
        if let Some(detail) = &sh.detail {
            println!(
                "\ndétail        : {} messages, {} permission(s), {} sous-agent(s), contexte={}/{}",
                detail.messages.len(),
                detail.permissions.len(),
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
