//! Résolution du thème OpenCode CLI.
//!
//! La configuration du vrai client est lue depuis
//! `$XDG_CONFIG_HOME/opencode/cli.json` (ou `~/.config/opencode/cli.json`),
//! puis `OPENCODE_CLI_CONFIG_CONTENT` est fusionné par-dessus comme le fait
//! OpenCode. Le thème résolu sert à la fois à l'habillage de l'application et
//! au rendu Markdown.

use std::collections::BTreeSet;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, OnceLock, RwLock};

use eframe::egui::Color32;
use serde_json::{Map, Value};

const BUILTIN_THEMES_JSON: &str = include_str!("../assets/themes.json");
static BUILTIN_THEMES: OnceLock<Value> = OnceLock::new();

fn fallback_bg() -> Color32 {
    Color32::from_rgb(12, 14, 18)
}
fn fallback_text() -> Color32 {
    Color32::from_rgb(228, 232, 240)
}
fn fallback_accent() -> Color32 {
    Color32::from_rgb(88, 145, 255)
}
fn fallback_green() -> Color32 {
    Color32::from_rgb(74, 222, 128)
}
fn fallback_amber() -> Color32 {
    Color32::from_rgb(250, 194, 76)
}
fn fallback_red() -> Color32 {
    Color32::from_rgb(248, 113, 113)
}

#[derive(Clone, Debug)]
pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub input_bg: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub on_destructive: Color32,
    pub green: Color32,
    pub amber: Color32,
    pub red: Color32,
}

impl Default for Palette {
    fn default() -> Self {
        let bg = fallback_bg();
        let text = fallback_text();
        Self {
            bg,
            panel: Color32::from_rgb(19, 22, 29),
            card: Color32::from_rgb(25, 29, 37),
            card_hover: Color32::from_rgb(31, 36, 46),
            input_bg: Color32::from_rgb(15, 18, 24),
            border: Color32::from_rgb(44, 51, 65),
            text,
            muted: Color32::from_rgb(142, 151, 168),
            faint: Color32::from_rgb(100, 108, 123),
            accent: fallback_accent(),
            on_accent: Color32::WHITE,
            on_destructive: Color32::WHITE,
            green: fallback_green(),
            amber: fallback_amber(),
            red: fallback_red(),
        }
    }
}

#[derive(Clone, Debug)]
#[allow(dead_code)] // toutes les couleurs du thème CLI ne sont pas exposées par egui_commonmark
pub struct MarkdownColors {
    pub text: Color32,
    pub heading: Color32,
    pub link: Color32,
    pub link_text: Color32,
    pub code: Color32,
    pub block_quote: Color32,
    pub emphasis: Color32,
    pub strong: Color32,
    pub horizontal_rule: Color32,
    pub list_item: Color32,
    pub list_enumeration: Color32,
    pub image: Color32,
    pub image_text: Color32,
    pub code_block: Color32,
    pub code_bg: Color32,
}

#[derive(Clone, Debug)]
pub struct SyntaxColors {
    pub comment: Color32,
    pub keyword: Color32,
    pub function: Color32,
    pub variable: Color32,
    pub string: Color32,
    pub number: Color32,
    pub type_name: Color32,
    pub operator: Color32,
    pub punctuation: Color32,
}

#[derive(Clone, Debug)]
pub struct CliTheme {
    pub name: String,
    pub configured_mode: String,
    pub dark: bool,
    pub source: String,
    pub config_path: PathBuf,
    pub theme_path: Option<PathBuf>,
    pub palette: Palette,
    pub markdown: MarkdownColors,
    pub syntax_theme_name: String,
    pub tm_theme: String,
}

static GLOBAL_THEME: LazyLock<RwLock<Arc<CliTheme>>> =
    LazyLock::new(|| RwLock::new(Arc::new(CliTheme::load_with_override(None))));

pub fn global() -> Arc<CliTheme> {
    GLOBAL_THEME.read().unwrap().clone()
}

pub fn pal() -> Palette {
    global().palette.clone()
}

