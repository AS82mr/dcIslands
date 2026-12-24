use std::fs;
use std::path::PathBuf;

use gpui_kit::{Hsla, rgb, rgba};

use crate::config::Config;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeSource {
    BuiltIn,
    Custom,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CustomThemeDraft {
    pub accent: u32,
    pub window_bg: u32,
    pub card_bg: u32,
    pub input_bg: u32,
    pub text: u32,
    pub border: u32,
}

impl Default for CustomThemeDraft {
    fn default() -> Self {
        Self::harmonize(0x00B7C3, 0x000000)
    }
}

impl CustomThemeDraft {
    pub fn harmonize(accent: u32, window_bg: u32) -> Self {
        let light = luminance(window_bg) > 150.0;
        let card_bg = if light {
            blend_rgb(window_bg, 0xFFFFFF, 0.85)
        } else if window_bg == 0x000000 {
            0x0B0C10
        } else {
            blend_rgb(window_bg, 0xFFFFFF, 0.06)
        };
        let input_bg = if light {
            blend_rgb(window_bg, 0x0F172A, 0.06)
        } else if window_bg == 0x000000 {
            0x07080B
        } else {
            blend_rgb(window_bg, 0x000000, 0.25)
        };
        let text = if light { 0x0F172A } else { 0xF3F6FA };
        let border = if light {
            blend_rgb(window_bg, 0x0F172A, 0.16)
        } else {
            blend_rgb(window_bg, accent, 0.20)
        };
        Self { accent, window_bg, card_bg, input_bg, text, border }
    }

    pub fn token(&self, idx: usize) -> u32 {
        match idx {
            0 => self.accent,
            1 => self.window_bg,
            2 => self.card_bg,
            3 => self.input_bg,
            4 => self.text,
            _ => self.border,
        }
    }

    pub fn set_token(&mut self, idx: usize, rgb24: u32) {
        match idx {
            0 => self.accent = rgb24,
            1 => self.window_bg = rgb24,
            2 => self.card_bg = rgb24,
            3 => self.input_bg = rgb24,
            4 => self.text = rgb24,
            _ => self.border = rgb24,
        }
    }
}

pub fn hsv_to_rgb(h_deg: f32, s: f32, v: f32) -> u32 {
    let h = h_deg.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;
    let (rp, gp, bp) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let r = ((rp + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let g = ((gp + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let b = ((bp + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    (r << 16) | (g << 8) | b
}

pub fn rgb_to_hsv(rgb24: u32) -> (f32, f32, f32) {
    let r = ((rgb24 >> 16) & 0xFF) as f32 / 255.0;
    let g = ((rgb24 >> 8) & 0xFF) as f32 / 255.0;
    let b = (rgb24 & 0xFF) as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d < 1e-5 {
        0.0
    } else if (max - r).abs() < 1e-5 {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if (max - g).abs() < 1e-5 {
        60.0 * (((b - r) / d) + 2.0)
    } else {
        60.0 * (((r - g) / d) + 4.0)
    };
    let s = if max < 1e-5 { 0.0 } else { d / max };
    (h, s, max)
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

pub fn custom_themes_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("dcisland")
        .join("themes")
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

fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_matches('-').chars().take(40).collect()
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

pub fn save_custom_theme_full(name: &str, draft: &CustomThemeDraft) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Enter a theme name first.".into());
    }
    let slug = slugify(trimmed);
    if slug.is_empty() {
        return Err("Name needs letters or numbers.".into());
    }
    let is_light = luminance(draft.window_bg) > 150.0;
    let (d_bg, d_card, d_inp, d_txt, d_bdr, l_bg, l_card, l_inp, l_txt, l_bdr) = if is_light {
        let dg = blend_rgb(0x0B0F15, draft.accent, 0.06);
        (
            dg,
            blend_rgb(dg, 0xFFFFFF, 0.06),
            blend_rgb(dg, 0x000000, 0.25),
            0xF3F6FA,
            blend_rgb(dg, draft.accent, 0.20),
            draft.window_bg,
            draft.card_bg,
            draft.input_bg,
            draft.text,
            draft.border,
        )
    } else {
        let lg = blend_rgb(0xF3F6FB, draft.accent, 0.06);
        (
            draft.window_bg,
            draft.card_bg,
            draft.input_bg,
            draft.text,
            draft.border,
            lg,
            blend_rgb(lg, 0xFFFFFF, 0.85),
            blend_rgb(lg, 0x0F172A, 0.05),
            0x0F172A,
            blend_rgb(lg, 0x0F172A, 0.14),
        )
    };
    let acc = draft.accent;
    let toml_body = format!(
        "# Custom dcIsland theme: {trimmed}\n\n\
         [dark]\n\
         window_bg = \"#{d_bg:06X}\"\n\
         content_bg = \"#{d_inp:06X}\"\n\
         card_bg = \"#{d_card:06X}\"\n\
         border = \"#{d_bdr:06X}\"\n\
         text = \"#{d_txt:06X}\"\n\
         accent = \"#{acc:06X}\"\n\n\
         [light]\n\
         window_bg = \"#{l_bg:06X}\"\n\
         content_bg = \"#{l_inp:06X}\"\n\
         card_bg = \"#{l_card:06X}\"\n\
         border = \"#{l_bdr:06X}\"\n\
         text = \"#{l_txt:06X}\"\n\
         accent = \"#{acc:06X}\"\n"
    );
    let dir = custom_themes_dir().join(&slug);
    fs::create_dir_all(&dir).map_err(|e| format!("Create dir failed: {e}"))?;
    fs::write(dir.join("theme.toml"), toml_body).map_err(|e| format!("Write failed: {e}"))?;
    Ok(format!("custom:{slug}"))
}

pub fn delete_custom_theme(id: &str) -> Result<(), String> {
    let Some(slug) = id.strip_prefix("custom:") else {
        return Err("Not a custom theme.".into());
    };
    if slug.is_empty() || slug.contains(['/', '\\', '.']) {
        return Err("Invalid theme id.".into());
    }
    let dir = custom_themes_dir().join(slug);
    if dir.is_dir() {
        fs::remove_dir_all(&dir).map_err(|e| format!("Delete failed: {e}"))?;
    }
    Ok(())
}

struct FullTokens {
    window_bg: Option<u32>,
    card_bg: Option<u32>,
    input_bg: Option<u32>,
    text: Option<u32>,
    border: Option<u32>,
    accent: Option<u32>,
}

fn read_full_tokens(path: &PathBuf, dark: bool) -> Option<FullTokens> {
    let raw = fs::read_to_string(path).ok()?;
    let tv = toml::from_str::<toml::Value>(&raw).ok()?;
    let sect = tv.get(if dark { "dark" } else { "light" }).or_else(|| tv.get("dark")).unwrap_or(&tv);
    let get = |k: &str| sect.get(k).and_then(|v| v.as_str()).and_then(parse_hex_rgba).map(|(c, _)| c);
    Some(FullTokens {
        window_bg: get("window_bg"),
        card_bg: get("card_bg"),
        input_bg: get("content_bg"),
        text: get("text"),
        border: get("border"),
        accent: get("accent"),
    })
}

fn scan_theme_dir(dir: &PathBuf, source: ThemeSource, prefix: &str, dark: bool) -> Vec<ThemeEntry> {
    let mut list = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            let tp = p.join("theme.toml");
            if p.is_dir() && tp.is_file() {
                if let Some(folder) = p.file_name().and_then(|s| s.to_str()) {
                    let toks = read_full_tokens(&tp, dark);
                    let bg_hex = toks.as_ref().and_then(|t| t.window_bg).unwrap_or(if dark { 0x151B24 } else { 0xEFF3F8 });
                    let accent_hex = toks.as_ref().and_then(|t| t.accent).unwrap_or(0x00B7C3);
                    list.push(ThemeEntry {
                        id: format!("{prefix}{folder}"),
                        label: pretty_theme_name(folder),
                        source,
                        bg_hex,
                        accent_hex,
                    });
                }
            }
        }
    }
    list.sort_by(|a, b| a.label.to_ascii_lowercase().cmp(&b.label.to_ascii_lowercase()));
    list
}

pub fn list_all_themes(dark: bool) -> Vec<ThemeEntry> {
    let mut out = vec![
        ThemeEntry { id: "builtin:oled".into(), label: "OLED".into(), source: ThemeSource::BuiltIn, bg_hex: 0x000000, accent_hex: 0x00B7C3 },
        ThemeEntry { id: "builtin:pitch".into(), label: "Pitch Black".into(), source: ThemeSource::BuiltIn, bg_hex: if dark { 0x050507 } else { 0xFAF8F2 }, accent_hex: if dark { 0xFACC15 } else { 0xCA8A04 } },
        ThemeEntry { id: "builtin:default".into(), label: "Default".into(), source: ThemeSource::BuiltIn, bg_hex: if dark { 0x0B0F15 } else { 0xEDF1F7 }, accent_hex: 0x00B7C3 },
        ThemeEntry { id: "builtin:midnight".into(), label: "Midnight".into(), source: ThemeSource::BuiltIn, bg_hex: if dark { 0x0B0E1D } else { 0xEEF0FA }, accent_hex: 0x7C8CFF },
        ThemeEntry { id: "builtin:amber".into(), label: "Amber".into(), source: ThemeSource::BuiltIn, bg_hex: if dark { 0x12100E } else { 0xF7F4EF }, accent_hex: 0xF59E0B },
        ThemeEntry { id: "builtin:emerald".into(), label: "Emerald".into(), source: ThemeSource::BuiltIn, bg_hex: if dark { 0x091310 } else { 0xECF6F2 }, accent_hex: 0x10B981 },
        ThemeEntry { id: "builtin:rose".into(), label: "Rose".into(), source: ThemeSource::BuiltIn, bg_hex: if dark { 0x140B10 } else { 0xFDF2F5 }, accent_hex: 0xF43F5E },
        ThemeEntry { id: "builtin:nord".into(), label: "Nord".into(), source: ThemeSource::BuiltIn, bg_hex: if dark { 0x11161F } else { 0xEEF3F8 }, accent_hex: 0x38BDF8 },
    ];
    out.extend(scan_theme_dir(&custom_themes_dir(), ThemeSource::Custom, "custom:", dark));
    out.extend(scan_theme_dir(&rustyfiles_dir().join("themes"), ThemeSource::RustyFiles, "rf:", dark));
    out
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
    let is_oled_surface = active_surface == "oled";

    let active_theme_id = if cfg.sync_rustyfiles_theme && rf_found {
        if !rf_folder.is_empty() { format!("rf:{rf_folder}") } else { "builtin:default".into() }
    } else {
        cfg.theme_pick.clone()
    };
    let is_oled_theme = active_theme_id == "builtin:oled";
    let is_oled = is_oled_surface || is_oled_theme;
    if is_oled {
        dark = true;
    }

    let mut custom_toks: Option<FullTokens> = None;
    let (tname, bg_opt, acc_opt) = if let Some(slug) = active_theme_id.strip_prefix("builtin:") {
        match slug {
            "oled" => ("OLED".into(), Some(0x000000), Some(0x00B7C3)),
            "pitch" => ("Pitch Black".into(), Some(if dark { 0x050507 } else { 0xFAF8F2 }), Some(if dark { 0xFACC15 } else { 0xCA8A04 })),
            "midnight" => ("Midnight".into(), Some(if dark { 0x0B0E1D } else { 0xEEF0FA }), Some(0x7C8CFF)),
            "amber" => ("Amber".into(), Some(if dark { 0x12100E } else { 0xF7F4EF }), Some(0xF59E0B)),
            "emerald" => ("Emerald".into(), Some(if dark { 0x091310 } else { 0xECF6F2 }), Some(0x10B981)),
            "rose" => ("Rose".into(), Some(if dark { 0x140B10 } else { 0xFDF2F5 }), Some(0xF43F5E)),
            "nord" => ("Nord".into(), Some(if dark { 0x11161F } else { 0xEEF3F8 }), Some(0x38BDF8)),
            _ => ("Default".into(), Some(if dark { 0x0B0F15 } else { 0xEDF1F7 }), Some(0x00B7C3)),
        }
    } else if let Some(folder) = active_theme_id.strip_prefix("custom:") {
        let toks = read_full_tokens(&custom_themes_dir().join(folder).join("theme.toml"), dark);
        let bg = toks.as_ref().and_then(|t| t.window_bg);
        let acc = toks.as_ref().and_then(|t| t.accent);
        custom_toks = toks;
        (pretty_theme_name(folder), bg, acc)
    } else if let Some(folder) = active_theme_id.strip_prefix("rf:") {
        let toks = read_full_tokens(&rustyfiles_dir().join("themes").join(folder).join("theme.toml"), dark);
        let bg = toks.as_ref().and_then(|t| t.window_bg);
        let acc = toks.as_ref().and_then(|t| t.accent);
        custom_toks = toks;
        (pretty_theme_name(folder), bg, acc)
    } else {
        ("OLED".into(), Some(0x000000), Some(0x00B7C3))
    };

    let acc_u = acc_opt.or(rf_acc).unwrap_or(0x00B7C3);
    let accent: Hsla = rgb(acc_u).into();
    let accent_fg: Hsla = if luminance(acc_u) > 138.0 { rgb(0x070E14).into() } else { rgb(0xFFFFFF).into() };
    let op = cfg.glass_opacity.clamp(0.55, 0.96);
    let sh = cfg.glass_sheen.clamp(0.0, 1.0);
    let font_family = if cfg.sync_rustyfiles_font && rf_found && !rf_font.is_empty() { Some(rf_font.clone()) } else { None };
    let mode_tag = if is_oled && is_liquid {
        "OLED · Liquid"
    } else if is_oled {
        "OLED"
    } else if dark {
        "Dark"
    } else {
        "Light"
    };

    if dark {
        // Pure #000000 OLED stays true black even when paired with Liquid buttons/lens pills!
        let mut base = if is_oled { 0x000000 } else { bg_opt.unwrap_or(0x0B0F15) };
        if is_liquid && !is_oled {
            base = blend_rgb(blend_rgb(base, acc_u, 0.08 * sh), 0x101824, 0.14 * sh);
        } else if active_surface == "tinted" && !is_oled {
            base = blend_rgb(base, acc_u, 0.14);
        }
        let bg_a: u8 = if is_oled_surface || active_surface == "solid" || is_oled_theme {
            0xFF
        } else {
            match active_surface.as_str() {
                "liquid" => ((0.76 + 0.21 * op) * 255.0).round().clamp(206.0, 250.0) as u8,
                "tinted" => 0xEE,
                _ => 0xF7,
            }
        };
        let card_a: u8 = if is_oled_theme && is_liquid {
            0xEB
        } else if is_liquid {
            ((0.72 + 0.22 * op) * 255.0).round().clamp(185.0, 240.0) as u8
        } else {
            0xE0
        };
        let surface_hex = custom_toks
            .as_ref()
            .and_then(|t| t.card_bg)
            .unwrap_or_else(|| if is_oled { 0x0B0C10 } else { blend_rgb(base, 0xFFFFFF, 0.06) });
        let input_hex = custom_toks
            .as_ref()
            .and_then(|t| t.input_bg)
            .unwrap_or_else(|| if is_oled { 0x07080B } else { blend_rgb(base, 0x000000, 0.25) });
        let text_hex = custom_toks.as_ref().and_then(|t| t.text).unwrap_or(0xF3F6FA);
        let border_col = custom_toks
            .as_ref()
            .and_then(|t| t.border)
            .map(|c| with_alpha(c, 0x66))
            .unwrap_or_else(|| with_alpha(0xFFFFFF, 0x1D));

        Palette {
            dark: true,
            accent,
            accent_u: acc_u,
            accent_soft: with_alpha(acc_u, 0x2C),
            accent_hover: with_alpha(acc_u, 0x42),
            accent_border: with_alpha(acc_u, 0x92),
            accent_fg,
            panel_bg: with_alpha(base, bg_a),
            pill_bg: if cfg.pure_black_island || is_oled { rgb(0x000000).into() } else { with_alpha(base, bg_a.max(0xEE)) },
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
            border: border_col,
            border_strong: with_alpha(0xFFFFFF, 0x34),
            text: rgb(text_hex).into(),
            text_dim: with_alpha(text_hex, 0xD2),
            text_muted: with_alpha(text_hex, 0x96),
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
            is_oled: is_oled_surface,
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
        let card_hex = custom_toks.as_ref().and_then(|t| t.card_bg).unwrap_or(0xFFFFFF);
        let inp_hex = custom_toks.as_ref().and_then(|t| t.input_bg).unwrap_or(0xE2E8F0);
        let txt_hex = custom_toks.as_ref().and_then(|t| t.text).unwrap_or(0x0F172A);
        let bdr = custom_toks.as_ref().and_then(|t| t.border).map(|c| with_alpha(c, 0x48)).unwrap_or_else(|| with_alpha(0x0F172A, 0x1A));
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
            input_bg: with_alpha(inp_hex, 0x88),
            surface: with_alpha(card_hex, 0xD8),
            surface_hover: with_alpha(0x0F172A, 0x10),
            surface_active: with_alpha(0x0F172A, 0x1C),
            popover_bg: with_alpha(0xFFFFFF, 0xF6),
            tab_pill_bg: with_alpha(acc_u, 0x26),
            liquid_lens_bg: with_alpha(0xFFFFFF, 0xC8),
            liquid_lens_rim: with_alpha(0xFFFFFF, 0xEC),
            liquid_lens_caustic: with_alpha(acc_u, 0x88),
            specular_rim: with_alpha(0xFFFFFF, 0xE6),
            border: bdr,
            border_strong: with_alpha(0x0F172A, 0x2E),
            text: rgb(txt_hex).into(),
            text_dim: with_alpha(txt_hex, 0xCC),
            text_muted: with_alpha(txt_hex, 0x90),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_rgb_roundtrip() {
        let orig = 0x00B7C3u32;
        let (h, s, v) = rgb_to_hsv(orig);
        let back = hsv_to_rgb(h, s, v);
        assert_eq!(back, orig);
    }

    #[test]
    fn oled_theme_pairs_pure_black_with_liquid_buttons() {
        let mut cfg = Config::default();
        cfg.sync_rustyfiles_theme = false;
        cfg.theme_pick = "builtin:oled".into();
        cfg.glass_style = "liquid".into();
        let pal = load_palette(&cfg);
        assert!(pal.dark);
        assert!(pal.is_liquid, "Liquid optical buttons must stay active with OLED theme!");
        assert!(!pal.is_oled, "OLED theme must not disable Light mode/Liquid surface permanently");
        assert_eq!(pal.panel_bg.l, 0.0, "OLED theme panel must stay pure #000000 black");
        assert_eq!(pal.panel_bg.a, 1.0);
    }
}
