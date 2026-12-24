//! Native keyboard backlight controller & Fn hotkey listener (ASUS HID `VID_0B05` `0xFF31`).
//!
//! Dynamically loads `setupapi.dll` + `hid.dll` to avoid extra Cargo dependencies. Works
//! without administrator rights:
//! - Writes ASUS HID feature report `[0x5A, 0xBA, 0xC5, 0xC4, level]` (`level` in `0..=3`)
//! - Listens passively on the `0xFF31` input pipe for Fn backlight (`0xC4`/`0xC5`) and
//!   Fn display brightness (`0x10`/`0x20`) events so the Dynamic Island HUD wakes instantly.
//! - Gracefully reports `available: false` on machines without a supported HID keyboard.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KbdBacklightState {
    pub level: u8,     // 0..=3 (Off / Low / Med / High)
    pub max_level: u8, // 3
    pub available: bool,
}

impl Default for KbdBacklightState {
    fn default() -> Self {
        Self { level: 1, max_level: 3, available: false }
    }
}

pub fn build_asus_backlight_report(level: u8, report_len: usize) -> Vec<u8> {
    let n = report_len.max(5);
    let mut buf = vec![0u8; n];
    buf[0] = 0x5A;
    buf[1] = 0xBA;
    buf[2] = 0xC5;
    buf[3] = 0xC4;
    buf[4] = level.min(3);
    buf
}

pub fn clamp_kbd_level(level: i32) -> u8 {
    level.clamp(0, 3) as u8
}

#[derive(Clone, Copy, Debug)]
enum KbdCmd {
    Set(u8),
}

pub struct KbdBacklightService {
    state: Arc<Mutex<KbdBacklightState>>,
    tx: Sender<KbdCmd>,
    bright_bump: Arc<AtomicBool>,
    kbd_bump: Arc<AtomicBool>,
}

impl KbdBacklightService {
    pub fn start() -> Self {
        let state = Arc::new(Mutex::new(KbdBacklightState::default()));
        let bright_bump = Arc::new(AtomicBool::new(false));
        let kbd_bump = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel::<KbdCmd>();

        #[cfg(windows)]
        {
            let st_bg = state.clone();
            let bb = bright_bump.clone();
            let kb = kbd_bump.clone();
            thread::spawn(move || win_hid::run_hid_service(st_bg, rx, bb, kb));
        }
        #[cfg(not(windows))]
        {
            let _ = rx;
        }

        Self { state, tx, bright_bump, kbd_bump }
    }

    pub fn state(&self) -> KbdBacklightState {
        self.state.lock().map(|g| *g).unwrap_or_default()
    }

    pub fn set_level(&self, level: u8) {
        let lv = level.min(3);
        if let Ok(mut g) = self.state.lock() {
            g.level = lv;
        }
        self.kbd_bump.store(true, Ordering::Relaxed);
        let _ = self.tx.send(KbdCmd::Set(lv));
    }

    #[allow(dead_code)]
    pub fn step(&self, delta: i8) {
        let cur = self.state().level as i32;
        self.set_level(clamp_kbd_level(cur + delta as i32));
    }

    /// Returns `true` once if an Fn display-brightness key was seen on the ASUS HID pipe.
    pub fn take_external_brightness_event(&self) -> bool {
        self.bright_bump.swap(false, Ordering::Relaxed)
    }

    /// Returns `true` once if a keyboard-backlight level change occurred (Fn key or click).
    pub fn take_kbd_event(&self) -> bool {
        self.kbd_bump.swap(false, Ordering::Relaxed)
    }
}