/// Installe les couleurs Markdown par élément dans le moteur de rendu.
pub fn install_markdown_colors(theme: &CliTheme) {
    egui_commonmark_backend::set_markdown_colors(egui_commonmark_backend::MarkdownColors {
        text: theme.markdown.text,
        heading: theme.markdown.heading,
        strong: theme.markdown.strong,
        emphasis: theme.markdown.emphasis,
        code: theme.markdown.code,
        block_quote: theme.markdown.block_quote,
        link: theme.markdown.link,
        link_text: theme.markdown.link_text,
    });
}

/// Recharge le thème, avec un nom forcé ou `None` pour suivre la config CLI.
pub fn load_and_set(name_override: Option<&str>) -> Arc<CliTheme> {
    let theme = Arc::new(CliTheme::load_with_override(name_override));
    *GLOBAL_THEME.write().unwrap() = theme.clone();
    theme
}

/// Noms des thèmes embarqués et des thèmes custom disponibles.
pub fn available_themes() -> Vec<String> {
    let mut names = BTreeSet::new();
    if let Some(themes) = builtin_themes()["themes"].as_array() {
        for theme in themes {
            if let Some(name) = theme["name"].as_str() {
                names.insert(name.to_string());
            }
        }
    }
    for dir in theme_dirs() {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("json")
                && let Some(name) = path.file_stem().and_then(|stem| stem.to_str())
            {
                names.insert(name.to_string());
            }
        }
    }
    names.insert(configured_theme_name());
    names.into_iter().collect()
}

pub fn followed_theme_name() -> String {
    configured_theme_name()
}

fn configured_theme_name() -> String {
    let config = read_json(&cli_config_path()).unwrap_or_else(|| Value::Object(Map::new()));
    let theme_config = &config["theme"];
    theme_config["name"]
        .as_str()
        .or_else(|| theme_config.as_str())
        .unwrap_or("opencode")
        .to_string()
}

