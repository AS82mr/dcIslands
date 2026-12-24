//! Native display brightness monitor & controller (zero PowerShell subprocesses).
//!
//! Primary backend: in-process **COM WMI** (`root\WMI` → `WmiMonitorBrightness` and
//! `WmiMonitorBrightnessMethods::WmiSetBrightness`) for laptop internal displays.
//! Fallback backend: dynamic **`dxva2.dll` DDC/CI** for external desktop monitors.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrightnessState {
    pub level: u8, // 0..=100
    pub available: bool,
}

impl Default for BrightnessState {
    fn default() -> Self {
        Self { level: 70, available: false }
    }
}

#[derive(Clone, Copy, Debug)]
enum BrightCmd {
    Set(u8),
    Adjust(i8),
    Poke,
}

pub struct BrightnessService {
    state: Arc<Mutex<BrightnessState>>,
    tx: Sender<BrightCmd>,
}

pub fn clamp_brightness(val: i32) -> u8 {
    val.clamp(0, 100) as u8
}

impl BrightnessService {
    pub fn start() -> Self {
        let state = Arc::new(Mutex::new(BrightnessState::default()));
        let state_bg = state.clone();
        let (tx, rx) = channel::<BrightCmd>();

        thread::spawn(move || {
            #[cfg(windows)]
            win_impl::run_loop(state_bg, rx);
            #[cfg(not(windows))]
            {
                let _ = (state_bg, rx);
            }
        });

        Self { state, tx }
    }

    pub fn state(&self) -> BrightnessState {
        self.state.lock().map(|g| *g).unwrap_or_default()
    }

    pub fn set_level(&self, level: u8) {
        let _ = self.tx.send(BrightCmd::Set(level.min(100)));
    }

    #[allow(dead_code)]
    pub fn adjust(&self, delta: i8) {
        let _ = self.tx.send(BrightCmd::Adjust(delta));
    }

    pub fn poke(&self) {
        let _ = self.tx.send(BrightCmd::Poke);
    }
}

#[cfg(windows)]
mod win_impl {
    use super::*;
    use windows::Win32::Foundation::{HMODULE, LPARAM, POINT, RECT};
    use windows::core::BOOL;
    use windows::Win32::Graphics::Gdi::{HDC, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoInitializeSecurity,
        CoUninitialize, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE,
    };
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::System::Wmi::{
        IWbemClassObject, IWbemLocator, IWbemServices, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY,
        WBEM_INFINITE, WbemLocator,
    };
    use windows::core::{BSTR, PCWSTR, s};

    fn read_wmi_brightness(svc: &IWbemServices) -> Option<(String, u8)> {
        unsafe {
            let query = BSTR::from("SELECT InstanceName, CurrentBrightness FROM WmiMonitorBrightness");
            let lang = BSTR::from("WQL");
            let enumerator = svc
                .ExecQuery(&lang, &query, WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)
                .ok()?;

            let mut objs: [Option<IWbemClassObject>; 1] = [None];
            let mut returned = 0u32;
            if enumerator.Next(WBEM_INFINITE, &mut objs, &mut returned).is_err() || returned == 0 {
                return None;
            }
            let obj = objs[0].as_ref()?;
            let mut v_name = VARIANT::default();
            let mut v_bri = VARIANT::default();
            let name = if obj.Get(windows::core::w!("InstanceName"), 0, &mut v_name, None, None).is_ok() {
                v_name.to_string()
            } else {
                String::new()
            };
            let level = if obj.Get(windows::core::w!("CurrentBrightness"), 0, &mut v_bri, None, None).is_ok() {
                i32::try_from(&v_bri)
                    .map(clamp_brightness)
                    .unwrap_or_else(|_| v_bri.to_string().trim().parse::<i32>().map(clamp_brightness).unwrap_or(70))
            } else {
                return None;
            };
            Some((name, level.min(100)))
        }
    }

