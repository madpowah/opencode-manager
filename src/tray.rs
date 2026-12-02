//! Icône de barre système (tray) et menu minimal.
//!
//! Sur Linux, le backend `ksni` de `tray-icon` ne dépend ni de GTK ni de
//! libappindicator. Si aucun hôte de tray n'est disponible (WSLg, session
//! minimale), la création échoue silencieusement et l'application continue.

use std::sync::mpsc::{self, Receiver, Sender};

use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};

pub enum TrayAction {
    Show,
    Quit,
}

pub struct Tray {
    tray: TrayIcon,
    show_item: MenuItem,
    quit_item: MenuItem,
    actions: Receiver<TrayAction>,
    last_tooltip: String,
    waiting: bool,
}

impl Tray {
    pub fn new(ctx: egui::Context) -> Option<Self> {
        let menu = Menu::new();
        let show_item = MenuItem::new(crate::tr!("Afficher OpenCode Manager"), true, None);
        let quit_item = MenuItem::new(crate::tr!("Quitter"), true, None);
        let separator = PredefinedMenuItem::separator();
        menu.append_items(&[&show_item, &separator, &quit_item])
            .ok()?;
        let show_id = show_item.id().clone();
        let quit_id = quit_item.id().clone();

        // Les handlers réveillent la boucle egui même quand la fenêtre est
        // réduite ou masquée.
        let (tx, actions) = mpsc::channel::<TrayAction>();
        let menu_tx: Sender<TrayAction> = tx.clone();
        let menu_show = show_id.clone();
        let menu_quit = quit_id.clone();
        let menu_ctx = ctx.clone();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event| {
            if event.id == menu_show {
                let _ = menu_tx.send(TrayAction::Show);
                menu_ctx.request_repaint();
            } else if event.id == menu_quit {
                let _ = menu_tx.send(TrayAction::Quit);
                menu_ctx.request_repaint();
            }
        })));

        let icon_tx = tx;
        let icon_ctx = ctx;
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = icon_tx.send(TrayAction::Show);
                icon_ctx.request_repaint();
            }
        }));

        let icon = make_icon(false)?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("OpenCode Manager")
            .with_icon(icon)
            .build()
            .map_err(|err| {
                eprintln!("[tray] icône indisponible: {err}");
                err
            })
            .ok()?;

        Some(Self {
            tray,
            actions,
            show_item,
            quit_item,
            last_tooltip: "OpenCode Manager".to_string(),
            waiting: false,
        })
    }

    pub fn poll(&self) -> Option<TrayAction> {
        self.actions.try_recv().ok()
    }

    pub fn set_status(&mut self, waiting: usize, total: usize) {
        let tooltip = if waiting > 0 {
            crate::tr!(
                "OpenCode Manager — {} en attente / {} session(s)",
                waiting,
                total
            )
        } else {
            crate::tr!("OpenCode Manager — {} session(s) suivie(s)", total)
        };
        if tooltip != self.last_tooltip {
            let _ = self.tray.set_tooltip(Some(tooltip.as_str()));
            self.last_tooltip = tooltip;
        }
        let now_waiting = waiting > 0;
        if now_waiting != self.waiting {
            if let Some(icon) = make_icon(now_waiting) {
                let _ = self.tray.set_icon(Some(icon));
            }
            self.waiting = now_waiting;
        }
    }

    pub fn set_language(&self) {
        self.show_item
            .set_text(crate::tr!("Afficher OpenCode Manager"));
        self.quit_item.set_text(crate::tr!("Quitter"));
    }
}

fn make_icon(waiting: bool) -> Option<Icon> {
    const SIZE: u32 = 32;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];

    let bg = [30u8, 41, 59, 255];
    let accent = [45u8, 212, 191, 255];
    let white = [255u8, 255, 255, 255];
    let alert = [251u8, 191, 36, 255];

    // Fond arrondi sombre.
    for y in 0..SIZE {
        for x in 0..SIZE {
            if rounded_rect(x as f32, y as f32, 2.0, 30.0, 7.0) {
                set(&mut rgba, SIZE, x, y, bg);
            }
        }
    }
    // Petit terminal stylisé : chevron + soulignement.
    draw_line(&mut rgba, SIZE, (9.0, 11.0), (15.0, 16.0), 2.0, accent);
    draw_line(&mut rgba, SIZE, (15.0, 16.0), (9.0, 21.0), 2.0, accent);
    draw_line(&mut rgba, SIZE, (17.0, 21.0), (24.0, 21.0), 2.0, white);
    if waiting {
        for y in 0..SIZE {
            for x in 0..SIZE {
                let dx = x as f32 - 24.0;
                let dy = y as f32 - 8.0;
                if dx * dx + dy * dy <= 16.0 {
                    set(&mut rgba, SIZE, x, y, alert);
                }
            }
        }
    }
    Icon::from_rgba(rgba, SIZE, SIZE).ok()
}

fn set(rgba: &mut [u8], size: u32, x: u32, y: u32, color: [u8; 4]) {
    if x >= size || y >= size {
        return;
    }
    let index = ((y * size + x) * 4) as usize;
    rgba[index..index + 4].copy_from_slice(&color);
}

fn rounded_rect(x: f32, y: f32, min: f32, max: f32, radius: f32) -> bool {
    if x < min || y < min || x > max || y > max {
        return false;
    }
    let cx = x.clamp(min + radius, max - radius);
    let cy = y.clamp(min + radius, max - radius);
    let dx = x - cx;
    let dy = y - cy;
    dx * dx + dy * dy <= radius * radius
}

fn draw_line(
    rgba: &mut [u8],
    size: u32,
    from: (f32, f32),
    to: (f32, f32),
    width: f32,
    color: [u8; 4],
) {
    let min_x = from.0.min(to.0).floor() as i32 - width as i32 - 1;
    let max_x = from.0.max(to.0).ceil() as i32 + width as i32 + 1;
    let min_y = from.1.min(to.1).floor() as i32 - width as i32 - 1;
    let max_y = from.1.max(to.1).ceil() as i32 + width as i32 + 1;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            if distance_to_segment(px, py, from, to) <= width / 2.0 && x >= 0 && y >= 0 {
                set(rgba, size, x as u32, y as u32, color);
            }
        }
    }
}

fn distance_to_segment(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let vx = b.0 - a.0;
    let vy = b.1 - a.1;
    let length_sq = vx * vx + vy * vy;
    if length_sq == 0.0 {
        return ((px - a.0).powi(2) + (py - a.1).powi(2)).sqrt();
    }
    let t = (((px - a.0) * vx + (py - a.1) * vy) / length_sq).clamp(0.0, 1.0);
    let cx = a.0 + t * vx;
    let cy = a.1 + t * vy;
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}