#[cfg(windows)]
mod win_hid {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
    use windows::core::BOOL;
    use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile};
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::core::{GUID, PCWSTR, s};

    #[repr(C)]
    struct SpDeviceInterfaceData {
        cb_size: u32,
        interface_class_guid: GUID,
        flags: u32,
        reserved: usize,
    }

    #[repr(C)]
    struct HiddAttributes {
        size: u32,
        vendor_id: u16,
        product_id: u16,
        version_number: u16,
    }

    #[repr(C)]
    struct HidpCaps {
        usage: u16,
        usage_page: u16,
        input_report_byte_length: u16,
        output_report_byte_length: u16,
        feature_report_byte_length: u16,
        reserved: [u16; 17],
        rest: [u16; 10],
    }

    type FnGetHidGuid = unsafe extern "system" fn(*mut GUID);
    type FnGetClassDevsW = unsafe extern "system" fn(*const GUID, PCWSTR, isize, u32) -> isize;
    type FnEnumIf = unsafe extern "system" fn(isize, *const (), *const GUID, u32, *mut SpDeviceInterfaceData) -> BOOL;
    type FnGetIfDetailW = unsafe extern "system" fn(isize, *mut SpDeviceInterfaceData, *mut u8, u32, *mut u32, *mut ()) -> BOOL;
    type FnDestroyInfo = unsafe extern "system" fn(isize) -> BOOL;
    type FnGetAttrs = unsafe extern "system" fn(HANDLE, *mut HiddAttributes) -> BOOL;
    type FnGetPreparsed = unsafe extern "system" fn(HANDLE, *mut isize) -> BOOL;
    type FnFreePreparsed = unsafe extern "system" fn(isize) -> BOOL;
    type FnGetCaps = unsafe extern "system" fn(isize, *mut HidpCaps) -> i32;
    type FnSetFeature = unsafe extern "system" fn(HANDLE, *const u8, u32) -> BOOL;

    const DIGCF_PRESENT: u32 = 0x02;
    const DIGCF_DEVICEINTERFACE: u32 = 0x10;
    const HIDP_STATUS_SUCCESS: i32 = 0x0011_0000;
    const ASUS_VID: u16 = 0x0B05;
    const ASUS_USAGE_PAGE: u16 = 0xFF31;

    struct FoundDevice {
        path: Vec<u16>,
        feature_len: usize,
        input_len: usize,
    }

    unsafe fn find_asus_hid() -> Option<FoundDevice> {
        unsafe {
            let setup_name: Vec<u16> = OsStr::new("setupapi.dll").encode_wide().chain(Some(0)).collect();
            let hid_name: Vec<u16> = OsStr::new("hid.dll").encode_wide().chain(Some(0)).collect();
            let lib_setup = LoadLibraryW(PCWSTR(setup_name.as_ptr())).ok()?;
            let lib_hid = LoadLibraryW(PCWSTR(hid_name.as_ptr())).ok()?;

            let get_guid: FnGetHidGuid = std::mem::transmute(GetProcAddress(lib_hid, s!("HidD_GetHidGuid"))?);
            let get_devs: FnGetClassDevsW = std::mem::transmute(GetProcAddress(lib_setup, s!("SetupDiGetClassDevsW"))?);
            let enum_if: FnEnumIf = std::mem::transmute(GetProcAddress(lib_setup, s!("SetupDiEnumDeviceInterfaces"))?);
            let get_detail: FnGetIfDetailW = std::mem::transmute(GetProcAddress(lib_setup, s!("SetupDiGetDeviceInterfaceDetailW"))?);
            let destroy: FnDestroyInfo = std::mem::transmute(GetProcAddress(lib_setup, s!("SetupDiDestroyDeviceInfoList"))?);
            let get_attrs: FnGetAttrs = std::mem::transmute(GetProcAddress(lib_hid, s!("HidD_GetAttributes"))?);
            let get_pp: FnGetPreparsed = std::mem::transmute(GetProcAddress(lib_hid, s!("HidD_GetPreparsedData"))?);
            let free_pp: FnFreePreparsed = std::mem::transmute(GetProcAddress(lib_hid, s!("HidD_FreePreparsedData"))?);
            let get_caps: FnGetCaps = std::mem::transmute(GetProcAddress(lib_hid, s!("HidP_GetCaps"))?);

            let mut guid = GUID::zeroed();
            get_guid(&mut guid);
            let info = get_devs(&guid, PCWSTR::null(), 0, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
            if info == 0 || info == -1 {
                return None;
            }

            let mut found = None;
            let mut idx = 0u32;
            loop {
                let mut ifd = SpDeviceInterfaceData {
                    cb_size: std::mem::size_of::<SpDeviceInterfaceData>() as u32,
                    interface_class_guid: GUID::zeroed(),
                    flags: 0,
                    reserved: 0,
                };
                if !enum_if(info, std::ptr::null(), &guid, idx, &mut ifd).as_bool() {
                    break;
                }
                idx += 1;

                let mut req = 0u32;
                let _ = get_detail(info, &mut ifd, std::ptr::null_mut(), 0, &mut req, std::ptr::null_mut());
                if req < 8 || req > 4096 {
                    continue;
                }
                let mut buf = vec![0u8; req as usize];
                // SP_DEVICE_INTERFACE_DETAIL_DATA_W.cbSize is 8 on 64-bit Windows, 6 on 32-bit
                let cb = if cfg!(target_pointer_width = "64") { 8u32 } else { 6u32 };
                buf[0..4].copy_from_slice(&cb.to_ne_bytes());
                if !get_detail(info, &mut ifd, buf.as_mut_ptr(), req, std::ptr::null_mut(), std::ptr::null_mut()).as_bool() {
                    continue;
                }
                let path_u16: Vec<u16> = buf[4..]
                    .chunks_exact(2)
                    .map(|c| u16::from_ne_bytes([c[0], c[1]]))
                    .collect();

                let Ok(h) = CreateFileW(
                    PCWSTR(path_u16.as_ptr()),
                    0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    Default::default(),
                    None,
                ) else {
                    continue;
                };
                if h == INVALID_HANDLE_VALUE {
                    continue;
                }

                let mut attrs = HiddAttributes {
                    size: std::mem::size_of::<HiddAttributes>() as u32,
                    vendor_id: 0,
                    product_id: 0,
                    version_number: 0,
                };
                let vid_ok = get_attrs(h, &mut attrs).as_bool() && attrs.vendor_id == ASUS_VID;
                if vid_ok {
                    let mut pp = 0isize;
                    if get_pp(h, &mut pp).as_bool() && pp != 0 {
                        let mut caps: HidpCaps = std::mem::zeroed();
                        if get_caps(pp, &mut caps) == HIDP_STATUS_SUCCESS && caps.usage_page == ASUS_USAGE_PAGE {
                            let _ = free_pp(pp);
                            let _ = CloseHandle(h);
                            found = Some(FoundDevice {
                                path: path_u16,
                                feature_len: (caps.feature_report_byte_length as usize).max(16),
                                input_len: (caps.input_report_byte_length as usize).max(16),
                            });
                            break;
                        }
                        let _ = free_pp(pp);
                    }
                }
                let _ = CloseHandle(h);
            }

            let _ = destroy(info);
            found
        }
    }

    pub fn run_hid_service(
        state_bg: Arc<Mutex<KbdBacklightState>>,
        rx: std::sync::mpsc::Receiver<KbdCmd>,
        bright_bump: Arc<AtomicBool>,
        kbd_bump: Arc<AtomicBool>,
    ) {
        let Some(dev) = (unsafe { find_asus_hid() }) else {
            return;
        };

        let hid_name: Vec<u16> = OsStr::new("hid.dll").encode_wide().chain(Some(0)).collect();
        let set_feature: Option<FnSetFeature> = unsafe {
            LoadLibraryW(PCWSTR(hid_name.as_ptr()))
                .ok()
                .and_then(|lib| GetProcAddress(lib, s!("HidD_SetFeature")))
                .map(|f| std::mem::transmute(f))
        };
        let Some(set_feat) = set_feature else {
            return;
        };

        let path_for_read = dev.path.clone();
        let input_len = dev.input_len;
        let feature_len = dev.feature_len;
        let st_read = state_bg.clone();

        // Mark keyboard backlight as available on this ASUS device
        if let Ok(mut g) = state_bg.lock() {
            g.available = true;
        }

        // Passive Fn hotkey reader thread (kbd backlight 0xC4/0xC5 & display brightness 0x10/0x20)
        thread::spawn(move || unsafe {
            let Ok(hr) = CreateFileW(
                PCWSTR(path_for_read.as_ptr()),
                GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                Default::default(),
                None,
            ) else {
                return;
            };
            if hr == INVALID_HANDLE_VALUE {
                return;
            }
            let mut buf = vec![0u8; input_len];
            loop {
                let mut read = 0u32;
                let ok = ReadFile(hr, Some(&mut buf), Some(&mut read), None);
                if ok.is_err() || read < 2 {
                    std::thread::sleep(std::time::Duration::from_millis(80));
                    continue;
                }
                if buf[0] == 0x5A {
                    match buf[1] {
                        0xC4 => {
                            if let Ok(mut g) = st_read.lock() {
                                g.level = (g.level + 1).min(3);
                                g.available = true;
                            }
                            kbd_bump.store(true, Ordering::Relaxed);
                        }
                        0xC5 => {
                            if let Ok(mut g) = st_read.lock() {
                                g.level = g.level.saturating_sub(1);
                                g.available = true;
                            }
                            kbd_bump.store(true, Ordering::Relaxed);
                        }
                        0x10 | 0x20 => {
                            bright_bump.store(true, Ordering::Relaxed);
                        }
                        _ => {}
                    }
                }
            }
        });

        // Writer loop for UI clicks
        while let Ok(cmd) = rx.recv() {
            match cmd {
                KbdCmd::Set(lv) => unsafe {
                    let Ok(hw) = CreateFileW(
                        PCWSTR(dev.path.as_ptr()),
                        GENERIC_READ.0 | GENERIC_WRITE.0,
                        FILE_SHARE_READ | FILE_SHARE_WRITE,
                        None,
                        OPEN_EXISTING,
                        Default::default(),
                        None,
                    ) else {
                        continue;
                    };
                    if hw != INVALID_HANDLE_VALUE {
                        let pkt = build_asus_backlight_report(lv, feature_len);
                        let _ = set_feat(hw, pkt.as_ptr(), pkt.len() as u32);
                        let _ = CloseHandle(hw);
                    }
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asus_backlight_packet_and_clamping() {
        let pkt = build_asus_backlight_report(2, 16);
        assert_eq!(pkt.len(), 16);
        assert_eq!(&pkt[..5], &[0x5A, 0xBA, 0xC5, 0xC4, 2]);
        let pkt_hi = build_asus_backlight_report(9, 16);
        assert_eq!(pkt_hi[4], 3);
        assert_eq!(clamp_kbd_level(-1), 0);
        assert_eq!(clamp_kbd_level(5), 3);
    }
}