impl CliTheme {
    pub fn load_with_override(name_override: Option<&str>) -> Self {
        let config_path = cli_config_path();
        let mut config = read_json(&config_path).unwrap_or_else(|| Value::Object(Map::new()));
        if let Ok(inline) = env::var("OPENCODE_CLI_CONFIG_CONTENT")
            && let Ok(value) = serde_json::from_str::<Value>(&inline)
        {
            deep_merge(&mut config, &value);
        }

        let theme_config = &config["theme"];
        let name = name_override
            .map(str::to_string)
            .or_else(|| {
                theme_config["name"]
                    .as_str()
                    .or_else(|| theme_config.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "opencode".to_string());
        let configured_mode = theme_config["mode"]
            .as_str()
            .unwrap_or("system")
            .to_string();

        let (theme_value, source, theme_path) = load_theme_document(&name);
        let resolved = Resolved::from_theme(&theme_value, &configured_mode, detect_system_dark());
        let syntax_theme_name = format!("opencode-cli-{}", sanitize_name(&name));
        let tm_theme = resolved.tm_theme(&syntax_theme_name);

        Self {
            name,
            configured_mode,
            dark: resolved.dark,
            source,
            config_path,
            theme_path,
            palette: resolved.palette,
            markdown: resolved.markdown,
            syntax_theme_name,
            tm_theme,
        }
    }
}

struct Resolved {
    dark: bool,
    palette: Palette,
    markdown: MarkdownColors,
    syntax: SyntaxColors,
}

impl Resolved {
    fn from_theme(theme: &Value, mode: &str, system_dark: bool) -> Self {
        let has_dark = theme.get("dark").is_some_and(Value::is_object);
        let has_light = theme.get("light").is_some_and(Value::is_object);
        let (dark, mode_key) = match mode.to_ascii_lowercase().as_str() {
            "light" if has_light => (false, "light"),
            "light" => (true, "dark"),
            "dark" if has_dark => (true, "dark"),
            "dark" => (false, "light"),
            _ if system_dark && has_dark => (true, "dark"),
            _ if has_light => (false, "light"),
            _ => (true, "dark"),
        };

        let mut merged = theme
            .get("base")
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
        if let Some(section) = theme.get(mode_key) {
            deep_merge(&mut merged, section);
        }
        let ctx = ColorContext { root: &merged };

        let bg = ctx.color("background.base").unwrap_or_else(fallback_bg);
        let text = ctx.color("text.base").unwrap_or_else(fallback_text);
        let panel = ctx
            .color("background.raised.base")
            .unwrap_or_else(|| mix(bg, text, 0.04));
        let card = ctx
            .color("background.raised.high")
            .unwrap_or_else(|| mix(panel, text, 0.05));
        let card_hover = ctx
            .color("background.raised.max")
            .unwrap_or_else(|| mix(card, text, 0.08));
        let input_bg = ctx
            .color("background.formfield.base")
            .or_else(|| ctx.color("background.base"))
            .unwrap_or(bg);
        let border = ctx
            .color("border.base")
            .unwrap_or_else(|| mix(bg, text, 0.18));
        let muted = ctx
            .color("text.muted")
            .unwrap_or_else(|| mix(text, bg, 0.4));
        let faint = ctx.color("text.faint").unwrap_or_else(|| {
            if dark {
                mix(muted, bg, 0.35)
            } else {
                mix(muted, bg, 0.15)
            }
        });
        let accent = ctx
            .color("hue.interactive.400")
            .or_else(|| ctx.color("hue.accent.400"))
            .or_else(|| ctx.color("markdown.link"))
            .unwrap_or_else(fallback_accent);
        let green = ctx
            .color("hue.green.400")
            .or_else(|| ctx.color("text.feedback.success.base"))
            .unwrap_or_else(fallback_green);
        let amber = ctx
            .color("text.feedback.warning.base")
            .or_else(|| ctx.color("hue.yellow.400"))
            .unwrap_or_else(fallback_amber);
        let red = ctx
            .color("hue.red.400")
            .or_else(|| ctx.color("text.feedback.error.base"))
            .unwrap_or_else(fallback_red);
        let on_accent = ctx.color("text.action.primary.base").unwrap_or(if dark {
            Color32::WHITE
        } else {
            Color32::BLACK
        });
        let on_destructive = ctx
            .color("text.action.destructive.base")
            .unwrap_or(Color32::WHITE);

        let palette = Palette {
            bg,
            panel,
            card,
            card_hover,
            input_bg,
            border,
            text,
            muted,
            faint,
            accent,
            on_accent,
            on_destructive,
            green,
            amber,
            red,
        };

        let md = |paths: &[&str], fallback: Color32| ctx.color_any(paths).unwrap_or(fallback);
        let markdown = MarkdownColors {
            text: md(&["markdown.text"], text),
            heading: md(&["markdown.heading"], accent),
            link: md(&["markdown.link"], accent),
            link_text: md(&["markdown.linkText"], accent),
            code: md(&["markdown.code"], green),
            block_quote: md(&["markdown.blockQuote"], muted),
            emphasis: md(&["markdown.emphasis"], text),
            strong: md(&["markdown.strong"], text),
            horizontal_rule: md(&["markdown.horizontalRule"], border),
            list_item: md(&["markdown.listItem"], text),
            list_enumeration: md(&["markdown.listEnumeration"], accent),
            image: md(&["markdown.image"], accent),
            image_text: md(&["markdown.imageText"], muted),
            code_block: md(&["markdown.codeBlock"], text),
            code_bg: ctx
                .color("background.raised.base")
                .unwrap_or_else(|| mix(bg, text, 0.06)),
        };

        let syntax = SyntaxColors {
            comment: md(&["syntax.comment"], markdown.block_quote),
            keyword: md(&["syntax.keyword"], markdown.heading),
            function: md(&["syntax.function"], markdown.link),
            variable: md(&["syntax.variable"], red),
            string: md(&["syntax.string"], green),
            number: md(&["syntax.number"], amber),
            type_name: md(&["syntax.type"], markdown.block_quote),
            operator: md(&["syntax.operator"], markdown.link_text),
            punctuation: md(&["syntax.punctuation"], text),
        };

        Self {
            dark,
            palette,
            markdown,
            syntax,
        }
    }

    fn tm_theme(&self, name: &str) -> String {
        let background = hex(self.markdown.code_bg);
        let foreground = hex(self.markdown.code_block);
        let mut out = String::new();
        out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        out.push_str("<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n");
        out.push_str("<plist version=\"1.0\"><dict><key>name</key><string>");
        out.push_str(&escape_xml(name));
        out.push_str("</string><key>settings</key><array>");
        // Réglage global
        out.push_str("<dict><key>settings</key><dict>");
        out.push_str(&format!(
            "<key>background</key><string>{background}</string>"
        ));
        out.push_str(&format!(
            "<key>foreground</key><string>{foreground}</string>"
        ));
        out.push_str("</dict></dict>");
        for (scope, color) in [
            ("comment", self.syntax.comment),
            ("keyword, storage, storage.modifier", self.syntax.keyword),
            (
                "entity.name.function, support.function, meta.function-call",
                self.syntax.function,
            ),
            (
                "variable, variable.parameter, variable.other",
                self.syntax.variable,
            ),
            ("string, string.quoted", self.syntax.string),
            (
                "constant.numeric, constant.language, constant",
                self.syntax.number,
            ),
            (
                "entity.name.type, entity.name.class, support.type, storage.type",
                self.syntax.type_name,
            ),
            ("keyword.operator", self.syntax.operator),
            ("punctuation, meta.brace", self.syntax.punctuation),
        ] {
            out.push_str("<dict><key>name</key><string>");
            out.push_str(&escape_xml(scope));
            out.push_str("</string><key>scope</key><string>");
            out.push_str(&escape_xml(scope));
            out.push_str("</string><key>settings</key><dict><key>foreground</key><string>");
            out.push_str(&hex(color));
            out.push_str("</string></dict></dict>");
        }
        out.push_str("</array></dict></plist>");
        out
    }
}

struct ColorContext<'a> {
    root: &'a Value,
}

impl<'a> ColorContext<'a> {
    fn color(&self, path: &str) -> Option<Color32> {
        let value = lookup(self.root, path, 0)?;
        parse_color(value.as_str()?)
    }