    fn set_wmi_brightness(svc: &IWbemServices, instance_name: &str, level: u8) -> bool {
        unsafe {
            let class_name = BSTR::from("WmiMonitorBrightnessMethods");
            let mut cls_obj: Option<IWbemClassObject> = None;
            if svc.GetObject(&class_name, Default::default(), None, Some(&mut cls_obj), None).is_err() {
                return false;
            }
            let Some(cls) = cls_obj else { return false };

            let mut in_sig: Option<IWbemClassObject> = None;
            if cls.GetMethod(windows::core::w!("WmiSetBrightness"), 0, &mut in_sig, std::ptr::null_mut()).is_err() {
                return false;
            }
            let Some(sig) = in_sig else { return false };
            let Ok(in_params) = sig.SpawnInstance(0) else { return false };

            let v_timeout = VARIANT::from(0u32);
            let v_level = VARIANT::from(level.min(100));
            if in_params.Put(windows::core::w!("Timeout"), 0, &v_timeout, 0).is_err() {
                return false;
            }
            if in_params.Put(windows::core::w!("Brightness"), 0, &v_level, 0).is_err() {
                return false;
            }

            let escaped = instance_name.replace('\\', "\\\\").replace('\'', "\\'");
            let obj_path = BSTR::from(format!("WmiMonitorBrightnessMethods.InstanceName='{escaped}'"));
            let method = BSTR::from("WmiSetBrightness");
            let mut out_params: Option<IWbemClassObject> = None;
            svc.ExecMethod(&obj_path, &method, Default::default(), None, &in_params, Some(&mut out_params), None)
                .is_ok()
        }
    }

    fn connect_wmi() -> Option<IWbemServices> {
        unsafe {
            let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
            let ns = BSTR::from(r"root\WMI");
            let svc = locator
                .ConnectServer(&ns, &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)
                .ok()?;
            let _ = windows::Win32::System::Com::CoSetProxyBlanket(
                &svc,
                10, // RPC_C_AUTHN_WINNT
                0,  // RPC_C_AUTHZ_NONE
                PCWSTR::null(),
                RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
            );
            Some(svc)
        }
    }

    // ---- DDC/CI fallback (external desktop monitors via dxva2.dll) ----
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PhysicalMonitor {
        handle: isize,
        desc: [u16; 128],
    }

    type FnGetNum = unsafe extern "system" fn(HMONITOR, *mut u32) -> BOOL;
    type FnGetPhys = unsafe extern "system" fn(HMONITOR, u32, *mut PhysicalMonitor) -> BOOL;
    type FnGetBri = unsafe extern "system" fn(isize, *mut u32, *mut u32, *mut u32) -> BOOL;
    type FnSetBri = unsafe extern "system" fn(isize, u32) -> BOOL;
    type FnDestroy = unsafe extern "system" fn(u32, *const PhysicalMonitor) -> BOOL;

    struct Dxva2 {
        _lib: HMODULE,
        get_num: FnGetNum,
        get_phys: FnGetPhys,
        get_bri: FnGetBri,
        set_bri: FnSetBri,
        destroy: FnDestroy,
    }

    impl Dxva2 {
        fn load() -> Option<Self> {
            unsafe {
                let w: Vec<u16> = OsStr::new("dxva2.dll").encode_wide().chain(Some(0)).collect();
                let lib = LoadLibraryW(PCWSTR(w.as_ptr())).ok()?;
                let p_num = GetProcAddress(lib, s!("GetNumberOfPhysicalMonitorsFromHMONITOR"))?;
                let p_phys = GetProcAddress(lib, s!("GetPhysicalMonitorsFromHMONITOR"))?;
                let p_gb = GetProcAddress(lib, s!("GetMonitorBrightness"))?;
                let p_sb = GetProcAddress(lib, s!("SetMonitorBrightness"))?;
                let p_des = GetProcAddress(lib, s!("DestroyPhysicalMonitors"))?;
                Some(Self {
                    _lib: lib,
                    get_num: std::mem::transmute(p_num),
                    get_phys: std::mem::transmute(p_phys),
                    get_bri: std::mem::transmute(p_gb),
                    set_bri: std::mem::transmute(p_sb),
                    destroy: std::mem::transmute(p_des),
                })
            }
        }

        fn read_level(&self) -> Option<u8> {
            unsafe {
                let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
                let _ = (HDC::default(), RECT::default(), LPARAM::default());
                let mut n = 0u32;
                if !(self.get_num)(hmon, &mut n).as_bool() || n == 0 {
                    return None;
                }
                let mut mons = vec![PhysicalMonitor { handle: 0, desc: [0; 128] }; n as usize];
                if !(self.get_phys)(hmon, n, mons.as_mut_ptr()).as_bool() {
                    return None;
                }
                let (mut mn, mut cur, mut mx) = (0u32, 0u32, 100u32);
                let ok = (self.get_bri)(mons[0].handle, &mut mn, &mut cur, &mut mx).as_bool();
                let _ = (self.destroy)(n, mons.as_ptr());
                if ok && mx > mn {
                    Some((((cur - mn) as f32 / (mx - mn) as f32) * 100.0).round().clamp(0.0, 100.0) as u8)
                } else {
                    None
                }
            }
        }

