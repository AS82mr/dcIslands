//! Native Windows Core Audio master volume monitor & controller (`IAudioEndpointVolume`).
//!
//! Prefers the **`eMultimedia`** render endpoint (matching Windows shell/taskbar volume mixer
//! and hardware volume keys) with fallback to `eConsole`, re-acquires automatically when the
//! default output device changes (e.g. headphones/Bluetooth), and wakes immediately on `poke()`.

use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eMultimedia, eRender};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioState {
    pub volume: f32, // 0.0..=1.0
    pub muted: bool,
    pub available: bool,
}

impl Default for AudioState {
    fn default() -> Self {
        Self { volume: 0.5, muted: false, available: false }
    }
}

#[derive(Clone, Copy, Debug)]
enum AudioCmd {
    SetVolume(f32),
    Adjust(f32),
    #[allow(dead_code)]
    ToggleMute,
    Poke,
}

pub struct AudioService {
    state: Arc<Mutex<AudioState>>,
    tx: Sender<AudioCmd>,
}

impl AudioService {
    pub fn start() -> Self {
        let state = Arc::new(Mutex::new(AudioState::default()));
        let state_bg = state.clone();
        let (tx, rx) = channel::<AudioCmd>();

        thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let mut ep = acquire_endpoint();
            let mut last_dev_id = current_endpoint_id().unwrap_or_default();
            let mut last_dev_check = Instant::now();

            // Perform immediate initial read so UI starts synced to real volume.
            if let Some(ref vol) = ep {
                read_into_state(vol, &state_bg);
            }

            loop {
                let first_cmd = match rx.recv_timeout(Duration::from_millis(25)) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                };

                // Periodically check if default output device changed (speakers ↔ headphones ↔ BT).
                if ep.is_none() || last_dev_check.elapsed() >= Duration::from_millis(1500) {
                    last_dev_check = Instant::now();
                    let cur_id = current_endpoint_id().unwrap_or_default();
                    if ep.is_none() || (!cur_id.is_empty() && cur_id != last_dev_id) {
                        last_dev_id = cur_id;
                        ep = acquire_endpoint();
                    }
                }

                if let Some(ref vol) = ep {
                    let mut poked = false;
                    let mut apply = |cmd: AudioCmd| match cmd {
                        AudioCmd::SetVolume(v) => {
                            let clamped = v.clamp(0.0, 1.0);
                            let _ = vol.SetMasterVolumeLevelScalar(clamped, std::ptr::null());
                            if clamped > 0.01 {
                                let _ = vol.SetMute(false, std::ptr::null());
                            }
                        }
                        AudioCmd::Adjust(delta) => {
                            let cur = vol.GetMasterVolumeLevelScalar().unwrap_or(0.5);
                            let next = (cur + delta).clamp(0.0, 1.0);
                            let _ = vol.SetMasterVolumeLevelScalar(next, std::ptr::null());
                            if delta > 0.0 && next > 0.01 {
                                let _ = vol.SetMute(false, std::ptr::null());
                            }
                        }
                        AudioCmd::ToggleMute => {
                            let m = vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                            let _ = vol.SetMute(!m, std::ptr::null());
                        }
                        AudioCmd::Poke => {
                            poked = true;
                        }
                    };
                    if let Some(c) = first_cmd {
                        apply(c);
                        while let Ok(c) = rx.try_recv() {
                            apply(c);
                        }
                    }

                    if !read_into_state(vol, &state_bg) {
                        ep = None;
                    } else if poked {
                        // Windows applies hardware volume key step ~15-35ms after WM_KEYDOWN;
                        // re-sample shortly after so the HUD catches the exact new level immediately.
                        thread::sleep(Duration::from_millis(28));
                        if !read_into_state(vol, &state_bg) {
                            ep = None;
                        }
                    }
                }
            }
            CoUninitialize();
        });

        Self { state, tx }
    }

    pub fn state(&self) -> AudioState {
        self.state.lock().map(|g| *g).unwrap_or_default()
    }

    pub fn set_volume(&self, v: f32) {
        let _ = self.tx.send(AudioCmd::SetVolume(v.clamp(0.0, 1.0)));
    }

    pub fn adjust(&self, delta: f32) {
        let _ = self.tx.send(AudioCmd::Adjust(delta));
    }

    #[allow(dead_code)]
    pub fn toggle_mute(&self) {
        let _ = self.tx.send(AudioCmd::ToggleMute);
    }

    pub fn poke(&self) {
        let _ = self.tx.send(AudioCmd::Poke);
    }
}

unsafe fn read_into_state(vol: &IAudioEndpointVolume, state: &Arc<Mutex<AudioState>>) -> bool {
    unsafe {
        match (vol.GetMasterVolumeLevelScalar(), vol.GetMute()) {
            (Ok(v), Ok(m)) => {
                if let Ok(mut g) = state.lock() {
                    *g = AudioState {
                        volume: v.clamp(0.0, 1.0),
                        muted: m.as_bool(),
                        available: true,
                    };
                }
                true
            }
            _ => false,
        }
    }
}

unsafe fn current_endpoint_id() -> Option<String> {
    unsafe {
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .or_else(|_| enumerator.GetDefaultAudioEndpoint(eRender, eConsole))
            .ok()?;
        let pw = device.GetId().ok()?;
        let s = pw.to_string().ok();
        CoTaskMemFree(Some(pw.0 as *const _));
        s
    }
}

unsafe fn acquire_endpoint() -> Option<IAudioEndpointVolume> {
    unsafe {
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .or_else(|_| enumerator.GetDefaultAudioEndpoint(eRender, eConsole))
            .ok()?;
        device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
    }
}