    fn color_any(&self, paths: &[&str]) -> Option<Color32> {
        paths.iter().find_map(|path| self.color(path))
    }
}

fn lookup<'a>(root: &'a Value, path: &str, depth: usize) -> Option<&'a Value> {
    if depth > 32 {
        return None;
    }
    let mut node = root;
    for segment in path.split('.').filter(|segment| !segment.is_empty()) {
        node = node.get(segment)?;
        if let Some(alias) = node.as_str().and_then(|s| s.strip_prefix('$')) {
            node = lookup(root, alias, depth + 1)?;
        }
    }
    Some(node)
}

fn parse_color(value: &str) -> Option<Color32> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("transparent") {
        return Some(Color32::TRANSPARENT);
    }
    let hex = value.strip_prefix('#')?;
    let (r, g, b, a) = match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            (r, g, b, 255)
        }
        6 => (
            u8::from_str_radix(&hex[0..2], 16).ok()?,
            u8::from_str_radix(&hex[2..4], 16).ok()?,
            u8::from_str_radix(&hex[4..6], 16).ok()?,
            255,
        ),
        8 => (
            u8::from_str_radix(&hex[0..2], 16).ok()?,
            u8::from_str_radix(&hex[2..4], 16).ok()?,
            u8::from_str_radix(&hex[4..6], 16).ok()?,
            u8::from_str_radix(&hex[6..8], 16).ok()?,
        ),
        _ => return None,
    };
    Some(Color32::from_rgba_unmultiplied(r, g, b, a))
}

/// Mélange `base` vers `color` (0.0 = base, 1.0 = color).
pub fn tint(base: Color32, color: Color32, amount: f32) -> Color32 {
    mix(base, color, amount)
}

