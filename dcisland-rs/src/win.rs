#[cfg(windows)]
pub mod platform {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{Sender, channel};
    use std::thread;
    use std::time::Duration;

    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WAIT_OBJECT_0, WPARAM,
    };
    use windows::Win32::Graphics::Dwm::{DWMNCRP_DISABLED, DWMWCP_DONOTROUND, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};
    use windows::Win32::Graphics::Gdi::{
        ClientToScreen, CreateRectRgn, CreateRoundRectRgn, GetMonitorInfoW, HRGN, MONITOR_DEFAULTTONEAREST,
        MONITORINFO, MonitorFromPoint, SetWindowRgn,
    };
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
        RegQueryValueExW, RegSetValueExW,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
    use windows::Win32::System::Threading::{
        CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, OpenEventW, OpenProcess, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, SetEvent, WaitForSingleObject,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_LBUTTON,
    };
    use windows::Win32::UI::Shell::{AO_NONE, ApplicationActivationManager, IApplicationActivationManager, ShellExecuteW};
    use windows::Win32::UI::WindowsAndMessaging::{
        CS_DROPSHADOW, CallNextHookEx, EnumWindows, GCL_STYLE, GWL_EXSTYLE, GWL_STYLE, GetClassLongPtrW,
        GetClientRect, GetCursorPos, GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
        HWND_TOPMOST, IsIconic, IsWindowVisible, KBDLLHOOKSTRUCT, MSG, PM_REMOVE, PeekMessageW, SPI_GETWORKAREA,
        SW_HIDE, SW_RESTORE, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, SetClassLongPtrW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
        SetWindowsHookExW, ShowWindow, SystemParametersInfoW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_HOTKEY,
        WM_KEYDOWN, WM_SYSKEYDOWN, WS_BORDER, WS_CAPTION, WS_CLIPSIBLINGS, WS_DLGFRAME, WS_EX_APPWINDOW,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_WINDOWEDGE, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU,
        WS_THICKFRAME,
    };
    use windows::core::{BOOL, PCWSTR, PWSTR};

    use crate::config::DockMode;

    const DWMWA_NCRENDERING_POLICY_ID: i32 = 2;
    const DWMWA_EXCLUDED_FROM_PEEK_ID: i32 = 12;
    const DWMWA_WINDOW_CORNER_PREFERENCE_ID: i32 = 33;
    const DWMWA_BORDER_COLOR_ID: i32 = 34;
    const DWMWA_COLOR_NONE: u32 = 0xFFFFFFFE;

    pub const SHOW_EVENT_NAME: &str = "Local\\dcIsland_Show_Event";

    pub struct SingleInstance {
        _handle: HANDLE,
        pub is_first: bool,
    }

    impl SingleInstance {
        pub fn acquire(name: &str) -> Self {
            let wide: Vec<u16> = OsStr::new(name).encode_wide().chain(Some(0)).collect();
            unsafe {
                let h = CreateMutexW(None, false, PCWSTR(wide.as_ptr())).unwrap_or_default();
                let already = GetLastError() == ERROR_ALREADY_EXISTS;
                Self { _handle: h, is_first: !already }
            }
        }
    }

    impl Drop for SingleInstance {
        fn drop(&mut self) {
            if !self._handle.is_invalid() && !self._handle.0.is_null() {
                unsafe {
                    let _ = CloseHandle(self._handle);
                }
            }
        }
    }

    pub fn signal_existing_show() {
        let wide: Vec<u16> = OsStr::new(SHOW_EVENT_NAME).encode_wide().chain(Some(0)).collect();
        unsafe {
            if let Ok(h) = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(wide.as_ptr())) {
                let _ = SetEvent(h);
                let _ = CloseHandle(h);
            }
        }
    }

    pub fn spawn_show_event_listener(stop: std::sync::Arc<AtomicBool>, on_show: impl Fn() + Send + 'static) {
        thread::spawn(move || {
            let wide: Vec<u16> = OsStr::new(SHOW_EVENT_NAME).encode_wide().chain(Some(0)).collect();
            unsafe {
                let Ok(ev) = CreateEventW(None, false, false, PCWSTR(wide.as_ptr())) else {
                    return;
                };
                while !stop.load(Ordering::Relaxed) {
                    if WaitForSingleObject(ev, 200) == WAIT_OBJECT_0 {
                        on_show();
                    }
                }
                let _ = CloseHandle(ev);
            }
        });
    }

    pub fn primary_work_area() -> (i32, i32, i32, i32) {
        unsafe {
            let mut r = RECT::default();
            if SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut _ as *mut _), Default::default()).is_ok()
                && r.right > r.left
                && r.bottom > r.top
            {
                return (r.left, r.top, r.right, r.bottom);
            }
            (0, 0, 1920, 1080)
        }
    }

    pub fn work_area_for_point(x: i32, y: i32) -> (i32, i32, i32, i32) {
        unsafe {
            let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut mi).as_bool() && mi.rcWork.right > mi.rcWork.left && mi.rcWork.bottom > mi.rcWork.top {
                return (mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom);
            }
        }
        primary_work_area()
    }

    pub fn compute_dock_layout(
        dock: DockMode,
        dock_frac: f32,
        float_x: i32,
        float_y: i32,
        wa: (i32, i32, i32, i32),
        win_w: i32,
        win_h: i32,
    ) -> (i32, i32) {
        let (wa_l, wa_t, wa_r, wa_b) = wa;
        let wa_w = (wa_r - wa_l).max(win_w);
        let wa_h = (wa_b - wa_t).max(win_h);
        match dock {
            DockMode::Top => {
                let cx = wa_l + (wa_w as f32 * dock_frac.clamp(0.15, 0.85)).round() as i32;
                let wx = (cx - win_w / 2).clamp(wa_l, (wa_r - win_w).max(wa_l));
                (wx, wa_t)
            }
            DockMode::Left => {
                let cy = wa_t + (wa_h as f32 * dock_frac.clamp(0.12, 0.88)).round() as i32;
                (wa_l, (cy - win_h / 2).clamp(wa_t, (wa_b - win_h).max(wa_t)))
            }
            DockMode::Right => {
                let cy = wa_t + (wa_h as f32 * dock_frac.clamp(0.12, 0.88)).round() as i32;
                (wa_r - win_w, (cy - win_h / 2).clamp(wa_t, (wa_b - win_h).max(wa_t)))
            }
            DockMode::Float => {
                let fx = if float_x < -90000 { (wa_l + wa_r) / 2 } else { float_x };
                let fy = if float_y < -90000 { wa_t + win_h / 2 + 18 } else { float_y };
                let wx = (fx - win_w / 2).clamp(wa_l, (wa_r - win_w).max(wa_l));
                let wy = (fy - win_h / 2).clamp(wa_t, (wa_b - win_h).max(wa_t));
                (wx, wy)
            }
        }
    }

    pub fn apps_use_light_theme() -> bool {
        unsafe {
            let key_w: Vec<u16> = OsStr::new(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
                .encode_wide()
                .chain(Some(0))
                .collect();
            let val_w: Vec<u16> = OsStr::new("AppsUseLightTheme").encode_wide().chain(Some(0)).collect();
            let mut hkey = Default::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(key_w.as_ptr()), Some(0), KEY_READ, &mut hkey).is_err() {
                return false;
            }
            let mut data = 0u32;
            let mut sz = 4u32;
            let ok = RegQueryValueExW(
                hkey,
                PCWSTR(val_w.as_ptr()),
                None,
                None,
                Some(&mut data as *mut u32 as *mut u8),
                Some(&mut sz),
            )
            .is_ok();
            let _ = RegCloseKey(hkey);
            ok && data != 0
        }
    }

    pub fn is_left_mouse_down() -> bool {
        unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16) & 0x8000 != 0 }
    }

    enum WinCmd {
        Init { hwnd: isize, dock: DockMode, frac: f32, mon_x: i32, mon_y: i32, fx: i32, fy: i32 },
        Move { hwnd: isize, x: i32, y: i32 },
        SetRoundClip { hwnd: isize, left: i32, top: i32, right: i32, bottom: i32, radius: i32 },
        SetEmpty { hwnd: isize },
        ClearClip { hwnd: isize, activate: bool },
    }

    fn worker() -> &'static Sender<WinCmd> {
        static TX: OnceLock<Sender<WinCmd>> = OnceLock::new();
        TX.get_or_init(|| {
            let (tx, rx) = channel::<WinCmd>();
            thread::spawn(move || {
                while let Ok(first) = rx.recv() {
                    let mut cmd = first;
                    if matches!(cmd, WinCmd::Move { .. }) {
                        while let Ok(next) = rx.try_recv() {
                            if matches!(next, WinCmd::Move { .. }) {
                                cmd = next;
                            } else {
                                exec_cmd(cmd);
                                cmd = next;
                                break;
                            }
                        }
                    }
                    exec_cmd(cmd);
                }
            });
            tx
        })
    }

    fn exec_cmd(cmd: WinCmd) {
        match cmd {
            WinCmd::Init { hwnd, dock, frac, mon_x, mon_y, fx, fy } => {
                init_island_sync(hwnd, dock, frac, mon_x, mon_y, fx, fy);
            }
            WinCmd::Move { hwnd, x, y } => unsafe {
                let _ = SetWindowPos(HWND(hwnd as *mut _), None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            },
            WinCmd::SetRoundClip { hwnd, left, top, right, bottom, radius } => unsafe {
                let diam = (radius * 2).max(2);
                let hrgn = CreateRoundRectRgn(left, top, right, bottom, diam, diam);
                let _ = SetWindowRgn(HWND(hwnd as *mut _), Some(hrgn), true);
            },
            WinCmd::SetEmpty { hwnd } => unsafe {
                let hrgn = CreateRectRgn(0, 0, 0, 0);
                let _ = SetWindowRgn(HWND(hwnd as *mut _), Some(hrgn), true);
            },
            WinCmd::ClearClip { hwnd, activate } => unsafe {
                let h = HWND(hwnd as *mut _);
                let _ = SetWindowRgn(h, Option::<HRGN>::None, true);
                if activate {
                    let _ = SetForegroundWindow(h);
                }
            },
        }
    }

    fn init_island_sync(hwnd_raw: isize, dock: DockMode, frac: f32, mon_x: i32, mon_y: i32, fx: i32, fy: i32) {
        if hwnd_raw == 0 {
            return;
        }
        unsafe {
            let h = HWND(hwnd_raw as *mut _);
            let frame_bits = WS_CAPTION.0 | WS_BORDER.0 | WS_DLGFRAME.0 | WS_THICKFRAME.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0;
            let st = GetWindowLongPtrW(h, GWL_STYLE) as u32;
            let new_st = (st & !frame_bits) | WS_POPUP.0 | WS_CLIPSIBLINGS.0;
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            let new_ex = (ex | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0) & !(WS_EX_APPWINDOW.0 | WS_EX_WINDOWEDGE.0);

            let (wl, wt, wr, wb) = window_rect(hwnd_raw);
            let old_w = (wr - wl).max(400);
            let old_h = (wb - wt).max(360);
            let (il, it, ir, ib) = client_insets(hwnd_raw);
            let tw = (old_w - il - ir).max(400);
            let th = (old_h - it - ib).max(360);

            if new_st != st || new_ex != ex {
                let was_vis = IsWindowVisible(h).as_bool();
                if was_vis { let _ = ShowWindow(h, SW_HIDE); }
                if new_st != st { SetWindowLongPtrW(h, GWL_STYLE, new_st as isize); }
                if new_ex != ex { SetWindowLongPtrW(h, GWL_EXSTYLE, new_ex as isize); }
                let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                if was_vis { let _ = ShowWindow(h, SW_SHOWNOACTIVATE); }
            }

            let cls = GetClassLongPtrW(h, GCL_STYLE);
            if (cls as u32) & CS_DROPSHADOW.0 != 0 {
                SetClassLongPtrW(h, GCL_STYLE, ((cls as u32) & !CS_DROPSHADOW.0) as isize);
            }

            let set_u32 = |attr: i32, val: u32| {
                let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(attr), &val as *const u32 as *const _, 4);
            };
            set_u32(DWMWA_WINDOW_CORNER_PREFERENCE_ID, DWMWCP_DONOTROUND.0 as u32);
            set_u32(DWMWA_BORDER_COLOR_ID, DWMWA_COLOR_NONE);
            set_u32(DWMWA_NCRENDERING_POLICY_ID, DWMNCRP_DISABLED.0 as u32);
            set_u32(DWMWA_EXCLUDED_FROM_PEEK_ID, 1);

            let wa = if dock == DockMode::Float && fx > -90000 && fy > -90000 {
                work_area_for_point(fx, fy)
            } else if mon_x > -90000 && mon_y > -90000 {
                work_area_for_point(mon_x, mon_y)
            } else {
                primary_work_area()
            };
            let (wx, wy) = compute_dock_layout(dock, frac, fx, fy, wa, tw, th);
            if tw == old_w && th == old_h {
                let _ = SetWindowPos(h, Some(HWND_TOPMOST), wx, wy, tw - 1, th, SWP_NOACTIVATE | SWP_FRAMECHANGED);
            }
            let _ = SetWindowPos(h, Some(HWND_TOPMOST), wx, wy, tw, th, SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
    }

    pub fn client_insets(hwnd_raw: isize) -> (i32, i32, i32, i32) {
        if hwnd_raw == 0 {
            return (0, 0, 0, 0);
        }
        unsafe {
            let h = HWND(hwnd_raw as *mut _);
            let mut wr = RECT::default();
            let mut cr = RECT::default();
            let mut pt = POINT::default();
            if GetWindowRect(h, &mut wr).is_err() || GetClientRect(h, &mut cr).is_err() || !ClientToScreen(h, &mut pt).as_bool() {
                return (0, 0, 0, 0);
            }
            (
                (pt.x - wr.left).max(0),
                (pt.y - wr.top).max(0),
                (wr.right - (pt.x + cr.right)).max(0),
                (wr.bottom - (pt.y + cr.bottom)).max(0),
            )
        }
    }

    pub fn init_island_async(hwnd: isize, dock: DockMode, frac: f32, mon_x: i32, mon_y: i32, fx: i32, fy: i32) {
        let _ = worker().send(WinCmd::Init { hwnd, dock, frac, mon_x, mon_y, fx, fy });
    }

    pub fn move_window_async(hwnd: isize, x: i32, y: i32) {
        let _ = worker().send(WinCmd::Move { hwnd, x, y });
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum FlatEdge {
        None = 0,
        Top = 1,
        Left = 2,
        Right = 3,
    }

    pub fn set_pill_clip_async(hwnd: isize, left_l: f32, top_l: f32, w_l: f32, h_l: f32, radius_l: f32, flat: FlatEdge, scale: f32) {
        let (il, it, _, _) = client_insets(hwnd);
        let sc = scale.max(0.5);
        let pad = 2;
        let rad = (radius_l * sc).round().max(6.0) as i32;
        let mut l = (il as f32 + left_l * sc).round() as i32 - pad;
        let mut r = (il as f32 + (left_l + w_l) * sc).round() as i32 + pad;
        let mut t = (it as f32 + top_l * sc).round() as i32 - pad;
        let b = (it as f32 + (top_l + h_l) * sc).round() as i32 + pad;
        match flat {
            FlatEdge::Top => t = -rad,
            FlatEdge::Left => l = -rad,
            FlatEdge::Right => r += rad,
            FlatEdge::None => {}
        }
        let _ = worker().send(WinCmd::SetRoundClip { hwnd, left: l, top: t, right: r, bottom: b, radius: rad });
    }

    pub fn set_empty_region_async(hwnd: isize) {
        let _ = worker().send(WinCmd::SetEmpty { hwnd });
    }

    pub fn clear_clip_async(hwnd: isize, activate: bool) {
        let _ = worker().send(WinCmd::ClearClip { hwnd, activate });
    }

    pub fn cursor_pos() -> (i32, i32) {
        unsafe {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            (pt.x, pt.y)
        }
    }

    pub fn window_rect(hwnd_raw: isize) -> (i32, i32, i32, i32) {
        if hwnd_raw == 0 {
            return (0, 0, 0, 0);
        }
        unsafe {
            let mut r = RECT::default();
            let _ = GetWindowRect(HWND(hwnd_raw as *mut _), &mut r);
            (r.left, r.top, r.right, r.bottom)
        }
    }

    pub fn spawn_hotkey(stop: std::sync::Arc<AtomicBool>, on_toggle: impl Fn() + Send + 'static) {
        thread::spawn(move || unsafe {
            let id = 0x4449_i32; // 'DI'
            let vk_i = 0x49_u32; // Ctrl+Alt+I
            if RegisterHotKey(None, id, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, vk_i).is_err() {
                return;
            }
            let mut msg = MSG::default();
            while !stop.load(Ordering::Relaxed) {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_HOTKEY && msg.wParam.0 as i32 == id {
                        on_toggle();
                    }
                    let _ = LPARAM(0);
                }
                thread::sleep(Duration::from_millis(16));
            }
            let _ = UnregisterHotKey(None, id);
        });
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum HwKeyEvent {
        Volume,
        Media,
    }

    static HW_KEY_TX: OnceLock<std::sync::Mutex<Option<Sender<HwKeyEvent>>>> = OnceLock::new();

    unsafe extern "system" fn ll_keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        unsafe {
            if code >= 0 && (wparam.0 as u32 == WM_KEYDOWN || wparam.0 as u32 == WM_SYSKEYDOWN) && lparam.0 != 0 {
                let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
                let ev = match kb.vkCode {
                    0xAD | 0xAE | 0xAF => Some(HwKeyEvent::Volume), // MUTE / VOL_DOWN / VOL_UP
                    0xB0 | 0xB1 | 0xB3 => Some(HwKeyEvent::Media),  // NEXT / PREV / PLAY_PAUSE
                    _ => None,
                };
                if let Some(e) = ev {
                    if let Some(mtx) = HW_KEY_TX.get() {
                        if let Ok(guard) = mtx.try_lock() {
                            if let Some(ref tx) = *guard {
                                let _ = tx.send(e);
                            }
                        }
                    }
                }
            }
            CallNextHookEx(None, code, wparam, lparam)
        }
    }

    /// Passive read-only `WH_KEYBOARD_LL` observer for hardware Volume & Media keys.
    /// Always calls `CallNextHookEx` immediately — never intercepts or blocks keys.
    pub fn spawn_hw_key_observer(stop: std::sync::Arc<AtomicBool>, on_event: impl Fn(HwKeyEvent) + Send + 'static) {
        let (tx, rx) = channel::<HwKeyEvent>();
        let mtx = HW_KEY_TX.get_or_init(|| std::sync::Mutex::new(None));
        if let Ok(mut g) = mtx.lock() {
            *g = Some(tx);
        }
        thread::spawn(move || {
            while let Ok(ev) = rx.recv() {
                on_event(ev);
            }
        });
        thread::spawn(move || unsafe {
            let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), None, 0) else {
                return;
            };
            let mut msg = MSG::default();
            while !stop.load(Ordering::Relaxed) {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = msg.message;
                }
                thread::sleep(Duration::from_millis(12));
            }
            let _ = UnhookWindowsHookEx(hook);
            if let Some(mtx) = HW_KEY_TX.get() {
                if let Ok(mut g) = mtx.lock() {
                    *g = None;
                }
            }
        });
    }

    /// Focuses an existing desktop window for the notification source app, falling back
    /// to COM `IApplicationActivationManager::ActivateApplication` for UWP/MSIX apps.
    pub fn activate_app_for_notification(app_id: &str, app_name: &str) {
        let aid = app_id.trim().to_string();
        let aname = app_name.trim().to_string();
        if aid.is_empty() && aname.is_empty() {
            return;
        }
        thread::spawn(move || unsafe {
            let mut needles: Vec<String> = Vec::new();
            let push_needle = |out: &mut Vec<String>, s: &str| {
                let t = s.trim().to_ascii_lowercase();
                if t.len() >= 3 && t != "app" && t != "windows" && !out.contains(&t) {
                    out.push(t);
                }
            };
            push_needle(&mut needles, &aname);
            if !aid.is_empty() {
                if let Some(after_bang) = aid.split('!').nth(1) {
                    push_needle(&mut needles, after_bang);
                }
                let base = aid.split('!').next().unwrap_or(&aid);
                if let Some(stem) = base.rsplit(['.', '\\', '/']).next() {
                    push_needle(&mut needles, stem.trim_end_matches(".exe"));
                }
            }
            // Extra friendly aliases for common apps
            let an_low = aname.to_ascii_lowercase();
            if an_low == "vs code" {
                needles.push("code.exe".into());
                needles.push("visual studio code".into());
            } else if an_low == "edge" {
                needles.push("msedge".into());
            }

            if !needles.is_empty() && try_focus_matching_window(&needles) {
                return;
            }

            // Fallback: activate packaged UWP/MSIX app via IApplicationActivationManager
            if !aid.is_empty() && (aid.contains('!') || aid.contains('.')) && !aid.contains('\\') {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                if let Ok(mgr) = CoCreateInstance::<_, IApplicationActivationManager>(
                    &ApplicationActivationManager,
                    None,
                    CLSCTX_ALL,
                ) {
                    let wide: Vec<u16> = OsStr::new(&aid).encode_wide().chain(Some(0)).collect();
                    let _ = mgr.ActivateApplication(PCWSTR(wide.as_ptr()), PCWSTR::null(), AO_NONE);
                }
                CoUninitialize();
            }
        });
    }

    struct FocusSearch<'a> {
        needles: &'a [String],
        found: Option<HWND>,
    }

    unsafe extern "system" fn enum_focus_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            let ctx = &mut *(lparam.0 as *mut FocusSearch<'_>);
            if !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            let mut tbuf = [0u16; 256];
            let tlen = GetWindowTextW(hwnd, &mut tbuf);
            if tlen <= 0 {
                return BOOL(1);
            }
            let title = String::from_utf16_lossy(&tbuf[..tlen as usize]).to_ascii_lowercase();
            if title == "dcisland" {
                return BOOL(1);
            }

            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let mut proc_name = String::new();
            if pid != 0 {
                if let Ok(hp) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                    let mut pbuf = [0u16; 512];
                    let mut plen = pbuf.len() as u32;
                    if QueryFullProcessImageNameW(hp, PROCESS_NAME_WIN32, PWSTR(pbuf.as_mut_ptr()), &mut plen).is_ok() {
                        let full = String::from_utf16_lossy(&pbuf[..plen as usize]);
                        if let Some(exe) = full.rsplit(['\\', '/']).next() {
                            proc_name = exe.to_ascii_lowercase();
                        }
                    }
                    let _ = CloseHandle(hp);
                }
            }

            if ctx.needles.iter().any(|n| proc_name.contains(n) || title.contains(n)) {
                ctx.found = Some(hwnd);
                return BOOL(0); // stop
            }
            BOOL(1)
        }
    }

    unsafe fn try_focus_matching_window(needles: &[String]) -> bool {
        unsafe {
            let mut search = FocusSearch { needles, found: None };
            let _ = EnumWindows(Some(enum_focus_cb), LPARAM(&mut search as *mut _ as isize));
            if let Some(h) = search.found {
                if IsIconic(h).as_bool() {
                    let _ = ShowWindow(h, SW_RESTORE);
                }
                let _ = SetForegroundWindow(h);
                return true;
            }
            false
        }
    }

    pub fn open_folder(dir: &str) -> bool {
        let p = dir.trim();
        if p.is_empty() {
            return false;
        }
        let verb: Vec<u16> = OsStr::new("open").encode_wide().chain(Some(0)).collect();
        let target: Vec<u16> = OsStr::new(p).encode_wide().chain(Some(0)).collect();
        unsafe {
            let h = ShellExecuteW(None, PCWSTR(verb.as_ptr()), PCWSTR(target.as_ptr()), None, None, SW_SHOWNORMAL);
            (h.0 as isize) > 32
        }
    }

    #[allow(dead_code)]
    pub fn open_url(url: &str) -> bool {
        let u = url.trim();
        if !(u.starts_with("https://") || u.starts_with("http://")) {
            return false;
        }
        let verb: Vec<u16> = OsStr::new("open").encode_wide().chain(Some(0)).collect();
        let target: Vec<u16> = OsStr::new(u).encode_wide().chain(Some(0)).collect();
        unsafe {
            let h = ShellExecuteW(None, PCWSTR(verb.as_ptr()), PCWSTR(target.as_ptr()), None, None, SW_SHOWNORMAL);
            (h.0 as isize) > 32
        }
    }

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const RUN_VAL: &str = "dcIslandNative";

    pub fn is_autostart_enabled() -> bool {
        unsafe {
            let key_w: Vec<u16> = OsStr::new(RUN_KEY).encode_wide().chain(Some(0)).collect();
            let val_w: Vec<u16> = OsStr::new(RUN_VAL).encode_wide().chain(Some(0)).collect();
            let mut hkey = Default::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(key_w.as_ptr()), Some(0), KEY_READ, &mut hkey).is_err() {
                return false;
            }
            let mut sz = 0u32;
            let ok = RegQueryValueExW(hkey, PCWSTR(val_w.as_ptr()), None, None, None, Some(&mut sz)).is_ok() && sz > 0;
            let _ = RegCloseKey(hkey);
            ok
        }
    }

    pub fn set_autostart(enabled: bool) -> bool {
        unsafe {
            let key_w: Vec<u16> = OsStr::new(RUN_KEY).encode_wide().chain(Some(0)).collect();
            let val_w: Vec<u16> = OsStr::new(RUN_VAL).encode_wide().chain(Some(0)).collect();
            let mut hkey = Default::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(key_w.as_ptr()), Some(0), KEY_SET_VALUE, &mut hkey).is_err() {
                return false;
            }
            let ok = if enabled {
                if let Ok(exe) = std::env::current_exe() {
                    let cmd = format!("\"{}\"", exe.to_string_lossy());
                    let data: Vec<u16> = OsStr::new(&cmd).encode_wide().chain(Some(0)).collect();
                    let bytes = std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2);
                    RegSetValueExW(hkey, PCWSTR(val_w.as_ptr()), Some(0), REG_SZ, Some(bytes)).is_ok()
                } else {
                    false
                }
            } else {
                let _ = RegDeleteValueW(hkey, PCWSTR(val_w.as_ptr()));
                true
            };
            let _ = RegCloseKey(hkey);
            ok
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::time::{SystemTime, UNIX_EPOCH};

        #[test]
        fn single_instance_releases_on_drop() {
            let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
            let name = format!("Local\\dcIsland_Test_Mutex_{nanos}");
            let a = SingleInstance::acquire(&name);
            assert!(a.is_first);
            let b = SingleInstance::acquire(&name);
            assert!(!b.is_first);
            drop(b);
            drop(a);
            let c = SingleInstance::acquire(&name);
            assert!(c.is_first);
        }
    }
}
