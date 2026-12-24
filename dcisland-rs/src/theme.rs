use std::fs;
use std::path::PathBuf;

use gpui_kit::{Hsla, rgb, rgba};

use crate::config::Config;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeSource {
    BuiltIn,
    RustyFiles,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThemeEntry {
    pub id: String,
    pub label: String,
    pub source: ThemeSource,
    pub bg_hex: u32,
    pub accent_hex: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub accent: Hsla,
    pub accent_u: u32,
    pub accent_soft: Hsla,
    pub accent_hover: Hsla,
    pub accent_border: Hsla,
    pub accent_fg: Hsla,
    pub panel_bg: Hsla,
    pub pill_bg: Hsla,
    pub input_bg: Hsla,
    pub surface: Hsla,
    pub surface_hover: Hsla,
    pub surface_active: Hsla,
    pub popover_bg: Hsla,
    pub tab_pill_bg: Hsla,
    pub liquid_lens_bg: Hsla,
    pub liquid_lens_rim: Hsla,
    pub liquid_lens_caustic: Hsla,
    pub specular_rim: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,
    pub text: Hsla,
    pub text_dim: Hsla,
    pub text_muted: Hsla,
    pub ok: Hsla,
    pub warn: Hsla,
    pub danger: Hsla,
    pub danger_bg: Hsla,
    pub active_theme_id: String,
    pub active_theme_label: String,
    pub active_surface: String,
    pub active_surface_label: String,
    pub rf_found: bool,
    pub rf_font: String,
    pub is_liquid: bool,
    pub is_oled: bool,
    pub font_family: Option<String>,
}

fn rustyfiles_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("rustyfiles")
}

pub fn normalize_surface(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "liquid" | "frosted" => "liquid",
        "tinted" | "tint" => "tinted",
        "solid" => "solid",
        "oled" => "oled",
        _ => "obsidian",
    }
}

pub fn pretty_surface_name(s: &str) -> &'static str {
    match normalize_surface(s) {
        "liquid" => "Liquid",
        "tinted" => "Tint",
        "solid" => "Solid",
        "oled" => "OLED",
        _ => "Obsidian",
    }
}

pub fn parse_hex_rgba(s: &str) -> Option<(u32, u8)> {
    let h = s.trim().trim_start_matches('#');
    if h.len() == 6 {
        Some((u32::from_str_radix(h, 16).ok()?, 0xFF))
    } else if h.len() == 8 {
        Some((u32::from_str_radix(&h[0..6], 16).ok()?, u8::from_str_radix(&h[6..8], 16).ok()?))
    } else {
        None
    }
}

fn with_alpha(c: u32, a: u8) -> Hsla {
    rgba((c << 8) | (a as u32)).into()
}

fn blend_rgb(base: u32, tint: u32, amount: f32) -> u32 {
    let t = amount.clamp(0.0, 1.0);
    let mix = |b: u32, x: u32| -> u32 {
        (b as f32 + (x as f32 - b as f32) * t).round().clamp(0.0, 255.0) as u32
    };
    (mix((base >> 16) & 0xFF, (tint >> 16) & 0xFF) << 16)
        | (mix((base >> 8) & 0xFF, (tint >> 8) & 0xFF) << 8)
        | mix(base & 0xFF, tint & 0xFF)
}

fn luminance(c: u32) -> f32 {
    0.299 * ((c >> 16) & 0xFF) as f32 + 0.587 * ((c >> 8) & 0xFF) as f32 + 0.114 * (c & 0xFF) as f32
}