fn mix(a: Color32, b: Color32, amount: f32) -> Color32 {
    let t = amount.clamp(0.0, 1.0);
    let lerp = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(lerp(a.r(), b.r()), lerp(a.g(), b.g()), lerp(a.b(), b.b()))
}

fn hex(color: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b())
}

fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn sanitize_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    if cleaned.is_empty() {
        "opencode".to_string()
    } else {
        cleaned
    }
}

fn config_root() -> PathBuf {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("opencode")
}

pub fn cli_config_path() -> PathBuf {
    config_root().join("cli.json")
}

/// Devine si le terminal OpenCode est sombre. OpenCode publie le fond du
/// terminal dans `system-theme.json`; on l'utilise en priorité.
fn detect_system_dark() -> bool {
    if let Some(background) = system_theme_background()
        && let Some(color) = parse_color(&background)
    {
        let luminance =
            0.2126 * color.r() as f32 + 0.7152 * color.g() as f32 + 0.0722 * color.b() as f32;
        return luminance < 128.0;
    }
    if let Ok(value) = env::var("COLORFGBG")
        && let Some(index) = value
            .split(';')
            .next_back()
            .and_then(|part| part.parse::<u8>().ok())
    {
        return index <= 6 || index == 8;
    }
    true
}

fn system_theme_background() -> Option<String> {
    let state = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("."));
    let path = state.join("opencode/latest/tui/system-theme.json");
    let value = read_json(&path)?;
    value["colors"]["defaultBackground"]
        .as_str()
        .map(str::to_string)
}

fn load_theme_document(name: &str) -> (Value, String, Option<PathBuf>) {
    if let Some(path) = find_custom_theme(name)
        && let Some(value) = read_json(&path)
    {
        return (value, format!("fichier {}", path.display()), Some(path));
    }

    if let Some(document) = builtin_theme(name) {
        return (document, format!("thème intégré OpenCode « {name} »"), None);
    }

    let fallback = builtin_theme("opencode").unwrap_or_else(|| Value::Object(Map::new()));
    if name == "system" {
        (
            fallback,
            "thème « system » non résolu, repli sur opencode".to_string(),
            None,
        )
    } else {
        (
            fallback,
            format!("thème « {name} » introuvable, repli sur opencode"),
            None,
        )
    }
}

fn builtin_themes() -> &'static Value {
    BUILTIN_THEMES.get_or_init(|| {
        serde_json::from_str::<Value>(BUILTIN_THEMES_JSON)
            .unwrap_or_else(|_| Value::Object(Map::new()))
    })
}

fn builtin_theme(name: &str) -> Option<Value> {
    let themes = builtin_themes()["themes"].as_array()?;
    themes
        .iter()
        .find(|entry| entry["name"].as_str() == Some(name))
        .map(|entry| entry["document"].clone())
}

fn theme_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    // Un thème de projet est prioritaire sur le thème global, comme dans OpenCode.
    if let Ok(cwd) = env::current_dir() {
        for ancestor in cwd.ancestors() {
            dirs.push(ancestor.join(".opencode/themes"));
        }
    }
    if let Some(home) = env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".opencode/themes"));
    }
    dirs.push(config_root().join("themes"));
    dirs
}

fn find_custom_theme(name: &str) -> Option<PathBuf> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return None;
    }
    theme_dirs()
        .into_iter()
        .map(|dir| dir.join(format!("{name}.json")))
        .find(|path| path.is_file())
}