        fn set_level(&self, level: u8) -> bool {
            unsafe {
                let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
                let mut n = 0u32;
                if !(self.get_num)(hmon, &mut n).as_bool() || n == 0 {
                    return false;
                }
                let mut mons = vec![PhysicalMonitor { handle: 0, desc: [0; 128] }; n as usize];
                if !(self.get_phys)(hmon, n, mons.as_mut_ptr()).as_bool() {
                    return false;
                }
                let (mut mn, mut cur, mut mx) = (0u32, 0u32, 100u32);
                let ok = if (self.get_bri)(mons[0].handle, &mut mn, &mut cur, &mut mx).as_bool() && mx > mn {
                    let target = mn + (((mx - mn) as f32) * (level.min(100) as f32 / 100.0)).round() as u32;
                    (self.set_bri)(mons[0].handle, target).as_bool()
                } else {
                    false
                };
                let _ = (self.destroy)(n, mons.as_ptr());
                ok
            }
        }
    }

    pub fn run_loop(state_bg: Arc<Mutex<BrightnessState>>, rx: std::sync::mpsc::Receiver<BrightCmd>) {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _ = CoInitializeSecurity(
                None,
                -1,
                None,
                None,
                RPC_C_AUTHN_LEVEL_DEFAULT,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
                None,
            );

            let wmi = connect_wmi();
            let mut wmi_instance: Option<String> = None;
            let mut use_dxva2 = false;
            let mut dxva2: Option<Dxva2> = None;
            let mut cur_level = 70u8;

            if let Some(ref svc) = wmi {
                if let Some((inst, lvl)) = read_wmi_brightness(svc) {
                    wmi_instance = Some(inst);
                    cur_level = lvl;
                    if let Ok(mut g) = state_bg.lock() {
                        *g = BrightnessState { level: lvl, available: true };
                    }
                }
            }
            if wmi_instance.is_none() {
                dxva2 = Dxva2::load();
                if let Some(ref dx) = dxva2 {
                    if let Some(lvl) = dx.read_level() {
                        use_dxva2 = true;
                        cur_level = lvl;
                        if let Ok(mut g) = state_bg.lock() {
                            *g = BrightnessState { level: lvl, available: true };
                        }
                    }
                }
            }

            loop {
                let first_cmd = match rx.recv_timeout(Duration::from_millis(120)) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                };

                let mut poked = false;
                let mut target_set: Option<u8> = None;
                let mut process = |cmd: BrightCmd| match cmd {
                    BrightCmd::Set(v) => {
                        target_set = Some(v.min(100));
                    }
                    BrightCmd::Adjust(d) => {
                        let base = target_set.unwrap_or(cur_level) as i32;
                        target_set = Some(clamp_brightness(base + d as i32));
                    }
                    BrightCmd::Poke => {
                        poked = true;
                    }
                };
                if let Some(c) = first_cmd {
                    process(c);
                    while let Ok(c) = rx.try_recv() {
                        process(c);
                    }
                }

                if let Some(val) = target_set {
                    let ok = if let (Some(svc), Some(inst)) = (&wmi, &wmi_instance) {
                        set_wmi_brightness(svc, inst, val)
                    } else if use_dxva2 {
                        dxva2.as_ref().map(|d| d.set_level(val)).unwrap_or(false)
                    } else {
                        false
                    };
                    if ok {
                        cur_level = val;
                        if let Ok(mut g) = state_bg.lock() {
                            *g = BrightnessState { level: val, available: true };
                        }
                    }
                } else if let Some(ref svc) = wmi {
                    if wmi_instance.is_some() {
                        if let Some((inst, lvl)) = read_wmi_brightness(svc) {
                            wmi_instance = Some(inst);
                            cur_level = lvl;
                            if let Ok(mut g) = state_bg.lock() {
                                *g = BrightnessState { level: lvl, available: true };
                            }
                        }
                        if poked {
                            thread::sleep(Duration::from_millis(45));
                            if let Some((inst, lvl)) = read_wmi_brightness(svc) {
                                wmi_instance = Some(inst);
                                cur_level = lvl;
                                if let Ok(mut g) = state_bg.lock() {
                                    *g = BrightnessState { level: lvl, available: true };
                                }
                            }
                        }
                    }
                } else if use_dxva2 {
                    if let Some(ref dx) = dxva2 {
                        if let Some(lvl) = dx.read_level() {
                            cur_level = lvl;
                            if let Ok(mut g) = state_bg.lock() {
                                *g = BrightnessState { level: lvl, available: true };
                            }
                        }
                    }
                }
            }

            CoUninitialize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brightness_clamps_to_0_100() {
        assert_eq!(clamp_brightness(-15), 0);
        assert_eq!(clamp_brightness(0), 0);
        assert_eq!(clamp_brightness(73), 73);
        assert_eq!(clamp_brightness(140), 100);
        assert!(!BrightnessState::default().available);
    }
}