pub fn pretty_theme_name(folder: &str) -> String {
    let clean = folder.split("--").last().unwrap_or(folder);
    clean
        .split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chs = w.chars();
            match chs.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chs.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn list_all_themes(dark: bool) -> Vec<ThemeEntry> {
    let mut out = vec![
        ThemeEntry { id: "builtin:default".into(), label: "Default".into(), source: ThemeSource::BuiltIn, bg_hex: if dark { 0x0B0F15 } else { 0xEDF1F7 }, accent_hex: 0x00B7C3 },
        ThemeEntry { id: "builtin:pitch".into(), label: "Pitch Black".into(), source: ThemeSource::BuiltIn, bg_hex: if dark { 0x050507 } else { 0xFAF8F2 }, accent_hex: if dark { 0xFACC15 } else { 0xCA8A04 } },
        ThemeEntry { id: "builtin:midnight".into(), label: "Midnight".into(), source: ThemeSource::BuiltIn, bg_hex: if dark { 0x0B0E1D } else { 0xEEF0FA }, accent_hex: 0x7C8CFF },
        ThemeEntry { id: "builtin:amber".into(), label: "Amber".into(), source: ThemeSource::BuiltIn, bg_hex: if dark { 0x12100E } else { 0xF7F4EF }, accent_hex: 0xF59E0B },
        ThemeEntry { id: "builtin:emerald".into(), label: "Emerald".into(), source: ThemeSource::BuiltIn, bg_hex: if dark { 0x091310 } else { 0xECF6F2 }, accent_hex: 0x10B981 },
    ];
    let dir = rustyfiles_dir().join("themes");
    if let Ok(rd) = fs::read_dir(&dir) {
        let mut rf = Vec::new();
        for ent in rd.flatten() {
            let p = ent.path();
            let tp = p.join("theme.toml");
            if p.is_dir() && tp.is_file() {
                if let Some(folder) = p.file_name().and_then(|s| s.to_str()) {
                    let mut bg_hex = if dark { 0x151B24 } else { 0xEFF3F8 };
                    let mut accent_hex = 0x00B7C3;
                    if let Ok(raw) = fs::read_to_string(&tp) {
                        if let Ok(tv) = toml::from_str::<toml::Value>(&raw) {
                            let sect = tv.get(if dark { "dark" } else { "light" }).or_else(|| tv.get("dark")).unwrap_or(&tv);
                            if let Some((c, _)) = sect.get("window_bg").and_then(|v| v.as_str()).and_then(parse_hex_rgba) {
                                bg_hex = c;
                            }
                            if let Some((c, _)) = sect.get("accent").and_then(|v| v.as_str()).and_then(parse_hex_rgba) {
                                accent_hex = c;
                            }
                        }
                    }
                    rf.push(ThemeEntry { id: format!("rf:{folder}"), label: pretty_theme_name(folder), source: ThemeSource::RustyFiles, bg_hex, accent_hex });
                }
            }
        }
        rf.sort_by(|a, b| a.label.to_ascii_lowercase().cmp(&b.label.to_ascii_lowercase()));
        out.extend(rf);
    }
    out
}

fn read_rf_tokens(folder: &str, dark: bool) -> Option<(Option<u32>, Option<u32>)> {
    let raw = fs::read_to_string(rustyfiles_dir().join("themes").join(folder).join("theme.toml")).ok()?;
    let tv = toml::from_str::<toml::Value>(&raw).ok()?;
    let sect = tv.get(if dark { "dark" } else { "light" }).or_else(|| tv.get("dark")).unwrap_or(&tv);
    let bg = sect.get("window_bg").and_then(|v| v.as_str()).and_then(parse_hex_rgba).map(|(c, _)| c);
    let acc = sect.get("accent").and_then(|v| v.as_str()).and_then(parse_hex_rgba).map(|(c, _)| c);
    Some((bg, acc))
}

pub fn load_palette(cfg: &Config) -> Palette {
    let mut rf_found = false;
    let mut rf_folder = String::new();
    let mut rf_font = String::new();
    let mut rf_acc: Option<u32> = None;
    let mut dark = cfg.theme_override != "light";

    let settings_path = rustyfiles_dir().join("settings.toml");
    if settings_path.is_file() {
        if let Ok(raw) = fs::read_to_string(&settings_path) {
            if let Ok(val) = toml::from_str::<toml::Value>(&raw) {
                rf_found = true;
                if let Some(t) = val.get("theme").and_then(|v| v.as_str()) {
                    if cfg.sync_rustyfiles_theme {
                        dark = match t.trim().to_ascii_lowercase().as_str() {
                            "light" => false,
                            "system" | "auto" => !crate::win::platform::apps_use_light_theme(),
                            _ => true,
                        };
                    }
                }
                if let Some(tf) = val.get("theme_folder").and_then(|v| v.as_str()) {
                    rf_folder = tf.trim().to_string();
                }
                if let Some(a) = val.get("accent_color").and_then(|v| v.as_str()) {
                    if cfg.sync_rustyfiles_theme {
                        rf_acc = parse_hex_rgba(a).map(|(c, _)| c);
                    }
                }
                if let Some(f) = val.get("font").and_then(|v| v.as_str()) {
                    rf_font = f.trim().to_string();
                }
            }
        }
    }

    let active_surface = normalize_surface(&cfg.glass_style).to_string();
    let is_liquid = active_surface == "liquid";
    let is_oled = active_surface == "oled";
    if is_oled {
        dark = true;
    }

    let active_theme_id = if cfg.sync_rustyfiles_theme && rf_found {
        if !rf_folder.is_empty() { format!("rf:{rf_folder}") } else { "builtin:default".into() }
    } else {
        cfg.theme_pick.clone()
    };

    let (tname, bg_opt, acc_opt) = if let Some(slug) = active_theme_id.strip_prefix("builtin:") {
        match slug {
            "pitch" => ("Pitch Black".into(), Some(if dark { 0x050507 } else { 0xFAF8F2 }), Some(if dark { 0xFACC15 } else { 0xCA8A04 })),
            "midnight" => ("Midnight".into(), Some(if dark { 0x0B0E1D } else { 0xEEF0FA }), Some(0x7C8CFF)),
            "amber" => ("Amber".into(), Some(if dark { 0x12100E } else { 0xF7F4EF }), Some(0xF59E0B)),
            "emerald" => ("Emerald".into(), Some(if dark { 0x091310 } else { 0xECF6F2 }), Some(0x10B981)),
            _ => ("Default".into(), Some(if dark { 0x0B0F15 } else { 0xEDF1F7 }), Some(0x00B7C3)),
        }
    } else if let Some(folder) = active_theme_id.strip_prefix("rf:") {
        if let Some((bg, acc)) = read_rf_tokens(folder, dark) {
            (pretty_theme_name(folder), bg, acc)
        } else {
            ("Default".into(), Some(if dark { 0x0B0F15 } else { 0xEDF1F7 }), Some(0x00B7C3))
        }
    } else {
        ("Default".into(), Some(if dark { 0x0B0F15 } else { 0xEDF1F7 }), Some(0x00B7C3))
    };

    let acc_u = acc_opt.or(rf_acc).unwrap_or(0x00B7C3);
    let accent: Hsla = rgb(acc_u).into();
    let accent_fg: Hsla = if luminance(acc_u) > 138.0 { rgb(0x070E14).into() } else { rgb(0xFFFFFF).into() };
    let op = cfg.glass_opacity.clamp(0.55, 0.96);
    let sh = cfg.glass_sheen.clamp(0.0, 1.0);
    let font_family = if cfg.sync_rustyfiles_font && rf_found && !rf_font.is_empty() { Some(rf_font.clone()) } else { None };
    let mode_tag = if is_oled { "OLED" } else if dark { "Dark" } else { "Light" };

    if dark {
        let mut base = if is_oled { 0x000000 } else { bg_opt.unwrap_or(0x0B0F15) };
        if is_liquid {
            base = blend_rgb(blend_rgb(base, acc_u, 0.08 * sh), 0x101824, 0.14 * sh);
        } else if active_surface == "tinted" {
            base = blend_rgb(base, acc_u, 0.14);
        }
        let bg_a: u8 = match active_surface.as_str() {
            "solid" | "oled" => 0xFF,
            "liquid" => ((0.76 + 0.21 * op) * 255.0).round().clamp(206.0, 250.0) as u8,
            "tinted" => 0xEE,
            _ => 0xF7,
        };
        let card_a: u8 = if is_liquid { ((0.72 + 0.22 * op) * 255.0).round().clamp(185.0, 240.0) as u8 } else { 0xE0 };
        let surface_hex = if is_oled { 0x0A0C10 } else { blend_rgb(base, 0xFFFFFF, 0.06) };
        let input_hex = if is_oled { 0x07080B } else { blend_rgb(base, 0x000000, 0.25) };

        Palette {
            dark: true,
            accent,
            accent_u: acc_u,
            accent_soft: with_alpha(acc_u, 0x2C),
            accent_hover: with_alpha(acc_u, 0x42),
            accent_border: with_alpha(acc_u, 0x92),
            accent_fg,
            panel_bg: with_alpha(base, bg_a),
            pill_bg: if cfg.pure_black_island { rgb(0x000000).into() } else { with_alpha(base, bg_a.max(0xEE)) },
            input_bg: with_alpha(input_hex, 0xD8),
            surface: with_alpha(surface_hex, card_a),
            surface_hover: with_alpha(0xFFFFFF, 0x18),
            surface_active: with_alpha(0xFFFFFF, 0x26),
            popover_bg: with_alpha(blend_rgb(base, 0xFFFFFF, 0.04), 0xF4),
            tab_pill_bg: with_alpha(acc_u, 0x36),
            liquid_lens_bg: with_alpha(blend_rgb(0xFFFFFF, acc_u, 0.22), 0x36),
            liquid_lens_rim: with_alpha(0xFFFFFF, (118.0 + 75.0 * sh) as u8),
            liquid_lens_caustic: with_alpha(acc_u, (96.0 + 95.0 * sh) as u8),
            specular_rim: with_alpha(0xFFFFFF, if is_liquid { (88.0 + 82.0 * sh) as u8 } else { 0x36 }),
            border: with_alpha(0xFFFFFF, 0x1D),
            border_strong: with_alpha(0xFFFFFF, 0x34),
            text: rgb(0xF3F6FA).into(),
            text_dim: with_alpha(0xD2DCE8, 0xD8),
            text_muted: with_alpha(0x9FB0C4, 0xB8),
            ok: rgb(0x34D399).into(),
            warn: rgb(0xFBBF24).into(),
            danger: rgb(0xF87171).into(),
            danger_bg: with_alpha(0xF87171, 0x24),
            active_theme_id,
            active_theme_label: format!("{tname} · {mode_tag}"),
            active_surface_label: pretty_surface_name(&active_surface).into(),
            active_surface,
            rf_found,
            rf_font,
            is_liquid,
            is_oled,
            font_family,
        }
    } else {
        let mut base = bg_opt.unwrap_or(0xF2F5FA);
        if is_liquid {
            base = blend_rgb(base, acc_u, 0.06 * sh);
        } else if active_surface == "tinted" {
            base = blend_rgb(base, acc_u, 0.10);
        }
        let bg_a: u8 = if active_surface == "solid" { 0xFF } else if is_liquid { (op * 255.0).round().clamp(168.0, 248.0) as u8 } else { 0xF5 };
        Palette {
            dark: false,
            accent,
            accent_u: acc_u,
            accent_soft: with_alpha(acc_u, 0x22),
            accent_hover: with_alpha(acc_u, 0x34),
            accent_border: with_alpha(acc_u, 0x80),
            accent_fg,
            panel_bg: with_alpha(base, bg_a),
            pill_bg: if cfg.pure_black_island { rgb(0x000000).into() } else { with_alpha(base, bg_a) },
            input_bg: with_alpha(0x0F172A, 0x0C),
            surface: with_alpha(0xFFFFFF, 0xD8),
            surface_hover: with_alpha(0x0F172A, 0x10),
            surface_active: with_alpha(0x0F172A, 0x1C),
            popover_bg: with_alpha(0xFFFFFF, 0xF6),
            tab_pill_bg: with_alpha(acc_u, 0x26),
            liquid_lens_bg: with_alpha(0xFFFFFF, 0xC8),
            liquid_lens_rim: with_alpha(0xFFFFFF, 0xEC),
            liquid_lens_caustic: with_alpha(acc_u, 0x88),
            specular_rim: with_alpha(0xFFFFFF, 0xE6),
            border: with_alpha(0x0F172A, 0x1A),
            border_strong: with_alpha(0x0F172A, 0x2E),
            text: rgb(0x0F172A).into(),
            text_dim: rgb(0x334155).into(),
            text_muted: rgb(0x64748B).into(),
            ok: rgb(0x059669).into(),
            warn: rgb(0xD97706).into(),
            danger: rgb(0xDC2626).into(),
            danger_bg: with_alpha(0xDC2626, 0x1C),
            active_theme_id,
            active_theme_label: format!("{tname} · {mode_tag}"),
            active_surface_label: pretty_surface_name(&active_surface).into(),
            active_surface,
            rf_found,
            rf_font,
            is_liquid,
            is_oled: false,
            font_family,
        }
    }
}