fn read_json(path: &Path) -> Option<Value> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn deep_merge(base: &mut Value, over: &Value) {
    match (base, over) {
        (Value::Object(base), Value::Object(over)) => {
            for (key, value) in over {
                match base.get_mut(key) {
                    Some(existing) => deep_merge(existing, value),
                    None => {
                        base.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (base, over) => *base = over.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_theme() -> Value {
        builtin_theme("opencode").expect("thème opencode intégré")
    }

    #[test]
    fn parses_hex_colors() {
        assert_eq!(parse_color("#000000"), Some(Color32::BLACK));
        assert_eq!(parse_color("#fff"), Some(Color32::WHITE));
        assert_eq!(parse_color("transparent"), Some(Color32::TRANSPARENT));
        assert_eq!(parse_color("#ffffffff"), Some(Color32::WHITE));
        assert_eq!(parse_color("nope"), None);
    }

    #[test]
    fn resolves_default_opencode_theme() {
        let resolved = Resolved::from_theme(&default_theme(), "dark", true);
        assert!(resolved.dark);
        assert_eq!(hex(resolved.palette.bg), "#080808");
        assert_eq!(hex(resolved.palette.panel), "#141414");
        assert_eq!(hex(resolved.palette.text), "#ffffff");
        assert_eq!(hex(resolved.markdown.heading), "#9d7cd8");
        assert_eq!(hex(resolved.syntax.keyword), "#9d7cd8");
        assert_eq!(hex(resolved.markdown.link_text), "#56b6c2");
    }

    #[test]
    fn lists_available_themes() {
        let names = available_themes();
        assert!(names.iter().any(|name| name == "opencode"));
        assert!(names.iter().any(|name| name == "tokyonight"));
        assert!(names.iter().any(|name| name == "catppuccin"));
    }

    #[test]
    fn loads_a_named_theme_override() {
        let theme = CliTheme::load_with_override(Some("tokyonight"));
        assert_eq!(theme.name, "tokyonight");
        assert!(theme.palette.bg.r() < 80);
        assert!(!theme.syntax_theme_name.is_empty());
    }

    #[test]
    fn resolves_builtin_tokyonight() {
        let theme = builtin_theme("tokyonight").expect("tokyonight intégré");
        let resolved = Resolved::from_theme(&theme, "dark", true);
        assert!(resolved.dark);
        assert_ne!(hex(resolved.palette.bg), "#080808");
        assert!(resolved.palette.bg.r() < 80);
    }

    #[test]
    fn generates_tm_theme_for_every_builtin() {
        let themes = builtin_themes()["themes"].as_array().unwrap();
        for entry in themes {
            let name = entry["name"].as_str().unwrap();
            let resolved = Resolved::from_theme(&entry["document"], "dark", true);
            let xml = resolved.tm_theme(name);
            let mut cursor = std::io::Cursor::new(xml.as_bytes());
            egui_commonmark::syntect::highlighting::ThemeSet::load_from_reader(&mut cursor)
                .unwrap_or_else(|err| panic!("tmTheme invalide pour {name}: {err}"));
        }
    }

    #[test]
    fn resolves_light_mode() {
        let resolved = Resolved::from_theme(&default_theme(), "light", true);
        assert!(!resolved.dark);
        assert!(resolved.palette.bg.r() > 200);
        assert!(resolved.palette.text.r() < 80);
        assert!(resolved.markdown.text.r() < 80);
    }

    #[test]
    fn generated_tm_theme_is_valid() {
        let resolved = Resolved::from_theme(&default_theme(), "dark", true);
        let xml = resolved.tm_theme("opencode-cli-test");
        let mut cursor = std::io::Cursor::new(xml.as_bytes());
        let theme = egui_commonmark::syntect::highlighting::ThemeSet::load_from_reader(&mut cursor)
            .expect("tmTheme valide");
        assert!(theme.settings.foreground.is_some());
    }

    #[test]
    fn inline_config_merges_theme() {
        let mut config = serde_json::json!({"theme": {"name": "opencode", "mode": "dark"}});
        let overlay = serde_json::json!({"theme": {"mode": "light"}});
        deep_merge(&mut config, &overlay);
        assert_eq!(config["theme"]["name"], "opencode");
        assert_eq!(config["theme"]["mode"], "light");
    }

    #[test]
    fn custom_theme_only_light_falls_back_to_dark_when_needed() {
        let theme = serde_json::json!({
            "base": {"text": {"base": "#111111"}},
            "light": {"hue": {}}
        });
        let resolved = Resolved::from_theme(&theme, "dark", true);
        assert!(!resolved.dark, "pas de section dark : on utilise light");
    }
}
