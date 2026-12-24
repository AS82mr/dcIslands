use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::audio::{AudioService, AudioState};
use crate::brightness::{BrightnessService, BrightnessState};
use crate::config::{self, Config, DockMode, TopStyle};
use crate::hub::{AddonHub, ConnectedAddon};
use crate::kbd_backlight::{KbdBacklightService, KbdBacklightState};
use crate::media::{MediaCmd, MediaService, MediaSnapshot};
use crate::notifications::{NotificationWatcher, ToastItem, now_secs};
use crate::spring::{DcIslandRig, MotionPreset};
use crate::theme::{self, CustomThemeDraft, Palette, ThemeEntry, ThemeSource};
use crate::updater::{self, CheckResult, UpdateInfo};
use crate::win::platform;

actions!(dcisland, [CloseIsland, TogglePlayPause]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", CloseIsland, Some("dcIsland")),
        KeyBinding::new("space", TogglePlayPause, Some("dcIsland")),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    NowPlaying = 0,
    Notifs = 1,
    Addons = 2,
    Settings = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveSlider {
    Opacity,
    Sheen,
    MediaSeek,
    ColorHue,
    ColorSat,
    ColorVal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PillState {
    Idle,
    Music,
    Volume,
    Brightness,
    KbdBacklight,
    Notif,
    Expanded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HudKind {
    None,
    Volume,
    Brightness,
    KbdBacklight,
}

fn vec_icon(name: IconName, sz: f32, color: Hsla) -> AnyElement {
    svg().path(name.path()).size(px(sz)).flex_shrink_0().text_color(color).into_any_element()
}

fn lerp_hsla(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let k = t.clamp(0.0, 1.0);
    let mut dh = b.h - a.h;
    if dh > 0.5 { dh -= 1.0; }
    if dh < -0.5 { dh += 1.0; }
    let mut h = a.h + dh * k;
    if h < 0.0 { h += 1.0; }
    if h >= 1.0 { h -= 1.0; }
    Hsla { h, s: a.s + (b.s - a.s) * k, l: a.l + (b.l - a.l) * k, a: a.a + (b.a - a.a) * k }
}

fn rgba_u(c: u32, a: f32) -> Hsla {
    let mut h: Hsla = rgb(c).into();
    h.a = a.clamp(0.0, 1.0);
    h
}

fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.0).floor() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn fmt_clock_hhmm() -> String {
    #[cfg(windows)]
    unsafe {
        #[repr(C)]
        struct SYSTEMTIME {
            year: u16, month: u16, dow: u16, day: u16,
            hour: u16, min: u16, sec: u16, ms: u16,
        }
        unsafe extern "system" {
            fn GetLocalTime(st: *mut SYSTEMTIME);
        }
        let mut st = SYSTEMTIME { year: 0, month: 0, dow: 0, day: 0, hour: 0, min: 0, sec: 0, ms: 0 };
        GetLocalTime(&mut st);
        format!("{:02}:{:02}", st.hour, st.min)
    }
    #[cfg(not(windows))]
    {
        "12:00".to_string()
    }
}

fn fmt_rel_time(ts: u64) -> String {
    let now = now_secs();
    if ts == 0 || now <= ts { return "now".into(); }
    let d = now - ts;
    if d < 60 { "now".into() }
    else if d < 3600 { format!("{}m ago", d / 60) }
    else if d < 86400 { format!("{}h ago", d / 3600) }
    else { format!("{}d ago", d / 86400) }
}

fn render_lens_pill(p: &Palette, left: f32, slot_w: f32, motion_vel: f32) -> Div {
    let vel = motion_vel.clamp(0.0, 1.0);
    let is_liq = p.is_liquid;
    let expand_x = if is_liq { 3.0 * vel } else { 0.0 };
    let inset_y = if is_liq { (1.5 - 0.8 * vel).max(0.5) } else { 2.0 };
    let w = (slot_w - 4.0 + expand_x * 2.0).max(8.0);
    let x = left + 2.0 - expand_x;

    div()
        .absolute()
        .top(px(inset_y))
        .bottom(px(inset_y))
        .left(px(x))
        .w(px(w))
        .rounded(px(if is_liq { 8.5 } else { 8.0 }))
        .bg(if is_liq { p.liquid_lens_bg } else { p.tab_pill_bg })
        .border_1()
        .border_color(if is_liq { p.liquid_lens_rim } else { p.accent_border })
        .overflow_hidden()
        .when(is_liq, |el| {
            el.shadow_sm()
                .child(div().absolute().top(px(0.5)).left(px(7.0)).right(px(7.0)).h(px(1.2)).rounded(px(99.0)).bg(rgba(0xFFFFFFEB)))
                .child(div().absolute().bottom(px(0.5)).left(px(9.0)).right(px(9.0)).h(px(1.2)).rounded(px(99.0)).bg(p.liquid_lens_caustic))
        })
}

fn render_crystal_thumb(p: &Palette, track_w: f32, frac: f32, active: bool) -> Div {
    let tw = if active { 26.0 } else { 22.0 };
    let th = if active { 18.0 } else { 15.0 };
    let x = ((track_w - tw) * frac.clamp(0.0, 1.0)).max(0.0);
    div()
        .absolute()
        .left(px(x))
        .w(px(tw))
        .h(px(th))
        .rounded(px(99.0))
        .bg(rgba(0xFFFFFF2E))
        .border_1()
        .border_color(rgba(0xFFFFFFEE))
        .shadow_sm()
        .overflow_hidden()
        .child(div().absolute().top(px(1.0)).left(px(4.0)).right(px(4.0)).h(px(1.3)).rounded(px(99.0)).bg(rgba(0xFFFFFFF5)))
        .child(div().absolute().bottom(px(1.0)).left(px(5.0)).right(px(5.0)).h(px(1.2)).rounded(px(99.0)).bg(p.liquid_lens_caustic))
}

fn surface_to_idx(raw: &str) -> usize {
    match theme::normalize_surface(raw) {
        "obsidian" => 1,
        "tinted" => 2,
        "solid" => 3,
        "oled" => 4,
        _ => 0,
    }
}

fn dock_to_idx(d: DockMode) -> usize {
    match d {
        DockMode::Top => 0,
        DockMode::Left => 1,
        DockMode::Right => 2,
        DockMode::Float => 3,
    }
}

fn motion_to_idx(raw: &str) -> usize {
    match raw {
        "snappy" => 1,
        "reduced" => 2,
        _ => 0,
    }
}

pub struct DcIslandView {
    pub hwnd: isize,
    pub cfg: Config,
    pub expanded: bool,
    pub drag_armed: Option<(i32, i32)>,
    pub dragging: bool,
    pub snap_hint: Option<DockMode>,
    pub active_slider: Option<ActiveSlider>,
    pub scale: f32,
    pub grace_until: Instant,

    palette: Palette,
    applied_dark: bool,
    available_themes: Vec<ThemeEntry>,
    tab: Tab,
    rig: DcIslandRig,

    media_svc: Arc<MediaService>,
    audio_svc: Arc<AudioService>,
    bright_svc: Arc<BrightnessService>,
    kbd_svc: Arc<KbdBacklightService>,
    notif_svc: Arc<NotificationWatcher>,
    pub hub: Arc<AddonHub>,

    media: MediaSnapshot,
    optimistic_play_until: Instant,
    optimistic_seek_until: Instant,
    optimistic_seek_target: f64,
    optimistic_seek_anchor: Instant,
    optimistic_seek_track: String,
    media_seek_frac: Option<f32>,
    audio: AudioState,
    prev_audio: AudioState,
    vol_hud_until: Instant,
    brightness: BrightnessState,
    prev_brightness: BrightnessState,
    bright_hud_until: Instant,
    kbd: KbdBacklightState,
    prev_kbd: KbdBacklightState,
    kbd_hud_until: Instant,
    last_hud_kind: HudKind,
    active_notif: Option<ToastItem>,
    notif_until: Instant,
    notifs: Vec<ToastItem>,
    addons: Vec<ConnectedAddon>,
    clock_text: String,

    last_clip: (i32, i32, i32, i32, u8),
    clip_is_full: bool,
    pending_theme_sync: bool,
    last_pill_state: PillState,

    update_checking: bool,
    update_installing: bool,
    update_available: Option<UpdateInfo>,
    update_status_text: String,

    creating_theme: bool,
    theme_name_input: Entity<InputState>,
    theme_draft: CustomThemeDraft,
    active_color_token: usize,
    picker_h: f32,
    picker_s: f32,
    picker_v: f32,
    theme_studio_msg: String,

    focus_handle: FocusHandle,
}

impl DcIslandView {
    pub fn new(
        hwnd: isize,
        scale: f32,
        start_expanded: bool,
        media_svc: Arc<MediaService>,
        audio_svc: Arc<AudioService>,
        bright_svc: Arc<BrightnessService>,
        kbd_svc: Arc<KbdBacklightService>,
        notif_svc: Arc<NotificationWatcher>,
        hub: Arc<AddonHub>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let cfg = config::load();
        let palette = theme::load_palette(&cfg);
        let available_themes = theme::list_all_themes(palette.dark);
        Self::apply_kit_theme(palette.dark, Some(window), cx);

        let initial_audio = audio_svc.state();
        let initial_bright = bright_svc.state();
        let initial_kbd = kbd_svc.state();
        let top_is_notch = cfg.top_look() == TopStyle::Notch;
        let (init_w, init_h, init_y, init_r) = if start_expanded || cfg.pinned_open {
            (452.0, 396.0, if top_is_notch { 0.0 } else { 10.0 }, 26.0)
        } else {
            (144.0, if top_is_notch { 30.0 } else { 32.0 }, if top_is_notch { 0.0 } else { 10.0 }, 16.0)
        };

        let mut rig = DcIslandRig::new(init_w, init_h, init_y, init_r, start_expanded || cfg.pinned_open);
        if initial_audio.available {
            rig.vol_fill.set_target(if initial_audio.muted { 0.0 } else { initial_audio.volume }, rig.now(), false);
        }
        if initial_bright.available {
            rig.bright_fill.set_target(initial_bright.level as f32 / 100.0, rig.now(), false);
        }
        if initial_kbd.available {
            rig.kbd_fill.set_target(initial_kbd.level as f32 / 3.0, rig.now(), false);
        }
        rig.snap_settings(
            if top_is_notch { 1 } else { 0 },
            surface_to_idx(&cfg.glass_style),
            if palette.is_oled || cfg.theme_override != "light" { 0 } else { 1 },
            motion_to_idx(&cfg.motion_preset),
            dock_to_idx(cfg.dock()),
            cfg.glass_opacity,
            cfg.glass_sheen,
        );

        let open_now = start_expanded || cfg.pinned_open;
        let past = Instant::now() - Duration::from_secs(10);
        let init_draft = CustomThemeDraft::default();
        let (ph, ps_init, pv) = theme::rgb_to_hsv(init_draft.accent);
        let theme_name_input = cx.new(|cx| InputState::new(window, cx).placeholder("Theme name (e.g. Velvet OLED)"));
        let this = Self {
            hwnd,
            cfg,
            expanded: open_now,
            drag_armed: None,
            dragging: false,
            snap_hint: None,
            active_slider: None,
            scale: scale.max(0.5),
            grace_until: Instant::now() + if start_expanded { Duration::from_secs(2) } else { Duration::ZERO },
            applied_dark: palette.dark,
            palette,
            available_themes,
            tab: Tab::NowPlaying,
            rig,
            media_svc,
            audio_svc,
            bright_svc,
            kbd_svc,
            notif_svc,
            hub,
            media: MediaSnapshot::default(),
            optimistic_play_until: past,
            optimistic_seek_until: past,
            optimistic_seek_target: 0.0,
            optimistic_seek_anchor: past,
            optimistic_seek_track: String::new(),
            media_seek_frac: None,
            audio: initial_audio,
            prev_audio: initial_audio,
            vol_hud_until: past,
            brightness: initial_bright,
            prev_brightness: initial_bright,
            bright_hud_until: past,
            kbd: initial_kbd,
            prev_kbd: initial_kbd,
            kbd_hud_until: past,
            last_hud_kind: HudKind::None,
            active_notif: None,
            notif_until: Instant::now() - Duration::from_secs(10),
            notifs: Vec::new(),
            addons: Vec::new(),
            clock_text: fmt_clock_hhmm(),
            last_clip: (0, 0, 0, 0, 0),
            clip_is_full: open_now,
            pending_theme_sync: false,
            last_pill_state: if open_now { PillState::Expanded } else { PillState::Idle },
            update_checking: false,
            update_installing: false,
            update_available: None,
            update_status_text: format!("Up to date · v{}", updater::CURRENT_VERSION),
            creating_theme: false,
            theme_name_input,
            theme_draft: init_draft,
            active_color_token: 0,
            picker_h: ph,
            picker_s: ps_init,
            picker_v: pv,
            theme_studio_msg: String::new(),
            focus_handle: cx.focus_handle(),
        };

        if this.cfg.auto_check_updates {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                let _ = this.update(cx, |v, cx| {
                    if v.cfg.auto_check_updates {
                        v.trigger_update_check(true, cx);
                    }
                });
            })
            .detach();
        }
        this
    }

    fn apply_kit_theme(dark: bool, window: Option<&mut Window>, cx: &mut App) {
        Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, window, cx);
        let th = Theme::global_mut(cx);
        th.tokens.background = Hsla::from(rgba(0)).into();
        th.window_border = Hsla::from(rgba(0));
    }

    fn motion_preset(&self) -> MotionPreset {
        MotionPreset::from_str(&self.cfg.motion_preset)
    }

    fn reload_theme_now(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let next = theme::load_palette(&self.cfg);
        self.available_themes = theme::list_all_themes(next.dark);
        if next.dark != self.applied_dark {
            self.applied_dark = next.dark;
            if let Some(w) = window {
                Self::apply_kit_theme(next.dark, Some(w), cx);
                self.pending_theme_sync = false;
            } else {
                self.pending_theme_sync = true;
            }
        }
        self.palette = next;
        cx.notify();
    }

    fn current_pill_state(&self) -> PillState {
        if self.expanded {
            return PillState::Expanded;
        }
        let now = Instant::now();
        if self.cfg.show_notifications && self.active_notif.is_some() && now < self.notif_until {
            return PillState::Notif;
        }
        let vol_on = self.cfg.show_volume_hud && now < self.vol_hud_until;
        let bri_on = self.cfg.show_brightness_hud && now < self.bright_hud_until;
        let kbd_on = self.cfg.show_kbd_hud && now < self.kbd_hud_until;
        match self.last_hud_kind {
            HudKind::Brightness if bri_on => return PillState::Brightness,
            HudKind::KbdBacklight if kbd_on => return PillState::KbdBacklight,
            HudKind::Volume if vol_on => return PillState::Volume,
            _ => {}
        }
        if vol_on {
            return PillState::Volume;
        }
        if bri_on {
            return PillState::Brightness;
        }
        if kbd_on {
            return PillState::KbdBacklight;
        }
        if self.cfg.show_media && self.media.has_media {
            return PillState::Music;
        }
        PillState::Idle
    }

    fn select_tab(&mut self, tab: Tab, animate: bool) {
        self.tab = tab;
        let preset = if animate { self.motion_preset() } else { MotionPreset::Reduced };
        self.rig.set_tab(tab as usize, preset);
        if self.expanded {
            let (tw, th, ty, tr) = self.target_geometry(PillState::Expanded);
            self.rig.set_capsule(tw, th, ty, tr, true, self.motion_preset());
        }
    }

    pub fn interaction_locked(&self, window: &Window, cx: &App) -> bool {
        self.creating_theme || self.theme_name_input.read(cx).focus_handle(cx).is_focused(window)
    }

    fn expanded_size(&self) -> (f32, f32) {
        let is_side = matches!(self.cfg.dock(), DockMode::Left | DockMode::Right);
        let w = if is_side { 428.0 } else { 440.0 };
        let h = match self.tab {
            Tab::NowPlaying => 228.0,
            Tab::Addons => 224.0,
            Tab::Notifs => 312.0,
            Tab::Settings => if self.creating_theme { 418.0 } else { 384.0 },
        };
        (w, h)
    }

    fn target_geometry(&self, state: PillState) -> (f32, f32, f32, f32) {
        let dock = self.cfg.dock();
        let is_side = matches!(dock, DockMode::Left | DockMode::Right);
        let notch = dock == DockMode::Top && self.cfg.top_look() == TopStyle::Notch;
        let y_base = if notch { 0.0 } else { 10.0 };
        match state {
            PillState::Expanded => {
                let (w, h) = self.expanded_size();
                (w, h, if notch { 0.0 } else { 10.0 }, 24.0)
            }
            PillState::Notif => {
                if is_side { (324.0, 74.0, 0.0, 18.0) } else { (382.0, 78.0, y_base, 22.0) }
            }
            PillState::Volume | PillState::Brightness | PillState::KbdBacklight => {
                if is_side { (38.0, 154.0, 0.0, 18.0) } else { (264.0, 40.0, y_base, 20.0) }
            }
            PillState::Music => {
                if is_side { (38.0, 134.0, 0.0, 18.0) } else { (258.0, 38.0, y_base, 19.0) }
            }
            PillState::Idle => match dock {
                DockMode::Left | DockMode::Right => (28.0, 96.0, 0.0, 14.0),
                DockMode::Float => (54.0, 54.0, 0.0, 27.0),
                DockMode::Top => {
                    if notch {
                        (148.0, 30.0, 0.0, 15.0)
                    } else {
                        (144.0, 32.0, 10.0, 16.0)
                    }
                }
            },
        }
    }

    pub fn active_pill_screen_rect(&self, win_rect: (i32, i32, i32, i32)) -> (f32, f32, f32, f32) {
        let sc = self.scale.max(0.5);
        let win_w = (win_rect.2 - win_rect.0) as f32 / sc;
        let win_h = (win_rect.3 - win_rect.1) as f32 / sc;
        let st = self.current_pill_state();
        let (tw, th, ty, _) = self.target_geometry(st);
        let (left, top) = match self.cfg.dock() {
            DockMode::Left => (if self.expanded { 10.0 } else { 0.0 }, (win_h - th) * 0.5),
            DockMode::Right => (win_w - tw - if self.expanded { 10.0 } else { 0.0 }, (win_h - th) * 0.5),
            DockMode::Float => ((win_w - tw) * 0.5, (win_h - th) * 0.5),
            DockMode::Top => ((win_w - tw) * 0.5, ty),
        };
        (left, top, tw, th)
    }

    pub fn tick_services(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scale = window.scale_factor().max(0.5);
        if self.pending_theme_sync {
            self.pending_theme_sync = false;
            Self::apply_kit_theme(self.palette.dark, Some(window), cx);
        }

        let mut changed = false;

        // Clock (lightweight HH:MM check)
        let clk = fmt_clock_hhmm();
        if clk != self.clock_text {
            self.clock_text = clk;
            changed = true;
        }

        // Media snapshot (respect optimistic Play/Pause AND Seek windows so progress bar never snaps back!)
        let mut m = self.media_svc.snapshot();
        let now_i = Instant::now();
        if now_i < self.optimistic_play_until && m.has_media && m.title == self.media.title {
            m.is_playing = self.media.is_playing;
        }
        if now_i < self.optimistic_seek_until && m.has_media && m.title == self.optimistic_seek_track {
            let expected = self.optimistic_seek_target
                + if m.is_playing {
                    now_i.saturating_duration_since(self.optimistic_seek_anchor).as_secs_f64()
                } else {
                    0.0
                };
            if (m.position_secs - expected).abs() <= 2.5 {
                // SMTC caught up to the seeked position — release optimistic hold!
                self.optimistic_seek_until = now_i - Duration::from_secs(1);
            } else {
                // Stale pre-seek SMTC poll — hold our target timeline cleanly so bar never bounces!
                m.position_secs = self.optimistic_seek_target;
                m.timeline_anchor = self.optimistic_seek_anchor;
            }
        }
        if m != self.media {
            let play_target = if m.has_media && m.is_playing { 1.0 } else { 0.0 };
            self.rig.play_morph.set_target(play_target, self.rig.now(), self.motion_preset() != MotionPreset::Reduced);
            self.media = m;
            changed = true;
        }

        // Audio master volume change detection -> instant Volume HUD bloom!
        let a = self.audio_svc.state();
        if a.available {
            let vol_tgt = if a.muted { 0.0 } else { a.volume };
            if !self.prev_audio.available {
                // First real reading: snap slider silently without popping HUD on startup!
                self.rig.vol_fill.set_target(vol_tgt, self.rig.now(), false);
                changed = true;
            } else if (a.volume - self.prev_audio.volume).abs() > 0.008 || a.muted != self.prev_audio.muted {
                self.vol_hud_until = Instant::now() + Duration::from_millis(2000);
                self.last_hud_kind = HudKind::Volume;
                self.rig.vol_fill.set_target(vol_tgt, self.rig.now(), self.motion_preset() != MotionPreset::Reduced);
                changed = true;
            }
        }
        self.prev_audio = a;
        self.audio = a;

        // ASUS HID Fn display-brightness poke -> instant WMI re-sample!
        if self.kbd_svc.take_external_brightness_event() {
            self.bright_svc.poke();
        }

        // Display brightness change detection -> instant Brightness HUD!
        let b = self.brightness_svc_state();
        if b.available {
            let b_tgt = b.level as f32 / 100.0;
            if !self.prev_brightness.available {
                self.rig.bright_fill.set_target(b_tgt, self.rig.now(), false);
                changed = true;
            } else if b.level != self.prev_brightness.level {
                self.bright_hud_until = Instant::now() + Duration::from_millis(2000);
                self.last_hud_kind = HudKind::Brightness;
                self.rig.bright_fill.set_target(b_tgt, self.rig.now(), self.motion_preset() != MotionPreset::Reduced);
                changed = true;
            }
        }
        self.prev_brightness = b;
        self.brightness = b;

        // Keyboard backlight change detection -> instant Kbd Backlight HUD!
        let k = self.kbd_svc.state();
        let k_evt = self.kbd_svc.take_kbd_event();
        if k.available {
            let k_tgt = k.level as f32 / 3.0;
            if !self.prev_kbd.available {
                self.rig.kbd_fill.set_target(k_tgt, self.rig.now(), false);
                changed = true;
            } else if k_evt || k.level != self.prev_kbd.level {
                self.kbd_hud_until = Instant::now() + Duration::from_millis(1800);
                self.last_hud_kind = HudKind::KbdBacklight;
                self.rig.kbd_fill.set_target(k_tgt, self.rig.now(), self.motion_preset() != MotionPreset::Reduced);
                changed = true;
            }
        }
        self.prev_kbd = k;
        self.kbd = k;

        // Windows Toast Notifications (winsqlite3.dll) + Addon Hub Notifications
        if self.notifs.is_empty() {
            let init_h = self.notif_svc.initial_history();
            if !init_h.is_empty() {
                self.notifs = init_h;
                changed = true;
            }
        }
        let mut incoming = self.notif_svc.drain_new();
        incoming.extend(self.hub.drain_toasts());
        if !incoming.is_empty() {
            for item in incoming {
                if self.cfg.show_notifications {
                    self.active_notif = Some(item.clone());
                    self.notif_until = Instant::now() + Duration::from_millis(4800);
                }
                self.notifs.insert(0, item);
            }
            self.notifs.truncate(30);
            changed = true;
        }
        if self.active_notif.is_some() && Instant::now() >= self.notif_until {
            self.active_notif = None;
            changed = true;
        }

        // Connected Addons (HyperGit, etc.)
        let list = self.hub.list_addons();
        if list != self.addons {
            self.addons = list;
            changed = true;
        }

        // Sync target capsule geometry whenever PillState changes
        let ps = self.current_pill_state();
        if ps != self.last_pill_state {
            self.last_pill_state = ps;
            let (tw, th, ty, tr) = self.target_geometry(ps);
            self.rig.set_capsule(tw, th, ty, tr, self.expanded, self.motion_preset());
            // Immediately release any old tight pill HRGN so morphing to Notif / Volume / Music / Expanded never clips!
            self.clip_is_full = true;
            platform::clear_clip_async(self.hwnd, self.expanded);
            if !self.expanded {
                self.last_clip = (0, 0, 0, 0, 0);
            }
            changed = true;
        }

        if changed {
            cx.notify();
        }
    }

    pub fn set_expanded(&mut self, expand: bool, focus: bool, cx: &mut Context<Self>) {
        if self.expanded == expand && !focus {
            return;
        }
        self.expanded = expand;
        if expand {
            self.grace_until = Instant::now() + Duration::from_millis(420);
            self.active_notif = None;
            self.clip_is_full = true;
            platform::clear_clip_async(self.hwnd, focus);
        } else {
            self.clip_is_full = false;
            self.last_clip = (0, 0, 0, 0, 0);
        }
        let ps = self.current_pill_state();
        self.last_pill_state = ps;
        let (tw, th, ty, tr) = self.target_geometry(ps);
        self.rig.set_capsule(tw, th, ty, tr, expand, self.motion_preset());
        cx.notify();
    }

    pub fn toggle_expanded(&mut self, cx: &mut Context<Self>) {
        let next = !self.expanded;
        self.set_expanded(next, next, cx);
    }

    pub fn set_pill_reveal(&mut self, amount: f32, cx: &mut Context<Self>) {
        let tgt = amount.clamp(0.0, 1.0);
        if (self.rig.pill_reveal.target() - tgt).abs() > 0.01 {
            self.rig.pill_reveal.set_target(tgt, self.rig.now(), self.motion_preset() != MotionPreset::Reduced);
            cx.notify();
        }
    }

    pub fn sync_dock_geometry(&mut self, cx: &mut Context<Self>) {
        let (wl, wt, wr, wb) = platform::window_rect(self.hwnd);
        let win_w = (wr - wl).max(400);
        let win_h = (wb - wt).max(360);
        let wa = if self.cfg.dock() == DockMode::Float && self.cfg.float_x > -90000 {
            platform::work_area_for_point(self.cfg.float_x, self.cfg.float_y)
        } else if self.cfg.dock_mon_x > -90000 {
            platform::work_area_for_point(self.cfg.dock_mon_x, self.cfg.dock_mon_y)
        } else {
            platform::primary_work_area()
        };
        let (wx, wy) = platform::compute_dock_layout(
            self.cfg.dock(),
            self.cfg.dock_pos_frac,
            self.cfg.float_x,
            self.cfg.float_y,
            wa,
            win_w,
            win_h,
        );
        platform::move_window_async(self.hwnd, wx, wy);
        self.last_clip = (0, 0, 0, 0, 0);
        let (tw, th, ty, tr) = self.target_geometry(self.current_pill_state());
        self.rig.set_capsule(tw, th, ty, tr, self.expanded, self.motion_preset());
        cx.notify();
    }

    fn brightness_svc_state(&self) -> BrightnessState {
        self.bright_svc.state()
    }

    pub fn update_slider_from_cursor(&mut self, cx_px: i32, win_l: i32, win_r: i32, scale: f32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sl) = self.active_slider else { return };
        let sc = scale.max(0.5);
        let panel_w = self.expanded_size().0;
        let panel_l = match self.cfg.dock() {
            DockMode::Left => (win_l as f32 / sc) + 10.0,
            DockMode::Right => (win_r as f32 / sc) - 10.0 - panel_w,
            _ => ((win_l + win_r) as f32 * 0.5 / sc) - panel_w * 0.5,
        };
        let (track_l, track_w) = match sl {
            ActiveSlider::MediaSeek => (panel_l + 62.0, panel_w - 124.0),
            ActiveSlider::ColorHue | ActiveSlider::ColorSat | ActiveSlider::ColorVal => (panel_l + 32.0, panel_w - 64.0),
            _ => (panel_l + 32.0, panel_w - 64.0),
        };
        let frac = ((cx_px as f32 / sc - track_l) / track_w).clamp(0.0, 1.0);
        match sl {
            ActiveSlider::Opacity => {
                self.cfg.glass_opacity = 0.55 + frac * (0.96 - 0.55);
                self.rig.glass_opacity.set_target(self.cfg.glass_opacity, self.rig.now(), false);
                self.reload_theme_now(Some(window), cx);
            }
            ActiveSlider::Sheen => {
                self.cfg.glass_sheen = frac;
                self.rig.glass_sheen.set_target(frac, self.rig.now(), false);
                self.reload_theme_now(Some(window), cx);
            }
            ActiveSlider::MediaSeek => {
                self.media_seek_frac = Some(frac);
                cx.notify();
            }
            ActiveSlider::ColorHue => {
                self.picker_h = frac * 359.0;
                let rgb24 = theme::hsv_to_rgb(self.picker_h, self.picker_s, self.picker_v);
                self.theme_draft.set_token(self.active_color_token, rgb24);
                cx.notify();
            }
            ActiveSlider::ColorSat => {
                self.picker_s = frac;
                let rgb24 = theme::hsv_to_rgb(self.picker_h, self.picker_s, self.picker_v);
                self.theme_draft.set_token(self.active_color_token, rgb24);
                cx.notify();
            }
            ActiveSlider::ColorVal => {
                self.picker_v = frac;
                let rgb24 = theme::hsv_to_rgb(self.picker_h, self.picker_s, self.picker_v);
                self.theme_draft.set_token(self.active_color_token, rgb24);
                cx.notify();
            }
        }
    }

    pub fn finish_slider(&mut self, cx: &mut Context<Self>) {
        if let Some(sl) = self.active_slider.take() {
            match sl {
                ActiveSlider::Opacity | ActiveSlider::Sheen => {
                    config::save(&self.cfg);
                }
                ActiveSlider::MediaSeek => {
                    if let Some(f) = self.media_seek_frac.take() {
                        if self.media.duration_secs > 0.5 {
                            let target = (f as f64) * self.media.duration_secs;
                            let now_i = Instant::now();
                            self.media.position_secs = target;
                            self.media.timeline_anchor = now_i;
                            self.optimistic_seek_until = now_i + Duration::from_millis(1200);
                            self.optimistic_seek_target = target;
                            self.optimistic_seek_anchor = now_i;
                            self.optimistic_seek_track = self.media.title.clone();
                            self.media_svc.send(MediaCmd::Seek(target));
                        }
                    }
                }
                _ => {}
            }
            cx.notify();
        }
    }

    pub fn begin_drag(&mut self, cx: &mut Context<Self>) {
        self.dragging = true;
        self.expanded = false;
        self.snap_hint = None;
        self.clip_is_full = false;
        platform::clear_clip_async(self.hwnd, false);
        cx.notify();
    }

    pub fn finish_drag(&mut self, target: DockMode, frac: f32, cx_px: i32, cy_px: i32, wa: (i32, i32, i32, i32), cx: &mut Context<Self>) {
        self.dragging = false;
        self.snap_hint = None;
        self.cfg.dock_mode = target.as_str().into();
        if target == DockMode::Float {
            self.cfg.float_x = cx_px;
            self.cfg.float_y = cy_px;
        } else {
            self.cfg.dock_pos_frac = frac;
            self.cfg.dock_mon_x = (wa.0 + wa.2) / 2;
            self.cfg.dock_mon_y = (wa.1 + wa.3) / 2;
        }
        config::save(&self.cfg);
        self.rig.dock_idx.set_target(dock_to_idx(target) as f32, self.rig.now(), self.motion_preset() != MotionPreset::Reduced);
        self.sync_dock_geometry(cx);
    }

    fn trigger_update_check(&mut self, silent: bool, cx: &mut Context<Self>) {
        if self.update_checking || self.update_installing { return; }
        self.update_checking = true;
        self.update_status_text = "Checking GitHub Releases…".into();
        let beta = self.cfg.beta_updates;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { updater::check_for_updates(beta) }).await;
            let _ = this.update(cx, |v, cx| {
                v.update_checking = false;
                match res {
                    CheckResult::Available(info) => {
                        let ver = info.version.clone();
                        v.update_status_text = format!("Update available: v{ver}");
                        v.update_available = Some(info.clone());
                        if v.cfg.auto_install_updates && silent {
                            v.trigger_update_install(cx);
                        } else {
                            v.active_notif = Some(ToastItem {
                                id: format!("upd-{ver}"),
                                app: "dcIsland".into(),
                                app_id: "dcisland".into(),
                                title: format!("Update v{ver} ready"),
                                body: "Open Settings → Updates to install.".into(),
                                accent_rgb: 0x00B7C3,
                                timestamp_secs: now_secs(),
                                from_addon: true,
                            });
                            v.notif_until = Instant::now() + Duration::from_secs(5);
                        }
                    }
                    CheckResult::UpToDate { current } => {
                        v.update_available = None;
                        v.update_status_text = format!("Up to date · v{current}");
                    }
                    CheckResult::Error(_) => {
                        v.update_status_text = "Could not check for updates".into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn trigger_update_install(&mut self, cx: &mut Context<Self>) {
        if self.update_installing { return; }
        let Some(info) = self.update_available.clone() else { return };
        self.update_installing = true;
        self.update_status_text = format!("Installing v{}…", info.version);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { updater::download_and_install(&info) }).await;
            let _ = this.update(cx, |v, cx| match res {
                Ok(_) => cx.quit(),
                Err(e) => {
                    v.update_installing = false;
                    v.update_status_text = format!("Update failed: {e}");
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn hypergit_badge(&self) -> Option<(String, u32)> {
        self.addons
            .iter()
            .find(|a| a.id == "hypergit")
            .and_then(|a| a.activity.as_ref())
            .filter(|act| act.active && !act.badge.is_empty() && act.badge != "0")
            .map(|act| (act.badge.clone(), act.accent_rgb))
    }

    fn render_equalizer(&self, color: Hsla, play_t: f32, now: f64) -> Div {
        let amp = play_t.clamp(0.0, 1.0);
        div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .h(px(14.0))
            .children((0..4).map(|i| {
                let phase = now * 7.4 + (i as f64) * 1.45;
                let wave = (phase.sin() * 0.5 + 0.5) as f32;
                let h = 4.0 + amp * wave * 9.5;
                div().w(px(2.4)).h(px(h)).rounded(px(99.0)).bg(color)
            }))
    }

    fn render_art(&self, sz: f32, rad: f32, accent_u: u32) -> AnyElement {
        if let Some(ref ap) = self.media.art_path {
            if ap.is_file() {
                return img(ap.clone())
                    .w(px(sz))
                    .h(px(sz))
                    .rounded(px(rad))
                    .flex_shrink_0()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element();
            }
        }
        div()
            .w(px(sz))
            .h(px(sz))
            .flex_shrink_0()
            .rounded(px(rad))
            .bg(rgba_u(accent_u, 0.28))
            .border_1()
            .border_color(rgba_u(accent_u, 0.55))
            .flex()
            .items_center()
            .justify_center()
            .child(vec_icon(IconName::Music, sz * 0.42, rgb(accent_u).into()))
            .into_any_element()
    }

    fn chip_btn(
        &self,
        id: impl Into<SharedString>,
        icon: Option<IconName>,
        label: impl Into<SharedString>,
        accent: bool,
        danger: bool,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let p = &self.palette;
        let (bg, bdr, fg) = if danger {
            (p.danger_bg, p.danger, p.danger)
        } else if accent {
            (p.accent_soft, p.accent_border, p.accent)
        } else {
            (p.surface, p.border, p.text)
        };
        let hov = if accent { p.accent_hover } else { p.surface_hover };
        div()
            .id(ElementId::Name(id.into()))
            .px(px(9.0))
            .py(px(4.5))
            .rounded(px(9.0))
            .bg(bg)
            .border_1()
            .border_color(bdr)
            .flex()
            .items_center()
            .gap(px(5.0))
            .text_size(px(10.8))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .cursor_pointer()
            .hover(move |s| s.bg(hov))
            .on_click(on_click)
            .when_some(icon, |el, ic| el.child(vec_icon(ic, 11.5, fg)))
            .child(label.into())
    }

    fn icon_btn(
        &self,
        id: impl Into<SharedString>,
        icon: IconName,
        sz: f32,
        color: Hsla,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let hov = self.palette.surface_hover;
        div()
            .id(ElementId::Name(id.into()))
            .w(px(sz + 13.0))
            .h(px(sz + 13.0))
            .rounded(px(99.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(hov))
            .on_click(on_click)
            .child(vec_icon(icon, sz, color))
    }

    fn setting_toggle(
        &mut self,
        id: &'static str,
        label: &'static str,
        sub: Option<&'static str>,
        checked: bool,
        preset: MotionPreset,
        now: f64,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let t = self.rig.sample_toggle(id, checked, preset, now);
        let p = &self.palette;
        let hov = p.surface_hover;
        let squish = 2.6 * (std::f32::consts::PI * t).sin().max(0.0);
        let thumb_w = 14.0 + squish;
        let thumb_left = 2.0 + (16.0 - squish) * t;
        let track_bg = lerp_hsla(p.surface_active, p.accent, t);
        let track_rim = if p.is_liquid { p.liquid_lens_rim } else { lerp_hsla(p.border, p.accent_border, t) };

        div()
            .id(ElementId::Name(id.into()))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .px(px(6.0))
            .py(px(5.0))
            .rounded(px(9.0))
            .cursor_pointer()
            .hover(move |s| s.bg(hov))
            .on_click(on_click)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().text_size(px(11.3)).text_color(p.text).child(label))
                    .when_some(sub, |el, s| el.child(div().text_size(px(9.6)).text_color(p.text_muted).child(s))),
            )
            .child(
                div()
                    .relative()
                    .w(px(36.0))
                    .h(px(20.0))
                    .flex_shrink_0()
                    .rounded(px(99.0))
                    .bg(track_bg)
                    .border_1()
                    .border_color(track_rim)
                    .child(div().absolute().top(px(2.0)).left(px(thumb_left)).w(px(thumb_w)).h(px(14.0)).rounded(px(99.0)).bg(rgb(0xFFFFFF)).shadow_sm()),
            )
    }

    fn render_now_playing_tab(&self, now: f64, play_t: f32, _vol_t: f32, _bri_t: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        let m = &self.media;
        let now_inst = Instant::now();
        let med_col = if m.has_media { rgba_u(m.accent_rgb, 1.0) } else { p.accent };
        let live_pos = m.live_position_secs(now_inst);
        let prog_frac = self.media_seek_frac.unwrap_or_else(|| m.live_progress(now_inst)).clamp(0.0, 1.0);
        let disp_pos = if let Some(sf) = self.media_seek_frac {
            (sf as f64) * m.duration_secs
        } else {
            live_pos
        };
        let art_sz = if m.has_media { 48.0 + 6.0 * play_t } else { 52.0 };
        let art_op = if m.has_media { 0.80 + 0.20 * play_t } else { 1.0 };

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .justify_center()
            .px(px(12.0))
            .pb(px(12.0))
            .pt(px(2.0))
            // Minimalist iPhone/MacBook Dynamic Island Audio Card
            .child(
                div()
                    .px(px(13.0))
                    .py(px(12.0))
                    .rounded(px(18.0))
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.border)
                    .flex()
                    .flex_col()
                    .gap(px(9.0))
                    // Row 1: Album Art + Track Info + Equalizer
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(11.0))
                            .child(
                                div()
                                    .w(px(54.0))
                                    .h(px(54.0))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .opacity(art_op)
                                    .child(self.render_art(art_sz, 12.0, if m.has_media { m.accent_rgb } else { p.accent_u })),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_size(px(13.4))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.text)
                                                    .truncate()
                                                    .child(if m.has_media { m.title.clone() } else { "Nothing Playing".into() }),
                                            )
                                            .child(self.render_equalizer(med_col, play_t, now)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(p.text_dim)
                                            .truncate()
                                            .child(if m.has_media {
                                                if !m.artist.is_empty() {
                                                    format!("{} · {}", m.artist, m.app_name)
                                                } else {
                                                    m.app_name.clone()
                                                }
                                            } else {
                                                "Play music in any app".into()
                                            }),
                                    ),
                            ),
                    )
                    // Row 2: Transport Controls (above progress bar!)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(18.0))
                            .child(self.icon_btn("med-prev", IconName::SkipBack, 17.0, p.text, cx.listener(|this, _, _, _| {
                                this.media_svc.send(MediaCmd::Previous);
                            })))
                            .child(
                                div()
                                    .id("med-play")
                                    .w(px(36.0))
                                    .h(px(36.0))
                                    .rounded(px(99.0))
                                    .bg(med_col)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.opacity(0.9))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.media.has_media {
                                            let next_play = !this.media.is_playing;
                                            this.media.is_playing = next_play;
                                            this.media.position_secs = this.media.live_position_secs(Instant::now());
                                            this.media.timeline_anchor = Instant::now();
                                            this.optimistic_play_until = Instant::now() + Duration::from_millis(450);
                                            this.rig.play_morph.set_target(
                                                if next_play { 1.0 } else { 0.0 },
                                                this.rig.now(),
                                                this.motion_preset() != MotionPreset::Reduced,
                                            );
                                            cx.notify();
                                        }
                                        this.media_svc.send(MediaCmd::TogglePlayPause);
                                    }))
                                    .child(vec_icon(
                                        if m.is_playing { IconName::Pause } else { IconName::Play },
                                        16.0,
                                        rgb(0x070E14).into(),
                                    )),
                            )
                            .child(self.icon_btn("med-next", IconName::SkipForward, 17.0, p.text, cx.listener(|this, _, _, _| {
                                this.media_svc.send(MediaCmd::Next);
                            }))),
                    )
                    // Row 3: Song Timer & Interactive Seek Bar
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(div().text_size(px(9.6)).text_color(p.text_muted).w(px(30.0)).child(fmt_time(disp_pos)))
                            .child(
                                div()
                                    .id("med-seek-track")
                                    .flex_1()
                                    .h(px(14.0))
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                        if this.media.has_media && this.media.duration_secs > 0.5 {
                                            this.active_slider = Some(ActiveSlider::MediaSeek);
                                            cx.notify();
                                        }
                                    }))
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(if self.active_slider == Some(ActiveSlider::MediaSeek) { 6.0 } else { 4.2 }))
                                            .rounded(px(99.0))
                                            .bg(p.surface_active)
                                            .overflow_hidden()
                                            .child(div().h_full().w(relative(prog_frac)).rounded(px(99.0)).bg(med_col)),
                                    ),
                            )
                            .child(div().text_size(px(9.6)).text_color(p.text_muted).w(px(30.0)).text_right().child(fmt_time(m.duration_secs))),
                    ),
            )
            .into_any_element()
    }

    fn render_notifs_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        div()
            .id("notifs-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(11.4)).font_weight(FontWeight::SEMIBOLD).text_color(p.text_dim).child(format!("Notifications ({})", self.notifs.len())))
                            .when(!self.notifs.is_empty(), |el| {
                                el.child(self.chip_btn("clr-notifs", Some(IconName::X), "Clear All", false, false, cx.listener(|this, _, _, cx| {
                                    this.notifs.clear();
                                    this.active_notif = None;
                                    cx.notify();
                                })))
                            }),
                    )
                    .when(self.notifs.is_empty(), |el| {
                        el.child(
                            div()
                                .py(px(40.0))
                                .rounded(px(14.0))
                                .bg(p.surface)
                                .border_1()
                                .border_color(p.border)
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap(px(6.0))
                                .child(vec_icon(IconName::Bell, 20.0, p.text_muted))
                                .child(div().text_size(px(11.4)).text_color(p.text_dim).child("No notifications")),
                        )
                    })
                    .children(self.notifs.iter().enumerate().map(|(i, n)| {
                        let id_rm = n.id.clone();
                        let open_aid = n.app_id.clone();
                        let open_app = n.app.clone();
                        let from_addon = n.from_addon;
                        div()
                            .id(ElementId::Name(format!("nf-card-{i}").into()))
                            .p(px(10.0))
                            .rounded(px(13.0))
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.border)
                            .cursor_pointer()
                            .hover(|s| s.bg(p.surface_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if from_addon && !open_aid.is_empty() {
                                    this.hub.launch_addon_by_id(&open_aid);
                                } else {
                                    platform::activate_app_for_notification(&open_aid, &open_app);
                                }
                                this.set_expanded(false, false, cx);
                            }))
                            .flex()
                            .flex_col()
                            .gap(px(3.5))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(div().w(px(7.0)).h(px(7.0)).rounded(px(99.0)).bg(rgb(n.accent_rgb)))
                                            .child(div().text_size(px(10.0)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(n.accent_rgb)).child(n.app.clone()))
                                            .child(div().text_size(px(9.4)).text_color(p.text_muted).child(fmt_rel_time(n.timestamp_secs))),
                                    )
                                    .child(self.icon_btn(format!("rm-nf-{i}"), IconName::X, 11.0, p.text_muted, cx.listener(move |this, _, _, cx| {
                                        this.notifs.retain(|x| x.id != id_rm);
                                        cx.notify();
                                    }))),
                            )
                            .child(div().text_size(px(11.6)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).truncate().child(n.title.clone()))
                            .when(!n.body.is_empty(), |el| el.child(div().text_size(px(10.4)).text_color(p.text_dim).truncate().child(n.body.clone())))
                    })),
            )
            .into_any_element()
    }

    fn render_addons_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        div()
            .id("addons-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .when(self.addons.is_empty(), |el| {
                        el.child(div().py(px(36.0)).text_center().text_size(px(11.2)).text_color(p.text_muted).child("No addons connected"))
                    })
                    .children(self.addons.iter().enumerate().map(|(i, a)| {
                        let a_launch = a.clone();
                        let conn = a.connected;
                        div()
                            .p(px(11.0))
                            .rounded(px(14.0))
                            .bg(p.surface)
                            .border_1()
                            .border_color(if conn { rgba_u(a.accent_rgb, 0.55) } else { p.border })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(div().w(px(8.0)).h(px(8.0)).rounded(px(99.0)).bg(if conn { p.ok } else { p.text_muted }))
                                            .child(div().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(a.name.clone()))
                                            .when(!a.version.is_empty(), |r| {
                                                r.child(div().px(px(5.0)).py(px(0.5)).rounded(px(5.0)).bg(p.input_bg).text_size(px(9.0)).text_color(p.text_muted).child(a.version.clone()))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(p.text_dim)
                                            .truncate()
                                            .child(
                                                a.activity
                                                    .as_ref()
                                                    .map(|act| format!("{} · {}", act.title, act.subtitle))
                                                    .unwrap_or_else(|| if conn { "Connected live".into() } else { "Installed · ready to launch".into() }),
                                            ),
                                    ),
                            )
                            .child(self.chip_btn(format!("launch-ad-{i}"), Some(IconName::ExternalLink), "Open", true, false, cx.listener(move |this, _, _, _| {
                                this.hub.launch_addon(&a_launch);
                            })))
                    })),
            )
            .into_any_element()
    }

    fn render_settings_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let now = self.rig.now();
        let preset = self.motion_preset();
        let p = self.palette.clone();
        let is_liq = p.is_liquid;
        let seg_w = if matches!(self.cfg.dock(), DockMode::Left | DockMode::Right) { 380.0_f32 } else { 392.0_f32 };
        let autostart = platform::is_autostart_enabled();

        let top_x = self.rig.top_style_idx.sample(now);
        let top_vel = self.rig.top_style_idx.remaining_delta(now).min(1.0);
        let surf_x = self.rig.surface_idx.sample(now);
        let surf_vel = self.rig.surface_idx.remaining_delta(now).min(1.0);
        let dock_x = self.rig.dock_idx.sample(now);
        let dock_vel = self.rig.dock_idx.remaining_delta(now).min(1.0);
        let op_val = self.rig.glass_opacity.sample(now);
        let sh_val = self.rig.glass_sheen.sample(now);

        let cur_surface = theme::normalize_surface(&self.cfg.glass_style);
        let op_frac = ((op_val - 0.55) / (0.96 - 0.55)).clamp(0.0, 1.0);
        let sh_frac = sh_val.clamp(0.0, 1.0);
        let track_w = seg_w - 20.0;

        let t_pure = self.setting_toggle("set-pure-blk", "Pure black island", Some("Deep #000 pill like iPhone/MacBook"), self.cfg.pure_black_island, preset, now, cx.listener(|this, _, window, cx| {
            this.cfg.pure_black_island = !this.cfg.pure_black_island;
            config::save(&this.cfg);
            this.reload_theme_now(Some(window), cx);
        }));
        let t_rf_theme = self.setting_toggle("set-rf-theme", "Sync with RustyFiles", Some("Mirror mode, theme pack & accent (restores on off)"), self.cfg.sync_rustyfiles_theme, preset, now, cx.listener(|this, _, window, cx| {
            if !this.cfg.sync_rustyfiles_theme {
                this.cfg.pre_sync_theme_pick = this.cfg.theme_pick.clone();
                this.cfg.pre_sync_theme_override = this.cfg.theme_override.clone();
                this.cfg.sync_rustyfiles_theme = true;
            } else {
                this.cfg.sync_rustyfiles_theme = false;
                if !this.cfg.pre_sync_theme_pick.is_empty() { this.cfg.theme_pick = this.cfg.pre_sync_theme_pick.clone(); }
                if !this.cfg.pre_sync_theme_override.is_empty() { this.cfg.theme_override = this.cfg.pre_sync_theme_override.clone(); }
            }
            config::save(&this.cfg);
            this.reload_theme_now(Some(window), cx);
        }));
        let t_rf_font = self.setting_toggle("set-rf-font", "Match RustyFiles UI font", None, self.cfg.sync_rustyfiles_font, preset, now, cx.listener(|this, _, window, cx| {
            this.cfg.sync_rustyfiles_font = !this.cfg.sync_rustyfiles_font;
            config::save(&this.cfg);
            this.reload_theme_now(Some(window), cx);
        }));
        let t_media = self.setting_toggle("set-media", "Show active music pill", Some("Album art + animated equalizer"), self.cfg.show_media, preset, now, cx.listener(|this, _, _, cx| {
            this.cfg.show_media = !this.cfg.show_media;
            config::save(&this.cfg);
            cx.notify();
        }));
        let t_vol = self.setting_toggle("set-vol", "Show system volume HUD", Some("Live pill when volume or mute changes"), self.cfg.show_volume_hud, preset, now, cx.listener(|this, _, _, cx| {
            this.cfg.show_volume_hud = !this.cfg.show_volume_hud;
            config::save(&this.cfg);
            cx.notify();
        }));
        let t_bri = self.setting_toggle("set-bri", "Show display brightness HUD", Some("Live pill when screen brightness changes"), self.cfg.show_brightness_hud, preset, now, cx.listener(|this, _, _, cx| {
            this.cfg.show_brightness_hud = !this.cfg.show_brightness_hud;
            config::save(&this.cfg);
            cx.notify();
        }));
        let t_kbd = self.setting_toggle("set-kbd", "Show keyboard backlight HUD", Some("Live pill when keyboard light steps"), self.cfg.show_kbd_hud, preset, now, cx.listener(|this, _, _, cx| {
            this.cfg.show_kbd_hud = !this.cfg.show_kbd_hud;
            config::save(&this.cfg);
            cx.notify();
        }));
        let t_hover = self.setting_toggle("set-hover", "Expand on hover", Some("Open automatically on hover (off = click required)"), self.cfg.expand_on_hover, preset, now, cx.listener(|this, _, _, cx| {
            this.cfg.expand_on_hover = !this.cfg.expand_on_hover;
            config::save(&this.cfg);
            cx.notify();
        }));
        let t_notif = self.setting_toggle("set-notif", "Show Windows & addon notifications", None, self.cfg.show_notifications, preset, now, cx.listener(|this, _, _, cx| {
            this.cfg.show_notifications = !this.cfg.show_notifications;
            config::save(&this.cfg);
            cx.notify();
        }));
        let t_hide = self.setting_toggle("set-autohide", "Auto-hide when idle", Some("Tuck pill until cursor touches edge"), self.cfg.auto_hide_idle, preset, now, cx.listener(|this, _, _, cx| {
            this.cfg.auto_hide_idle = !this.cfg.auto_hide_idle;
            config::save(&this.cfg);
            this.last_clip = (0, 0, 0, 0, 0);
            cx.notify();
        }));
        let hide_sub_t = self.rig.sample_toggle("set-hide-sub", self.cfg.auto_hide_idle, preset, now);
        let t_hide_invis = self.setting_toggle("set-autohide-invis", "Hide completely (no edge line)", Some("Zero pixels until hovered or Ctrl+Alt+I"), self.cfg.auto_hide_invisible, preset, now, cx.listener(|this, _, _, cx| {
            this.cfg.auto_hide_invisible = !this.cfg.auto_hide_invisible;
            config::save(&this.cfg);
            this.last_clip = (0, 0, 0, 0, 0);
            cx.notify();
        }));
        let t_auto = self.setting_toggle("set-auto", "Launch at Windows sign-in", None, autostart, preset, now, cx.listener(move |_, _, _, cx| {
            platform::set_autostart(!autostart);
            cx.notify();
        }));
        let t_upd_check = self.setting_toggle("set-upd-chk", "Check for updates automatically", None, self.cfg.auto_check_updates, preset, now, cx.listener(|this, _, _, cx| {
            this.cfg.auto_check_updates = !this.cfg.auto_check_updates;
            config::save(&this.cfg);
            cx.notify();
        }));
        let t_upd_auto = self.setting_toggle("set-upd-auto", "Auto-install updates", Some("Verify SHA-256 & keep settings"), self.cfg.auto_install_updates, preset, now, cx.listener(|this, _, _, cx| {
            this.cfg.auto_install_updates = !this.cfg.auto_install_updates;
            config::save(&this.cfg);
            cx.notify();
        }));
        let t_upd_beta = self.setting_toggle("set-upd-beta", "Include beta releases", None, self.cfg.beta_updates, preset, now, cx.listener(|this, _, _, cx| {
            this.cfg.beta_updates = !this.cfg.beta_updates;
            config::save(&this.cfg);
            if this.cfg.auto_check_updates { this.trigger_update_check(false, cx); }
            cx.notify();
        }));

        let top_slot_w = (seg_w - 2.0) / 2.0;
        let surf_slot_w = (seg_w - 2.0) / 5.0;
        let dock_slot_w = (seg_w - 2.0) / 4.0;
        let builtins: Vec<ThemeEntry> = self.available_themes.iter().filter(|t| t.source == ThemeSource::BuiltIn).cloned().collect();
        let customs: Vec<ThemeEntry> = self.available_themes.iter().filter(|t| t.source == ThemeSource::Custom).cloned().collect();
        let rf_packs: Vec<ThemeEntry> = self.available_themes.iter().filter(|t| t.source == ThemeSource::RustyFiles).cloned().collect();
        let draft = self.theme_draft;
        let tok_idx = self.active_color_token;
        let cur_rgb = draft.token(tok_idx);
        let ph = self.picker_h;
        let ps_val = self.picker_s;
        let pv = self.picker_v;
        let studio_open = self.creating_theme;
        let studio_msg = self.theme_studio_msg.clone();
        let bar_w = seg_w - 22.0;
        let hue_segs = 18usize;
        let sv_segs = 12usize;

        div()
            .id("dc-settings-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(9.0))
                    // ---- TOP EDGE STYLE (Island vs Notch!) ----
                    .child(
                        div()
                            .p(px(11.0))
                            .rounded(px(14.0))
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.border)
                            .flex()
                            .flex_col()
                            .gap(px(7.0))
                            .child(div().text_size(px(10.0)).font_weight(FontWeight::MEDIUM).text_color(p.text_muted).child("TOP EDGE STYLE"))
                            .child(
                                div()
                                    .relative()
                                    .w(px(seg_w))
                                    .h(px(30.0))
                                    .rounded(px(10.0))
                                    .bg(p.input_bg)
                                    .border_1()
                                    .border_color(p.border)
                                    .flex()
                                    .items_center()
                                    .child(render_lens_pill(&p, top_x.clamp(0.0, 1.0) * top_slot_w, top_slot_w, top_vel))
                                    .children([(0usize, TopStyle::Island, "Dynamic Island"), (1usize, TopStyle::Notch, "MacBook Notch")].into_iter().map(|(ix, st, lbl)| {
                                        let active = self.cfg.top_look() == st;
                                        div()
                                            .id(ElementId::Name(format!("topstyle-{lbl}").into()))
                                            .w(px(top_slot_w))
                                            .h_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(10.8))
                                            .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                            .text_color(if active { if is_liq { p.text } else { p.accent } } else { p.text_dim })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.cfg.top_style = st.as_str().into();
                                                config::save(&this.cfg);
                                                this.rig.top_style_idx.set_target(ix as f32, this.rig.now(), this.motion_preset() != MotionPreset::Reduced);
                                                let (tw, th, ty, tr) = this.target_geometry(this.current_pill_state());
                                                this.rig.set_capsule(tw, th, ty, tr, this.expanded, this.motion_preset());
                                                this.last_clip = (0, 0, 0, 0, 0);
                                                cx.notify();
                                            }))
                                            .child(lbl)
                                    })),
                            )
                            .child(div().text_size(px(9.6)).text_color(p.text_muted).child("Switch between floating iPhone-style pill and flush MacBook cutout."))
                            .child(t_pure),
                    )
                    // ---- APPEARANCE & SURFACE ----
                    .child(
                        div()
                            .p(px(11.0))
                            .rounded(px(14.0))
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.border)
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(div().text_size(px(10.0)).font_weight(FontWeight::MEDIUM).text_color(p.text_muted).child("SURFACE STYLE"))
                            .child(
                                div()
                                    .relative()
                                    .w(px(seg_w))
                                    .h(px(30.0))
                                    .rounded(px(10.0))
                                    .bg(p.input_bg)
                                    .border_1()
                                    .border_color(p.border)
                                    .flex()
                                    .items_center()
                                    .child(render_lens_pill(&p, surf_x.clamp(0.0, 4.0) * surf_slot_w, surf_slot_w, surf_vel))
                                    .children([(0usize, "liquid", "Liquid"), (1usize, "obsidian", "Obsidian"), (2usize, "tinted", "Tint"), (3usize, "solid", "Solid"), (4usize, "oled", "OLED")].into_iter().map(|(ix, val, lbl)| {
                                        let active = cur_surface == val;
                                        div()
                                            .id(ElementId::Name(format!("dc-surf-{val}").into()))
                                            .w(px(surf_slot_w))
                                            .h_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(10.2))
                                            .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                            .text_color(if active { if is_liq { p.text } else { p.accent } } else { p.text_dim })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.cfg.glass_style = val.into();
                                                config::save(&this.cfg);
                                                this.rig.surface_idx.set_target(ix as f32, this.rig.now(), this.motion_preset() != MotionPreset::Reduced);
                                                this.reload_theme_now(Some(window), cx);
                                            }))
                                            .child(lbl)
                                    })),
                            )
                            .when(is_liq, |el| {
                                el.child(
                                    div()
                                        .p(px(9.0))
                                        .rounded(px(10.0))
                                        .bg(p.input_bg)
                                        .border_1()
                                        .border_color(p.border)
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(3.0))
                                                .child(div().flex().justify_between().text_size(px(9.8)).child(div().text_color(p.text_dim).child("Glass Opacity")).child(div().text_color(p.accent).child(format!("{}%", (op_val * 100.0).round()))))
                                                .child(
                                                    div()
                                                        .id("dc-sl-op")
                                                        .h(px(18.0))
                                                        .flex()
                                                        .items_center()
                                                        .relative()
                                                        .cursor_pointer()
                                                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { this.active_slider = Some(ActiveSlider::Opacity); cx.notify(); }))
                                                        .child(div().w_full().h(px(4.5)).rounded(px(99.0)).bg(p.surface_active).overflow_hidden().child(div().h_full().w(relative(op_frac)).rounded(px(99.0)).bg(p.accent)))
                                                        .child(render_crystal_thumb(&p, track_w, op_frac, self.active_slider == Some(ActiveSlider::Opacity))),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(3.0))
                                                .child(div().flex().justify_between().text_size(px(9.8)).child(div().text_color(p.text_dim).child("Refraction Sheen")).child(div().text_color(p.accent).child(format!("{}%", (sh_val * 100.0).round()))))
                                                .child(
                                                    div()
                                                        .id("dc-sl-sh")
                                                        .h(px(18.0))
                                                        .flex()
                                                        .items_center()
                                                        .relative()
                                                        .cursor_pointer()
                                                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { this.active_slider = Some(ActiveSlider::Sheen); cx.notify(); }))
                                                        .child(div().w_full().h(px(4.5)).rounded(px(99.0)).bg(p.surface_active).overflow_hidden().child(div().h_full().w(relative(sh_frac)).rounded(px(99.0)).bg(p.accent)))
                                                        .child(render_crystal_thumb(&p, track_w, sh_frac, self.active_slider == Some(ActiveSlider::Sheen))),
                                                ),
                                        ),
                                )
                            })
                            .child(t_rf_theme)
                            .when(p.rf_found, |el| el.child(t_rf_font))
                            .when(!self.cfg.sync_rustyfiles_theme, |el| {
                                el.child(
                                    div()
                                        .pt(px(5.0))
                                        .mt(px(3.0))
                                        .border_t_1()
                                        .border_color(p.border)
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(div().text_size(px(9.6)).font_weight(FontWeight::MEDIUM).text_color(p.text_muted).child("THEMES"))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(5.0))
                                                .child(self.chip_btn("dc-th-new", Some(IconName::Plus), if studio_open { "Close" } else { "New" }, true, false, cx.listener(|this, _, _, cx| {
                                                    this.creating_theme = !this.creating_theme;
                                                    this.theme_studio_msg.clear();
                                                    if this.expanded {
                                                        let (tw, th, ty, tr) = this.target_geometry(PillState::Expanded);
                                                        this.rig.set_capsule(tw, th, ty, tr, true, this.motion_preset());
                                                    }
                                                    cx.notify();
                                                })))
                                                .child(self.chip_btn("dc-th-dir", Some(IconName::Folder), "Folder", false, false, cx.listener(|_, _, _, _| {
                                                    let dir = theme::custom_themes_dir();
                                                    let _ = std::fs::create_dir_all(&dir);
                                                    platform::open_folder(&dir.to_string_lossy());
                                                }))),
                                        ),
                                )
                                // Built-in themes (starts with OLED so OLED + Liquid buttons work right out of the box!)
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(5.0))
                                        .children(builtins.into_iter().enumerate().map(|(i, th)| {
                                            let active = p.active_theme_id == th.id;
                                            let tid = th.id.clone();
                                            div()
                                                .id(ElementId::Name(format!("dc-th-b-{i}").into()))
                                                .px(px(7.5))
                                                .py(px(3.5))
                                                .rounded(px(8.0))
                                                .bg(if active { p.accent_soft } else { p.input_bg })
                                                .border_1()
                                                .border_color(if active { p.accent } else { p.border })
                                                .flex()
                                                .items_center()
                                                .gap(px(5.0))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.cfg.theme_pick = tid.clone();
                                                    this.cfg.pre_sync_theme_pick = tid.clone();
                                                    config::save(&this.cfg);
                                                    this.reload_theme_now(Some(window), cx);
                                                }))
                                                .child(div().w(px(10.0)).h(px(10.0)).rounded(px(99.0)).bg(rgb(th.bg_hex)).border_1().border_color(p.border_strong).flex().items_center().justify_center().child(div().w(px(4.5)).h(px(4.5)).rounded(px(99.0)).bg(rgb(th.accent_hex))))
                                                .child(div().text_size(px(9.8)).text_color(if active { p.accent } else { p.text }).child(th.label))
                                        })),
                                )
                                // Custom themes saved by the user
                                .when(!customs.is_empty(), |el2| {
                                    el2.child(div().pt(px(4.0)).text_size(px(9.2)).font_weight(FontWeight::MEDIUM).text_color(p.text_muted).child("CUSTOM THEMES"))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(px(5.0))
                                                .children(customs.into_iter().enumerate().map(|(i, th)| {
                                                    let active = p.active_theme_id == th.id;
                                                    let tid = th.id.clone();
                                                    let tid_del = th.id.clone();
                                                    div()
                                                        .id(ElementId::Name(format!("dc-th-c-{i}").into()))
                                                        .pl(px(7.5))
                                                        .pr(px(4.0))
                                                        .py(px(3.0))
                                                        .rounded(px(8.0))
                                                        .bg(if active { p.accent_soft } else { p.input_bg })
                                                        .border_1()
                                                        .border_color(if active { p.accent } else { p.border })
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(5.0))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            this.cfg.theme_pick = tid.clone();
                                                            this.cfg.pre_sync_theme_pick = tid.clone();
                                                            config::save(&this.cfg);
                                                            this.reload_theme_now(Some(window), cx);
                                                        }))
                                                        .child(div().w(px(10.0)).h(px(10.0)).rounded(px(99.0)).bg(rgb(th.bg_hex)).border_1().border_color(p.border_strong).flex().items_center().justify_center().child(div().w(px(4.5)).h(px(4.5)).rounded(px(99.0)).bg(rgb(th.accent_hex))))
                                                        .child(div().text_size(px(9.8)).text_color(if active { p.accent } else { p.text }).child(th.label))
                                                        .child(
                                                            div()
                                                                .id(ElementId::Name(format!("dc-th-del-{i}").into()))
                                                                .w(px(16.0))
                                                                .h(px(16.0))
                                                                .rounded(px(5.0))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .hover(|s| s.bg(p.danger_bg))
                                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                                    cx.stop_propagation();
                                                                    let _ = theme::delete_custom_theme(&tid_del);
                                                                    if this.cfg.theme_pick == tid_del {
                                                                        this.cfg.theme_pick = "builtin:oled".into();
                                                                        config::save(&this.cfg);
                                                                    }
                                                                    this.reload_theme_now(Some(window), cx);
                                                                }))
                                                                .child(vec_icon(IconName::X, 9.5, p.text_muted)),
                                                        )
                                                })),
                                        )
                                })
                                // RustyFiles packs (when installed)
                                .when(!rf_packs.is_empty(), |el2| {
                                    el2.child(div().pt(px(4.0)).text_size(px(9.2)).font_weight(FontWeight::MEDIUM).text_color(p.text_muted).child("RUSTYFILES PACKS"))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(px(5.0))
                                                .children(rf_packs.into_iter().take(6).enumerate().map(|(i, th)| {
                                                    let active = p.active_theme_id == th.id;
                                                    let tid = th.id.clone();
                                                    div()
                                                        .id(ElementId::Name(format!("dc-th-r-{i}").into()))
                                                        .px(px(7.5))
                                                        .py(px(3.5))
                                                        .rounded(px(8.0))
                                                        .bg(if active { p.accent_soft } else { p.input_bg })
                                                        .border_1()
                                                        .border_color(if active { p.accent } else { p.border })
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(5.0))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            this.cfg.theme_pick = tid.clone();
                                                            this.cfg.pre_sync_theme_pick = tid.clone();
                                                            config::save(&this.cfg);
                                                            this.reload_theme_now(Some(window), cx);
                                                        }))
                                                        .child(div().w(px(10.0)).h(px(10.0)).rounded(px(99.0)).bg(rgb(th.bg_hex)).border_1().border_color(p.border_strong).flex().items_center().justify_center().child(div().w(px(4.5)).h(px(4.5)).rounded(px(99.0)).bg(rgb(th.accent_hex))))
                                                        .child(div().text_size(px(9.8)).text_color(if active { p.accent } else { p.text }).child(th.label))
                                                })),
                                        )
                                })
                                // Inline 6-Token HSV Custom Theme Studio (mirrors HyperGit!)
                                .when(studio_open, |el2| {
                                    let tok_labels = [(0usize, "Accent"), (1, "Window"), (2, "Card"), (3, "Input"), (4, "Text"), (5, "Border")];
                                    el2.child(
                                        div()
                                            .mt(px(6.0))
                                            .p(px(10.0))
                                            .rounded(px(12.0))
                                            .bg(p.input_bg)
                                            .border_1()
                                            .border_color(p.accent_border)
                                            .flex()
                                            .flex_col()
                                            .gap(px(7.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.0))
                                                            .child(vec_icon(IconName::Paintbrush, 12.5, p.accent))
                                                            .child(div().text_size(px(11.0)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child("Custom Theme Studio")),
                                                    )
                                                    .child(self.chip_btn("dc-th-harm", Some(IconName::WandSparkles), "Harmonize", false, false, cx.listener(|this, _, _, cx| {
                                                        this.theme_draft = CustomThemeDraft::harmonize(this.theme_draft.accent, this.theme_draft.window_bg);
                                                        let (h, s, v) = theme::rgb_to_hsv(this.theme_draft.token(this.active_color_token));
                                                        this.picker_h = h;
                                                        this.picker_s = s;
                                                        this.picker_v = v;
                                                        cx.notify();
                                                    }))),
                                            )
                                            .child(div().rounded(px(8.0)).border_1().border_color(p.border).bg(p.surface).child(Input::new(&self.theme_name_input).appearance(false)))
                                            // 6 Token chips
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap(px(4.0))
                                                    .children(tok_labels.into_iter().map(|(ti, lbl)| {
                                                        let active = tok_idx == ti;
                                                        let col = draft.token(ti);
                                                        div()
                                                            .id(ElementId::Name(format!("dc-tk-{ti}").into()))
                                                            .px(px(6.5))
                                                            .py(px(3.0))
                                                            .rounded(px(7.0))
                                                            .bg(if active { p.accent_soft } else { p.surface })
                                                            .border_1()
                                                            .border_color(if active { p.accent } else { p.border })
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(4.5))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.active_color_token = ti;
                                                                let (h, s, v) = theme::rgb_to_hsv(this.theme_draft.token(ti));
                                                                this.picker_h = h;
                                                                this.picker_s = s;
                                                                this.picker_v = v;
                                                                cx.notify();
                                                            }))
                                                            .child(div().w(px(9.5)).h(px(9.5)).rounded(px(99.0)).bg(rgb(col)).border_1().border_color(p.border_strong))
                                                            .child(div().text_size(px(9.6)).font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM }).text_color(if active { p.text } else { p.text_dim }).child(lbl))
                                                    })),
                                            )
                                            // Visual HSV Picker
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(5.0))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .text_size(px(9.4))
                                                            .child(div().text_color(p.text_muted).child("COLOR PICKER"))
                                                            .child(
                                                                div()
                                                                    .px(px(6.0))
                                                                    .py(px(1.0))
                                                                    .rounded(px(5.0))
                                                                    .bg(p.surface)
                                                                    .border_1()
                                                                    .border_color(p.border)
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(4.5))
                                                                    .child(div().w(px(8.5)).h(px(8.5)).rounded(px(99.0)).bg(rgb(cur_rgb)))
                                                                    .child(div().font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(format!("#{cur_rgb:06X}"))),
                                                            ),
                                                    )
                                                    // Hue bar
                                                    .child(
                                                        div()
                                                            .id("dc-hsv-h")
                                                            .relative()
                                                            .w(px(bar_w))
                                                            .h(px(16.0))
                                                            .flex()
                                                            .items_center()
                                                            .cursor_pointer()
                                                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                                                                this.active_slider = Some(ActiveSlider::ColorHue);
                                                                let (cx_px, _) = platform::cursor_pos();
                                                                let (l, _, r, _) = platform::window_rect(this.hwnd);
                                                                this.update_slider_from_cursor(cx_px, l, r, this.scale, window, cx);
                                                            }))
                                                            .child(div().w_full().h(px(9.0)).rounded(px(99.0)).overflow_hidden().flex().children((0..hue_segs).map(|hi| {
                                                                div().flex_1().h_full().bg(rgb(theme::hsv_to_rgb(hi as f32 * (360.0 / hue_segs as f32), 0.92, 0.98)))
                                                            })))
                                                            .child(render_crystal_thumb(&p, bar_w, (ph / 359.0).clamp(0.0, 1.0), self.active_slider == Some(ActiveSlider::ColorHue))),
                                                    )
                                                    // Saturation bar
                                                    .child(
                                                        div()
                                                            .id("dc-hsv-s")
                                                            .relative()
                                                            .w(px(bar_w))
                                                            .h(px(16.0))
                                                            .flex()
                                                            .items_center()
                                                            .cursor_pointer()
                                                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                                                                this.active_slider = Some(ActiveSlider::ColorSat);
                                                                let (cx_px, _) = platform::cursor_pos();
                                                                let (l, _, r, _) = platform::window_rect(this.hwnd);
                                                                this.update_slider_from_cursor(cx_px, l, r, this.scale, window, cx);
                                                            }))
                                                            .child(div().w_full().h(px(9.0)).rounded(px(99.0)).overflow_hidden().flex().children((0..sv_segs).map(|si| {
                                                                div().flex_1().h_full().bg(rgb(theme::hsv_to_rgb(ph, si as f32 / (sv_segs - 1) as f32, pv.max(0.2))))
                                                            })))
                                                            .child(render_crystal_thumb(&p, bar_w, ps_val.clamp(0.0, 1.0), self.active_slider == Some(ActiveSlider::ColorSat))),
                                                    )
                                                    // Value / Brightness bar
                                                    .child(
                                                        div()
                                                            .id("dc-hsv-v")
                                                            .relative()
                                                            .w(px(bar_w))
                                                            .h(px(16.0))
                                                            .flex()
                                                            .items_center()
                                                            .cursor_pointer()
                                                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                                                                this.active_slider = Some(ActiveSlider::ColorVal);
                                                                let (cx_px, _) = platform::cursor_pos();
                                                                let (l, _, r, _) = platform::window_rect(this.hwnd);
                                                                this.update_slider_from_cursor(cx_px, l, r, this.scale, window, cx);
                                                            }))
                                                            .child(div().w_full().h(px(9.0)).rounded(px(99.0)).overflow_hidden().flex().children((0..sv_segs).map(|vi| {
                                                                div().flex_1().h_full().bg(rgb(theme::hsv_to_rgb(ph, ps_val, vi as f32 / (sv_segs - 1) as f32)))
                                                            })))
                                                            .child(render_crystal_thumb(&p, bar_w, pv.clamp(0.0, 1.0), self.active_slider == Some(ActiveSlider::ColorVal))),
                                                    ),
                                            )
                                            // Live Preview Strip
                                            .child(
                                                div()
                                                    .p(px(8.0))
                                                    .rounded(px(10.0))
                                                    .bg(rgb(draft.window_bg))
                                                    .border_1()
                                                    .border_color(rgb(draft.border))
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .px(px(8.0))
                                                            .py(px(4.0))
                                                            .rounded(px(7.0))
                                                            .bg(rgb(draft.card_bg))
                                                            .border_1()
                                                            .border_color(rgb(draft.border))
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.0))
                                                            .child(div().w(px(7.0)).h(px(7.0)).rounded(px(99.0)).bg(rgb(draft.accent)))
                                                            .child(div().text_size(px(9.8)).text_color(rgb(draft.text)).child("Live Preview")),
                                                    )
                                                    .child(div().px(px(7.0)).py(px(2.5)).rounded(px(6.0)).bg(rgb(draft.accent)).text_size(px(9.2)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0x070E14)).child("Button")),
                                            )
                                            .when(!studio_msg.is_empty(), |m| {
                                                m.child(div().text_size(px(9.4)).text_color(p.danger).child(studio_msg))
                                            })
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_end()
                                                    .gap(px(6.0))
                                                    .child(self.chip_btn("dc-th-cancel", None, "Cancel", false, false, cx.listener(|this, _, _, cx| {
                                                        this.creating_theme = false;
                                                        this.theme_studio_msg.clear();
                                                        cx.notify();
                                                    })))
                                                    .child(self.chip_btn("dc-th-save", Some(IconName::Check), "Save & Apply", true, false, cx.listener(|this, _, window, cx| {
                                                        let name = this.theme_name_input.read(cx).value().to_string();
                                                        match theme::save_custom_theme_full(&name, &this.theme_draft) {
                                                            Ok(new_id) => {
                                                                this.cfg.theme_pick = new_id.clone();
                                                                this.cfg.pre_sync_theme_pick = new_id;
                                                                this.cfg.sync_rustyfiles_theme = false;
                                                                config::save(&this.cfg);
                                                                this.creating_theme = false;
                                                                this.theme_studio_msg.clear();
                                                                this.reload_theme_now(Some(window), cx);
                                                            }
                                                            Err(e) => {
                                                                this.theme_studio_msg = e;
                                                                cx.notify();
                                                            }
                                                        }
                                                    }))),
                                            ),
                                    )
                                })
                            }),
                    )
                    // ---- FEATURES & BEHAVIOR ----
                    .child(
                        div()
                            .p(px(11.0))
                            .rounded(px(14.0))
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.border)
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(div().text_size(px(10.0)).font_weight(FontWeight::MEDIUM).text_color(p.text_muted).mb(px(3.0)).child("FEATURES & BEHAVIOR"))
                            .child(t_hover)
                            .child(t_media)
                            .child(t_vol)
                            .child(t_bri)
                            .child(t_kbd)
                            .child(t_notif)
                            .child(t_hide)
                            .when(hide_sub_t > 0.02, |el| {
                                el.child(
                                    div()
                                        .h(px(44.0 * hide_sub_t))
                                        .overflow_hidden()
                                        .opacity(hide_sub_t)
                                        .pl(px(12.0))
                                        .ml(px(6.0))
                                        .border_l_2()
                                        .border_color(p.accent_border)
                                        .flex()
                                        .items_center()
                                        .child(div().flex_1().child(t_hide_invis)),
                                )
                            })
                            .child(t_auto)
                            .child(
                                div()
                                    .pt(px(6.0))
                                    .mt(px(4.0))
                                    .border_t_1()
                                    .border_color(p.border)
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(div().text_size(px(9.8)).font_weight(FontWeight::MEDIUM).text_color(p.text_muted).child("ISLAND POSITION"))
                                    .child(
                                        div()
                                            .relative()
                                            .w(px(seg_w))
                                            .h(px(28.0))
                                            .rounded(px(9.0))
                                            .bg(p.input_bg)
                                            .border_1()
                                            .border_color(p.border)
                                            .flex()
                                            .items_center()
                                            .child(render_lens_pill(&p, dock_x.clamp(0.0, 3.0) * dock_slot_w, dock_slot_w, dock_vel))
                                            .children([(DockMode::Top, "Top"), (DockMode::Left, "Left"), (DockMode::Right, "Right"), (DockMode::Float, "Float")].into_iter().map(|(m, lbl)| {
                                                let active = self.cfg.dock() == m;
                                                div()
                                                    .id(ElementId::Name(format!("dc-dock-{lbl}").into()))
                                                    .w(px(dock_slot_w))
                                                    .h_full()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(10.3))
                                                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                                    .text_color(if active { if is_liq { p.text } else { p.accent } } else { p.text_dim })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.cfg.dock_mode = m.as_str().into();
                                                        this.cfg.dock_pos_frac = 0.5;
                                                        config::save(&this.cfg);
                                                        this.rig.dock_idx.set_target(dock_to_idx(m) as f32, this.rig.now(), this.motion_preset() != MotionPreset::Reduced);
                                                        this.sync_dock_geometry(cx);
                                                    }))
                                                    .child(lbl)
                                            })),
                                    ),
                            ),
                    )
                    // ---- UPDATES & FOOTER ----
                    .child(
                        div()
                            .p(px(11.0))
                            .rounded(px(14.0))
                            .bg(p.surface)
                            .border_1()
                            .border_color(if self.update_available.is_some() { p.accent_border } else { p.border })
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(div().text_size(px(11.6)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child("Updates"))
                                            .child(div().px(px(5.0)).py(px(0.5)).rounded(px(5.0)).bg(p.accent_soft).text_color(p.accent).text_size(px(9.2)).font_weight(FontWeight::BOLD).child(format!("v{}", updater::CURRENT_VERSION))),
                                    )
                                    .child(self.chip_btn("dc-chk-upd", Some(IconName::RefreshCw), if self.update_checking { "Checking…" } else { "Check Now" }, true, false, cx.listener(|this, _, _, cx| {
                                        this.trigger_update_check(false, cx);
                                    }))),
                            )
                            .child(div().text_size(px(9.8)).text_color(p.text_muted).child(self.update_status_text.clone()))
                            .when_some(self.update_available.clone(), |el, info| {
                                el.child(self.chip_btn("dc-inst-upd", Some(IconName::ArrowDown), format!("Install v{} & Restart", info.version), true, false, cx.listener(|this, _, _, cx| {
                                    this.trigger_update_install(cx);
                                })))
                            })
                            .child(t_upd_check)
                            .child(t_upd_auto)
                            .child(t_upd_beta),
                    )
                    .child(
                        div()
                            .p(px(11.0))
                            .rounded(px(14.0))
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.border)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(10.4)).text_color(p.text_muted).child(format!("dcIsland v{} · Ctrl+Alt+I", updater::CURRENT_VERSION)))
                            .child(self.chip_btn("dc-quit", Some(IconName::Power), "Quit dcIsland", false, true, cx.listener(|_, _, _, cx| cx.quit()))),
                    ),
            )
            .into_any_element()
    }
}

