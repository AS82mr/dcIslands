use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

static CONFIG_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

pub fn set_override_path(p: PathBuf) {
    let _ = CONFIG_OVERRIDE.set(p);
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockMode {
    Top,
    Left,
    Right,
    Float,
}

impl DockMode {
    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "left" => Self::Left,
            "right" => Self::Right,
            "float" => Self::Float,
            _ => Self::Top,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Left => "left",
            Self::Right => "right",
            Self::Float => "float",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopStyle {
    Island, // Floating rounded pill (iPhone Dynamic Island look)
    Notch,  // Flush 0px cutout against top edge (MacBook Notch look)
}

impl TopStyle {
    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "notch" => Self::Notch,
            _ => Self::Island,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Island => "island",
            Self::Notch => "notch",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub dock_mode: String,             // "top" | "left" | "right" | "float"
    pub top_style: String,             // "island" | "notch"
    pub dock_pos_frac: f32,            // 0.0..=1.0 along docked edge
    pub dock_mon_x: i32,
    pub dock_mon_y: i32,
    pub float_x: i32,
    pub float_y: i32,
    pub auto_hide_idle: bool,
    pub auto_hide_invisible: bool,
    #[serde(default)]
    pub expand_on_hover: bool,
    pub pinned_open: bool,

    #[serde(default = "default_true")]
    pub show_media: bool,
    #[serde(default = "default_true")]
    pub show_volume_hud: bool,
    #[serde(default = "default_true")]
    pub show_brightness_hud: bool,
    #[serde(default = "default_true")]
    pub show_kbd_hud: bool,
    #[serde(default = "default_true")]
    pub show_notifications: bool,

    pub sync_rustyfiles_theme: bool,
    pub sync_rustyfiles_font: bool,
    #[serde(default = "default_true")]
    pub pure_black_island: bool,
    pub theme_pick: String,            // "builtin:*" | "custom:<folder>" | "rf:<folder>"
    pub theme_override: String,        // "dark" | "light"
    pub pre_sync_theme_pick: String,
    pub pre_sync_theme_override: String,
    pub glass_style: String,           // "liquid" | "obsidian" | "tinted" | "solid" | "oled"
    pub glass_opacity: f32,
    pub glass_sheen: f32,
    pub motion_preset: String,         // "dynamic" | "snappy" | "reduced"
    pub hover_dwell_ms: u64,
    pub collapse_delay_ms: u64,

    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    pub auto_install_updates: bool,
    pub beta_updates: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            dock_mode: "top".into(),
            top_style: "island".into(),
            dock_pos_frac: 0.5,
            dock_mon_x: -999999,
            dock_mon_y: -999999,
            float_x: -999999,
            float_y: -999999,
            auto_hide_idle: false,
            auto_hide_invisible: false,
            expand_on_hover: false,
            pinned_open: false,
            show_media: true,
            show_volume_hud: true,
            show_brightness_hud: true,
            show_kbd_hud: true,
            show_notifications: true,
            sync_rustyfiles_theme: false,
            sync_rustyfiles_font: false,
            pure_black_island: true,
            theme_pick: "builtin:default".into(),
            theme_override: "dark".into(),
            pre_sync_theme_pick: String::new(),
            pre_sync_theme_override: String::new(),
            glass_style: "liquid".into(),
            glass_opacity: 0.84,
            glass_sheen: 0.72,
            motion_preset: "dynamic".into(),
            hover_dwell_ms: 40,
            collapse_delay_ms: 380,
            auto_check_updates: true,
            auto_install_updates: false,
            beta_updates: false,
        }
    }
}

impl Config {
    pub fn dock(&self) -> DockMode {
        DockMode::from_str(&self.dock_mode)
    }

    pub fn top_look(&self) -> TopStyle {
        TopStyle::from_str(&self.top_style)
    }
}

pub fn config_path() -> PathBuf {
    if let Some(p) = CONFIG_OVERRIDE.get() {
        return p.clone();
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("dcisland")
        .join("config.json")
}

pub fn hub_file_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("dcisland")
        .join("hub.json")
}

pub fn load() -> Config {
    let p = config_path();
    let bak = p.with_extension("json.bak");
    for candidate in [&p, &bak] {
        if let Ok(raw) = fs::read_to_string(candidate) {
            if let Ok(mut cfg) = serde_json::from_str::<Config>(&raw) {
                cfg.glass_opacity = cfg.glass_opacity.clamp(0.55, 0.96);
                cfg.glass_sheen = cfg.glass_sheen.clamp(0.0, 1.0);
                return cfg;
            }
        }
    }
    Config::default()
}

pub fn save(cfg: &Config) {
    let p = config_path();
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let tmp = p.with_extension("json.tmp");
        let bak = p.with_extension("json.bak");
        if fs::write(&tmp, json).is_ok() {
            if p.is_file() {
                let _ = fs::copy(&p, &bak);
            }
            let _ = fs::rename(&tmp, &p);
        }
    }
}
