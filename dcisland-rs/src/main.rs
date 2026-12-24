#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

mod audio;
mod brightness;
mod config;
mod hub;
mod kbd_backlight;
mod media;
mod notifications;
mod spring;
mod theme;
mod updater;
mod view;
mod win;

use config::DockMode;

const WIN_LOGICAL_W: f32 = 496.0;
const WIN_LOGICAL_H: f32 = 432.0;
const SNAP_THRESHOLD_PX: i32 = 54;

#[derive(Clone, Debug)]
pub enum HostCmd {
    Toggle,
    Show,
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        if let Some(dir) = dirs::config_dir() {
            let p = dir.join("dcisland").join("crash.log");
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let bt = std::backtrace::Backtrace::force_capture();
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
                let _ = writeln!(f, "=== dcIsland panic ===\n{info}\n{bt}\n");
            }
        }
    }));

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("dcisland {}", updater::CURRENT_VERSION);
        return;
    }
    if args.iter().any(|a| a == "--uninstall") {
        let _ = win::platform::set_autostart(false);
        return;
    }
    let config_override = args.windows(2).find(|w| w[0] == "--config").map(|w| w[1].clone());
    if let Some(ref cp) = config_override {
        config::set_override_path(std::path::PathBuf::from(cp));
    }

    let wait_pid = args.iter().any(|a| a == "--wait-pid");
    let start_expanded = args.iter().any(|a| a == "--show");
    let is_isolated = config_override.is_some();

    let mutex_name = if let Some(ref cp) = config_override {
        format!("Local\\dcIsland_Cfg_{}", &updater::sha256_bytes(cp.as_bytes())[..12])
    } else {
        "Local\\dcIsland_Native_GPUI".to_string()
    };

    let _instance = if wait_pid {
        let mut got = None;
        for _ in 0..60 {
            let inst = win::platform::SingleInstance::acquire(&mutex_name);
            if inst.is_first {
                got = Some(inst);
                break;
            }
            drop(inst);
            std::thread::sleep(Duration::from_millis(100));
        }
        match got {
            Some(i) => i,
            None => return,
        }
    } else {
        let inst = win::platform::SingleInstance::acquire(&mutex_name);
        if !inst.is_first {
            if start_expanded && !is_isolated {
                win::platform::signal_existing_show();
            }
            return;
        }
        inst
    };
    updater::cleanup_old_binary();

    let initial_cfg = config::load();
    let media_svc = Arc::new(media::MediaService::start());
    let audio_svc = Arc::new(audio::AudioService::start());
    let bright_svc = Arc::new(brightness::BrightnessService::start());
    let kbd_svc = Arc::new(kbd_backlight::KbdBacklightService::start());
    let notif_svc = Arc::new(notifications::NotificationWatcher::start());
    let hub = Arc::new(hub::AddonHub::start(!is_isolated));

    let (cmd_tx, mut cmd_rx) = mpsc::unbounded::<HostCmd>();
    let stop = Arc::new(AtomicBool::new(false));

    // Passive shell-hooked observer for hardware Volume / Media keys (zero interception!)
    {
        let a_hk = audio_svc.clone();
        let m_hk = media_svc.clone();
        win::platform::spawn_hw_key_observer(stop.clone(), move |ev| match ev {
            win::platform::HwKeyEvent::Volume => a_hk.poke(),
            win::platform::HwKeyEvent::Media => m_hk.poke(),
        });
    }

    if !is_isolated {
        let tx_hk = cmd_tx.clone();
        win::platform::spawn_hotkey(stop.clone(), move || {
            let _ = tx_hk.unbounded_send(HostCmd::Toggle);
        });
        let tx_ev = cmd_tx.clone();
        win::platform::spawn_show_event_listener(stop.clone(), move || {
            let _ = tx_ev.unbounded_send(HostCmd::Show);
        });
    }

    let media_open = media_svc.clone();
    let audio_open = audio_svc.clone();
    let bright_open = bright_svc.clone();
    let kbd_open = kbd_svc.clone();
    let notif_open = notif_svc.clone();
    let hub_open = hub.clone();

    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            view::bind_keys(cx);

            let (wa_l, wa_t, wa_r, wa_b) = win::platform::primary_work_area();
            let init_x = (wa_l + (wa_r - wa_l - WIN_LOGICAL_W as i32) / 2) as f32;
            let init_y = wa_t as f32;
            let _ = wa_b;
            let bounds = Bounds::new(point(px(init_x), px(init_y)), size(px(WIN_LOGICAL_W), px(WIN_LOGICAL_H)));

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                kind: WindowKind::PopUp,
                window_background: WindowBackgroundAppearance::Transparent,
                titlebar: None,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                focus: start_expanded,
                show: true,
                inactive_frame_interval: None,
                low_power_frame_interval: None,
                thermal_frame_interval: None,
                app_id: Some("dcIsland".into()),
                ..Default::default()
            };

            let view_slot: std::rc::Rc<std::cell::RefCell<Option<Entity<view::DcIslandView>>>> =
                std::rc::Rc::new(std::cell::RefCell::new(None));
            let view_slot_open = view_slot.clone();
            let main_win_id = std::rc::Rc::new(std::cell::Cell::new(None));
            let main_win_id_open = main_win_id.clone();

            let d0 = initial_cfg.dock();
            let f0 = initial_cfg.dock_pos_frac;
            let mx0 = initial_cfg.dock_mon_x;
            let my0 = initial_cfg.dock_mon_y;
            let fx0 = initial_cfg.float_x;
            let fy0 = initial_cfg.float_y;

            let opening = gpui_kit::open_window(options, cx, move |window, cx| {
                main_win_id_open.set(Some(Window::window_handle(window).window_id()));
                let hwnd_raw = window
                    .window_handle()
                    .ok()
                    .and_then(|h| match h.as_raw() {
                        RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
                        _ => None,
                    })
                    .unwrap_or(0);
                let sc = window.scale_factor();
                window.set_background_appearance(WindowBackgroundAppearance::Transparent);
                win::platform::init_island_async(hwnd_raw, d0, f0, mx0, my0, fx0, fy0);
                let ent = cx.new(|cx| {
                    view::DcIslandView::new(
                        hwnd_raw,
                        sc,
                        start_expanded,
                        media_open.clone(),
                        audio_open.clone(),
                        bright_open.clone(),
                        kbd_open.clone(),
                        notif_open.clone(),
                        hub_open.clone(),
                        window,
                        cx,
                    )
                });
                *view_slot_open.borrow_mut() = Some(ent.clone());
                ent
            });

            let stop_bg = stop.clone();
            cx.spawn(async move |cx| {
                let (window, _) = opening.await.expect("open dcIsland window");
                let Some(view_ent) = view_slot.borrow().clone() else { return };

                cx.background_executor().timer(Duration::from_millis(85)).await;
                let _ = window.update(cx, |_, _, cx| {
                    view_ent.update(cx, |v, cx| v.sync_dock_geometry(cx));
                });

                // Drain hotkey & cross-process show commands
                let vh = view_ent.clone();
                let wh = window.clone();
                cx.spawn(async move |cx| {
                    while let Some(cmd) = cmd_rx.next().await {
                        let _ = wh.update(cx, |_, _, cx| {
                            vh.update(cx, |v, cx| match cmd {
                                HostCmd::Toggle => v.toggle_expanded(cx),
                                HostCmd::Show => v.set_expanded(true, true, cx),
                            });
                        });
                    }
                })
                .detach();

                // 60-125 Hz live state + edge hover + drag-and-drop loop
                let mut leave_since: Option<Instant> = None;
                let mut enter_since: Option<Instant> = None;
                let mut last_drag_pt: (i32, i32) = (i32::MIN, i32::MIN);

                loop {
                    if stop_bg.load(Ordering::Relaxed) {
                        break;
                    }
                    let vp = view_ent.clone();
                    let _ = window.update(cx, |_, window, cx| {
                        vp.update(cx, |v, cx| {
                            v.tick_services(window, cx);
                            let (cx_px, cy_px) = win::platform::cursor_pos();
                            let (l, t, r, b) = win::platform::window_rect(v.hwnd);
                            let lmb = win::platform::is_left_mouse_down();
                            let scale = v.scale;

                            if v.active_slider.is_some() {
                                if lmb {
                                    v.update_slider_from_cursor(cx_px, l, r, scale, window, cx);
                                } else {
                                    v.finish_slider(cx);
                                }
                                return;
                            }

                            if let Some((sx, sy)) = v.drag_armed {
                                if !lmb {
                                    v.drag_armed = None;
                                } else if (cx_px - sx).pow(2) + (cy_px - sy).pow(2) >= 36 {
                                    v.drag_armed = None;
                                    v.begin_drag(cx);
                                    last_drag_pt = (i32::MIN, i32::MIN);
                                }
                            }

                            if v.dragging {
                                let ww = r - l;
                                let wh = b - t;
                                if lmb {
                                    let wa = win::platform::work_area_for_point(cx_px, cy_px);
                                    v.snap_hint = if (cy_px - wa.1).abs() <= SNAP_THRESHOLD_PX {
                                        Some(DockMode::Top)
                                    } else if (cx_px - wa.0).abs() <= SNAP_THRESHOLD_PX {
                                        Some(DockMode::Left)
                                    } else if (wa.2 - cx_px).abs() <= SNAP_THRESHOLD_PX {
                                        Some(DockMode::Right)
                                    } else {
                                        None
                                    };
                                    if (cx_px - last_drag_pt.0).abs() >= 1 || (cy_px - last_drag_pt.1).abs() >= 1 {
                                        last_drag_pt = (cx_px, cy_px);
                                        win::platform::move_window_async(v.hwnd, cx_px - ww / 2, cy_px - wh / 2);
                                    }
                                } else {
                                    let wa = win::platform::work_area_for_point(cx_px, cy_px);
                                    let tgt = v.snap_hint.unwrap_or(DockMode::Float);
                                    let frac = match tgt {
                                        DockMode::Top => ((cx_px - wa.0) as f32 / (wa.2 - wa.0).max(1) as f32).clamp(0.15, 0.85),
                                        DockMode::Left | DockMode::Right => ((cy_px - wa.1) as f32 / (wa.3 - wa.1).max(1) as f32).clamp(0.12, 0.88),
                                        DockMode::Float => v.cfg.dock_pos_frac,
                                    };
                                    v.finish_drag(tgt, frac, cx_px, cy_px, wa, cx);
                                }
                                return;
                            }

                            let now = Instant::now();
                            if !v.expanded {
                                leave_since = None;
                                if v.cfg.auto_hide_idle && v.cfg.dock() != DockMode::Float {
                                    let (wa_l, wa_t, wa_r, wa_b) = win::platform::work_area_for_point((l + r) / 2, (t + b) / 2);
                                    let on_mon = cx_px >= wa_l && cx_px < wa_r && cy_px >= wa_t && cy_px < wa_b;
                                    let near = match v.cfg.dock() {
                                        DockMode::Top => on_mon && (cy_px - t) >= 0 && (cy_px - t) <= (10.0 * scale) as i32 && (cx_px - (l + r) / 2).abs() <= (110.0 * scale) as i32,
                                        DockMode::Left => on_mon && (cx_px - l) >= 0 && (cx_px - l) <= (10.0 * scale) as i32 && (cy_px - (t + b) / 2).abs() <= (70.0 * scale) as i32,
                                        DockMode::Right => on_mon && (r - cx_px) >= 0 && (r - cx_px) <= (10.0 * scale) as i32 && (cy_px - (t + b) / 2).abs() <= (70.0 * scale) as i32,
                                        DockMode::Float => false,
                                    };
                                    if near {
                                        let st = *enter_since.get_or_insert(now);
                                        if now.duration_since(st) >= Duration::from_millis(v.cfg.hover_dwell_ms.max(55)) {
                                            enter_since = None;
                                            v.set_pill_reveal(1.0, cx);
                                            if v.cfg.expand_on_hover {
                                                v.set_expanded(true, false, cx);
                                            }
                                        }
                                    } else {
                                        enter_since = None;
                                        v.set_pill_reveal(0.0, cx);
                                    }
                                } else {
                                    v.set_pill_reveal(1.0, cx);
                                    if v.cfg.expand_on_hover {
                                        let (pl, pt, pw, ph) = v.active_pill_screen_rect((l, t, r, b));
                                        let pad = 8.0 * scale;
                                        let rx0 = l as f32 + pl * scale - pad;
                                        let ry0 = t as f32 + pt * scale - pad;
                                        let rx1 = rx0 + pw * scale + pad * 2.0;
                                        let ry1 = ry0 + ph * scale + pad * 2.0;
                                        let inside = (cx_px as f32) >= rx0 && (cx_px as f32) <= rx1 && (cy_px as f32) >= ry0 && (cy_px as f32) <= ry1;
                                        if inside {
                                            let st = *enter_since.get_or_insert(now);
                                            if now.duration_since(st) >= Duration::from_millis(v.cfg.hover_dwell_ms.max(85)) {
                                                enter_since = None;
                                                v.set_expanded(true, false, cx);
                                            }
                                        } else {
                                            enter_since = None;
                                        }
                                    } else {
                                        enter_since = None;
                                    }
                                }
                            } else if !v.cfg.pinned_open && !v.interaction_locked(window, cx) && now >= v.grace_until {
                                let (pl, pt, pw, ph) = v.active_pill_screen_rect((l, t, r, b));
                                let pad = 18.0 * scale;
                                let rx0 = l as f32 + pl * scale - pad;
                                let ry0 = t as f32 + pt * scale - pad;
                                let rx1 = rx0 + pw * scale + pad * 2.0;
                                let ry1 = ry0 + ph * scale + pad * 2.0;
                                let inside = (cx_px as f32) >= rx0 && (cx_px as f32) <= rx1 && (cy_px as f32) >= ry0 && (cy_px as f32) <= ry1;
                                if inside {
                                    leave_since = None;
                                } else {
                                    let st = *leave_since.get_or_insert(now);
                                    if now.duration_since(st) >= Duration::from_millis(v.cfg.collapse_delay_ms) {
                                        leave_since = None;
                                        v.set_expanded(false, false, cx);
                                    }
                                }
                            }
                        });
                    });
                    cx.background_executor().timer(Duration::from_millis(8)).await;
                }
            })
            .detach();

            let mw_close = main_win_id.clone();
            cx.on_window_closed(move |cx, id| {
                if mw_close.get() == Some(id) {
                    stop.store(true, Ordering::Relaxed);
                    cx.quit();
                }
            })
            .detach();
        });
}