impl Render for DcIslandView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = self.rig.now();
        let cur_w = self.rig.cur_w.sample(now).max(28.0);
        let cur_h = self.rig.cur_h.sample(now).max(28.0);
        let y_off = self.rig.cur_y_off.sample(now);
        let radius = self.rig.cur_radius.sample(now).max(12.0);
        let content_t = self.rig.content.sample(now).clamp(0.0, 1.0);
        let reveal = self.rig.pill_reveal.sample(now).clamp(0.0, 1.0);
        // Defensive tab indicator sync guard: top pill can NEVER drift out of sync with active page!
        let desired_tab_x = self.tab as usize as f32;
        if (self.rig.tab_index.target() - desired_tab_x).abs() > 0.01 {
            self.rig.tab_index.set_target(desired_tab_x, now, false);
        }
        let tab_x = self.rig.tab_index.sample(now);
        let tab_vel = self.rig.tab_index.remaining_delta(now).min(1.0);
        let tab_fade = self.rig.tab_fade.sample(now).clamp(0.0, 1.0);
        let vol_t = self.rig.vol_fill.sample(now).clamp(0.0, 1.0);
        let bri_t = self.rig.bright_fill.sample(now).clamp(0.0, 1.0);
        let play_t = self.rig.play_morph.sample(now).clamp(0.0, 1.0);

        let vp = window.viewport_size();
        let win_w = f32::from(vp.width).max(400.0);
        let win_h = f32::from(vp.height).max(360.0);
        let dock = self.cfg.dock();
        let is_side = matches!(dock, DockMode::Left | DockMode::Right);
        let ps = self.current_pill_state();
        let notch = dock == DockMode::Top && self.cfg.top_look() == TopStyle::Notch;
        let flat_edge = if dock == DockMode::Top && notch {
            platform::FlatEdge::Top
        } else if dock == DockMode::Left && !self.expanded {
            platform::FlatEdge::Left
        } else if dock == DockMode::Right && !self.expanded {
            platform::FlatEdge::Right
        } else {
            platform::FlatEdge::None
        };
        let p = self.palette.clone();

        let hide_eff = if self.expanded || ps != PillState::Idle { 1.0 } else { reveal };
        let invis_tucked = self.cfg.auto_hide_idle && self.cfg.auto_hide_invisible && ps == PillState::Idle && !self.expanded && dock != DockMode::Float;

        let (cap_left, cap_top) = match dock {
            DockMode::Top => {
                let tuck = if invis_tucked { cur_h + 12.0 } else { (cur_h - 3.0).max(0.0) * (1.0 - hide_eff) };
                ((win_w - cur_w) * 0.5, y_off - tuck)
            }
            DockMode::Left => {
                let gap = if self.expanded { 10.0 } else { 0.0 };
                let tuck = if invis_tucked { cur_w + 12.0 } else { (cur_w - 3.0).max(0.0) * (1.0 - hide_eff) };
                (gap - tuck, (win_h - cur_h) * 0.5)
            }
            DockMode::Right => {
                let gap = if self.expanded { 10.0 } else { 0.0 };
                let tuck = if invis_tucked { cur_w + 12.0 } else { (cur_w - 3.0).max(0.0) * (1.0 - hide_eff) };
                (win_w - gap - cur_w + tuck, (win_h - cur_h) * 0.5)
            }
            DockMode::Float => ((win_w - cur_w) * 0.5, (win_h - cur_h) * 0.5),
        };

        // Update tight Win32 click-through pill clip when settled & collapsed
        if !self.expanded && !self.dragging && !self.rig.any_moving() {
            if invis_tucked {
                if self.last_clip != (-1, -1, -1, -1, 255) {
                    self.last_clip = (-1, -1, -1, -1, 255);
                    platform::set_empty_region_async(self.hwnd);
                }
            } else {
                let key = (cap_left.round() as i32, cap_top.round() as i32, cur_w.round() as i32, cur_h.round() as i32, flat_edge as u8);
                if key != self.last_clip {
                    self.last_clip = key;
                    platform::set_pill_clip_async(self.hwnd, cap_left, cap_top, cur_w, cur_h, radius, flat_edge, self.scale);
                }
            }
        }

        let hg_badge = self.hypergit_badge();
        let bg_fill = if !self.expanded && self.cfg.pure_black_island {
            rgb(0x000000).into()
        } else if self.expanded {
            p.panel_bg
        } else {
            p.pill_bg
        };
        let bdr_col = if !self.expanded && self.cfg.pure_black_island {
            rgba(0xFFFFFF1C).into()
        } else {
            p.border_strong
        };

        let mut capsule = div()
            .absolute()
            .left(px(cap_left))
            .top(px(cap_top))
            .w(px(cur_w))
            .h(px(cur_h))
            .when(invis_tucked, |el| el.opacity(0.0))
            .bg(bg_fill)
            .border_1()
            .border_color(bdr_col)
            .overflow_hidden()
            .shadow_lg();

        capsule = match flat_edge {
            platform::FlatEdge::Top => capsule.rounded_b(px(radius)).border_t_0(),
            platform::FlatEdge::Left => capsule.rounded_r(px(radius)).border_l_0(),
            platform::FlatEdge::Right => capsule.rounded_l(px(radius)).border_r_0(),
            platform::FlatEdge::None => capsule.rounded(px(radius)),
        };

        let root = div()
            .key_context("dcIsland")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &CloseIsland, _, cx| {
                if this.expanded { this.set_expanded(false, false, cx); }
            }))
            .on_action(cx.listener(|this, _: &TogglePlayPause, _, _| {
                this.media_svc.send(MediaCmd::TogglePlayPause);
            }))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                if !this.expanded && this.cfg.show_volume_hud {
                    let dy = f32::from(ev.delta.pixel_delta(px(18.0)).y);
                    let step = if dy > 0.0 { 0.04 } else { -0.04 };
                    this.audio_svc.adjust(step);
                    this.vol_hud_until = Instant::now() + Duration::from_millis(2000);
                    cx.notify();
                }
            }))
            .size_full()
            .bg(Hsla::from(rgba(0)))
            .relative()
            .when_some(p.font_family.clone(), |el, f| el.font_family(f));

        let out = root.child(
            capsule
                .when(!self.expanded, |el| {
                    let vertical_pill = is_side && ps != PillState::Notif;
                    let notif_click = self.active_notif.clone();
                    el.child(
                        div()
                            .id("di-pill-click")
                            .size_full()
                            .when(vertical_pill, |d| d.py(px(10.0)).px(px(0.0)).flex().flex_col().items_center().justify_between().gap(px(6.0)))
                            .when(!vertical_pill, |d| d.px(px(12.0)).flex().items_center().justify_between().gap(px(8.0)))
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| {
                                this.drag_armed = Some(platform::cursor_pos());
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if ps == PillState::Notif {
                                    if let Some(ref item) = notif_click {
                                        if item.from_addon && !item.app_id.is_empty() {
                                            this.hub.launch_addon_by_id(&item.app_id);
                                        } else if !item.app_id.is_empty() || !item.app.is_empty() {
                                            platform::activate_app_for_notification(&item.app_id, &item.app);
                                        } else {
                                            this.select_tab(Tab::Notifs, false);
                                            this.set_expanded(true, true, cx);
                                        }
                                        this.active_notif = None;
                                        cx.notify();
                                        return;
                                    }
                                    this.select_tab(Tab::Notifs, false);
                                } else if ps == PillState::Music {
                                    this.select_tab(Tab::NowPlaying, false);
                                }
                                this.set_expanded(true, true, cx);
                            }))
                            .when(ps == PillState::Notif, |c| {
                                let n = self.active_notif.clone();
                                c.when_some(n, |cc, item| {
                                    cc.child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .gap(px(10.0))
                                            .child(
                                                div()
                                                    .w(px(34.0))
                                                    .h(px(34.0))
                                                    .flex_shrink_0()
                                                    .rounded(px(11.0))
                                                    .bg(rgba_u(item.accent_rgb, 0.24))
                                                    .border_1()
                                                    .border_color(rgba_u(item.accent_rgb, 0.55))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(vec_icon(IconName::Bell, 16.0, rgb(item.accent_rgb).into())),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(1.5))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.0))
                                                            .child(div().text_size(px(9.8)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(item.accent_rgb)).child(item.app))
                                                            .child(div().text_size(px(9.2)).text_color(rgba(0xFFFFFF88)).child("now")),
                                                    )
                                                    .child(div().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xFFFFFF)).truncate().child(item.title))
                                                    .when(!item.body.is_empty(), |col| {
                                                        col.child(div().text_size(px(10.4)).text_color(rgba(0xFFFFFFB8)).truncate().child(item.body))
                                                    }),
                                            ),
                                    )
                                    .child(self.icon_btn("nf-dismiss", IconName::X, 12.0, rgba(0xFFFFFF99).into(), cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.active_notif = None;
                                        cx.notify();
                                    })))
                                })
                            })
                            .when(ps == PillState::Volume && !is_side, |c| {
                                let pct = (vol_t * 100.0).round() as u32;
                                let bar_col = if self.audio.muted { p.danger } else { rgb(0xFFFFFF).into() };
                                c.child(vec_icon(if self.audio.muted { IconName::VolumeX } else { IconName::Volume2 }, 13.5, bar_col))
                                    .child(div().flex_1().h(px(5.0)).rounded(px(99.0)).bg(rgba(0xFFFFFF2A)).overflow_hidden().child(div().h_full().w(relative(vol_t)).rounded(px(99.0)).bg(bar_col)))
                                    .child(div().w(px(34.0)).text_right().text_size(px(10.4)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xFFFFFF)).child(if self.audio.muted { "Mute".into() } else { format!("{pct}%") }))
                            })
                            .when(ps == PillState::Volume && is_side, |c| {
                                let pct = (vol_t * 100.0).round() as u32;
                                let bar_col = if self.audio.muted { p.danger } else { rgb(0xFFFFFF).into() };
                                c.child(div().text_size(px(9.0)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xFFFFFF)).child(if self.audio.muted { "M".into() } else { format!("{pct}") }))
                                    .child(div().flex_1().w(px(5.0)).rounded(px(99.0)).bg(rgba(0xFFFFFF2A)).overflow_hidden().flex().flex_col().justify_end().child(div().w_full().h(relative(vol_t)).rounded(px(99.0)).bg(bar_col)))
                                    .child(vec_icon(if self.audio.muted { IconName::VolumeX } else { IconName::Volume2 }, 13.0, bar_col))
                            })
                            .when(ps == PillState::Brightness && !is_side, |c| {
                                let pct = (bri_t * 100.0).round() as u32;
                                let amber: Hsla = rgb(0xFBBF24).into();
                                c.child(vec_icon(IconName::Sun, 14.0, amber))
                                    .child(div().flex_1().h(px(5.0)).rounded(px(99.0)).bg(rgba(0xFFFFFF2A)).overflow_hidden().child(div().h_full().w(relative(bri_t)).rounded(px(99.0)).bg(amber)))
                                    .child(div().w(px(34.0)).text_right().text_size(px(10.4)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xFFFFFF)).child(format!("{pct}%")))
                            })
                            .when(ps == PillState::Brightness && is_side, |c| {
                                let pct = (bri_t * 100.0).round() as u32;
                                let amber: Hsla = rgb(0xFBBF24).into();
                                c.child(div().text_size(px(9.0)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xFFFFFF)).child(format!("{pct}")))
                                    .child(div().flex_1().w(px(5.0)).rounded(px(99.0)).bg(rgba(0xFFFFFF2A)).overflow_hidden().flex().flex_col().justify_end().child(div().w_full().h(relative(bri_t)).rounded(px(99.0)).bg(amber)))
                                    .child(vec_icon(IconName::Sun, 13.0, amber))
                            })
                            .when(ps == PillState::KbdBacklight && !is_side, |c| {
                                let lv = self.kbd.level.min(3);
                                let lbl = match lv { 0 => "Off", 1 => "Low", 2 => "Med", _ => "High" };
                                let lit: Hsla = rgb(0x38BDF8).into();
                                c.child(vec_icon(IconName::Keyboard, 14.0, if lv > 0 { lit } else { rgba(0xFFFFFF88).into() }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .children((1u8..=3u8).map(|seg| {
                                                div().flex_1().h(px(5.0)).rounded(px(99.0)).bg(if lv >= seg { lit } else { rgba(0xFFFFFF2A).into() })
                                            })),
                                    )
                                    .child(div().w(px(34.0)).text_right().text_size(px(10.4)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xFFFFFF)).child(lbl))
                            })
                            .when(ps == PillState::KbdBacklight && is_side, |c| {
                                let lv = self.kbd.level.min(3);
                                let lit: Hsla = rgb(0x38BDF8).into();
                                c.child(div().text_size(px(9.0)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xFFFFFF)).child(format!("{lv}/3")))
                                    .child(
                                        div()
                                            .flex_1()
                                            .w(px(5.0))
                                            .flex()
                                            .flex_col()
                                            .justify_end()
                                            .gap(px(4.0))
                                            .children((1u8..=3u8).rev().map(|seg| {
                                                div().w_full().flex_1().rounded(px(99.0)).bg(if lv >= seg { lit } else { rgba(0xFFFFFF2A).into() })
                                            })),
                                    )
                                    .child(vec_icon(IconName::Keyboard, 13.0, if lv > 0 { lit } else { rgba(0xFFFFFF88).into() }))
                            })
                            .when(ps == PillState::Music && !is_side, |c| {
                                let accent_c = rgba_u(self.media.accent_rgb, 1.0);
                                c.child(self.render_art(22.0, 6.0, self.media.accent_rgb))
                                    .child(div().flex_1().min_w_0().text_size(px(11.0)).font_weight(FontWeight::MEDIUM).text_color(rgb(0xFFFFFF)).truncate().child(self.media.title.clone()))
                                    .child(self.render_equalizer(accent_c, play_t, now))
                            })
                            .when(ps == PillState::Music && is_side, |c| {
                                let accent_c = rgba_u(self.media.accent_rgb, 1.0);
                                c.child(self.render_art(24.0, 7.0, self.media.accent_rgb))
                                    .child(div().flex_1().w(px(2.5)).rounded(px(99.0)).bg(rgba(0xFFFFFF1E)).overflow_hidden().flex().flex_col().justify_end().child(div().w_full().h(relative(self.media.live_progress(Instant::now()))).rounded(px(99.0)).bg(accent_c)))
                                    .child(self.render_equalizer(accent_c, play_t, now))
                            })
                            .when(ps == PillState::Idle && dock == DockMode::Top, |c| {
                                c.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(div().w(px(6.0)).h(px(6.0)).rounded(px(99.0)).bg(p.ok))
                                        .child(div().text_size(px(11.0)).font_weight(FontWeight::SEMIBOLD).text_color(rgba(0xFFFFFFE8)).child(self.clock_text.clone())),
                                )
                                .when_some(hg_badge.clone(), |el2, (b, col)| {
                                    el2.child(div().px(px(5.5)).py(px(0.5)).rounded(px(99.0)).bg(rgba_u(col, 0.28)).text_color(rgb(col)).text_size(px(9.2)).font_weight(FontWeight::BOLD).child(b))
                                })
                            })
                            .when(ps == PillState::Idle && is_side, |c| {
                                c.justify_center()
                                    .child(div().w(px(3.5)).h(px(32.0)).rounded(px(99.0)).bg(p.accent))
                                    .when_some(hg_badge.clone(), |el2, (b, col)| {
                                        el2.child(div().px(px(3.5)).py(px(1.0)).rounded(px(99.0)).bg(rgba_u(col, 0.30)).text_color(rgb(col)).text_size(px(8.5)).font_weight(FontWeight::BOLD).child(b))
                                    })
                            })
                            .when(ps == PillState::Idle && dock == DockMode::Float, |c| {
                                c.justify_center().px(px(0.0)).child(div().w(px(8.0)).h(px(8.0)).rounded(px(99.0)).bg(p.accent))
                            }),
                    )
                })
                .when(self.expanded && content_t > 0.05, |el| {
                    let tab_track_w = self.expanded_size().0 - 24.0;
                    let slot_w = tab_track_w / 4.0;
                    el.child(
                        div()
                            .size_full()
                            .opacity(content_t)
                            .flex()
                            .flex_col()
                            // Compact Hub Header
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(12.0))
                                    .pt(px(10.0))
                                    .pb(px(7.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(7.0))
                                            .child(div().w(px(8.0)).h(px(8.0)).rounded(px(99.0)).bg(p.accent))
                                            .child(div().text_size(px(12.4)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child("dcIsland"))
                                            .child(div().text_size(px(10.2)).text_color(p.text_muted).child(self.clock_text.clone())),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .id("di-drag-grip")
                                                    .w(px(24.0))
                                                    .h(px(24.0))
                                                    .rounded(px(7.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(p.surface_hover))
                                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| {
                                                        this.drag_armed = Some(platform::cursor_pos());
                                                    }))
                                                    .child(vec_icon(IconName::GripVertical, 12.5, p.text_muted)),
                                            )
                                            .child(self.icon_btn("di-pin", if self.cfg.pinned_open { IconName::Pin } else { IconName::PinOff }, 13.0, if self.cfg.pinned_open { p.accent } else { p.text_dim }, cx.listener(|this, _, _, cx| {
                                                this.cfg.pinned_open = !this.cfg.pinned_open;
                                                config::save(&this.cfg);
                                                cx.notify();
                                            })))
                                            .child(self.icon_btn("di-close", IconName::ChevronUp, 14.0, p.text_dim, cx.listener(|this, _, _, cx| {
                                                this.set_expanded(false, false, cx);
                                            }))),
                                    ),
                            )
                            // Sliding Optical Tab Bar
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(12.0))
                                    .pb(px(6.0))
                                    .child(
                                        div()
                                            .relative()
                                            .w(px(tab_track_w))
                                            .h(px(28.0))
                                            .rounded(px(9.5))
                                            .bg(p.input_bg)
                                            .border_1()
                                            .border_color(p.border)
                                            .flex()
                                            .items_center()
                                            .child(render_lens_pill(&p, tab_x.clamp(0.0, 3.0) * slot_w, slot_w, tab_vel))
                                            .children([
                                                (Tab::NowPlaying, "Media"),
                                                (Tab::Notifs, "Notifs"),
                                                (Tab::Addons, "Addons"),
                                                (Tab::Settings, "Settings"),
                                            ].into_iter().map(|(tb, lbl)| {
                                                let active = self.tab == tb;
                                                div()
                                                    .id(ElementId::Name(format!("di-tab-{lbl}").into()))
                                                    .w(px(slot_w))
                                                    .h_full()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .gap(px(4.5))
                                                    .text_size(px(10.8))
                                                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                                    .text_color(if active { if p.is_liquid { p.text } else { p.accent } } else { p.text_dim })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.select_tab(tb, true);
                                                        cx.notify();
                                                    }))
                                                    .child(lbl)
                                                    .when(tb == Tab::Notifs && !self.notifs.is_empty(), |r| {
                                                        r.child(div().w(px(5.5)).h(px(5.5)).rounded(px(99.0)).bg(p.accent))
                                                    })
                                                    .when(tb == Tab::Settings && self.update_available.is_some(), |r| {
                                                        r.child(div().w(px(5.5)).h(px(5.5)).rounded(px(99.0)).bg(p.warn))
                                                    })
                                            })),
                                    ),
                            )
                            // Active Tab Content
                            .child({
                                let slide = (1.0 - tab_fade) * 8.0 * self.rig.tab_dir;
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .relative()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .absolute()
                                            .top_0()
                                            .bottom_0()
                                            .left(px(slide))
                                            .w_full()
                                            .opacity(0.35 + 0.65 * tab_fade)
                                            .flex()
                                            .flex_col()
                                            .child(match self.tab {
                                                Tab::NowPlaying => self.render_now_playing_tab(now, play_t, vol_t, bri_t, cx),
                                                Tab::Notifs => self.render_notifs_tab(cx),
                                                Tab::Addons => self.render_addons_tab(cx),
                                                Tab::Settings => self.render_settings_tab(cx),
                                            }),
                                    )
                            }),
                    )
                }),
        );

        let eq_active = self.media.has_media && self.media.is_playing && (ps == PillState::Music || (self.expanded && self.tab == Tab::NowPlaying));
        if self.rig.any_moving() || eq_active {
            window.request_animation_frame();
        }
        out.into_any_element()
    }
}
