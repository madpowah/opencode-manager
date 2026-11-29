//! Optional per-element Markdown colors.
//!
//! This is a small downstream patch used by OpenCode Manager so Markdown
//! headings, strong/emphasis text, inline code and blockquotes can follow the
//! OpenCode CLI theme instead of a single global text color.

use std::sync::{LazyLock, RwLock};

use egui::Color32;

#[derive(Clone, Copy, Debug)]
pub struct MarkdownColors {
    pub text: Color32,
    pub heading: Color32,
    pub strong: Color32,
    pub emphasis: Color32,
    pub code: Color32,
    pub block_quote: Color32,
    pub link: Color32,
    pub link_text: Color32,
}

static COLORS: LazyLock<RwLock<Option<MarkdownColors>>> = LazyLock::new(|| RwLock::new(None));

pub fn set_markdown_colors(colors: MarkdownColors) {
    *COLORS.write().unwrap() = Some(colors);
}

pub fn markdown_colors() -> Option<MarkdownColors> {
    *COLORS.read().unwrap()
}
