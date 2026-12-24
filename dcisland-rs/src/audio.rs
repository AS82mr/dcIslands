//! Native Windows Core Audio master volume monitor & controller (`IAudioEndpointVolume`).

use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};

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
    ToggleMute,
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

            loop {
                if ep.is_none() {
                    ep = acquire_endpoint();
                }

                if let Some(ref vol) = ep {
                    while let Ok(cmd) = rx.try_recv() {
                        match cmd {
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
                        }
                    }

                    match (vol.GetMasterVolumeLevelScalar(), vol.GetMute()) {
                        (Ok(v), Ok(m)) => {
                            if let Ok(mut g) = state_bg.lock() {
                                *g = AudioState {
                                    volume: v.clamp(0.0, 1.0),
                                    muted: m.as_bool(),
                                    available: true,
                                };
                            }
                        }
                        _ => {
                            // Default audio device may have changed (e.g., plugged in headphones)
                            ep = None;
                        }
                    }
                }
                thread::sleep(Duration::from_millis(55));
            }
            #[allow(unreachable_code)]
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

    pub fn toggle_mute(&self) {
        let _ = self.tx.send(AudioCmd::ToggleMute);
    }
}

unsafe fn acquire_endpoint() -> Option<IAudioEndpointVolume> {
    unsafe {
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
    }
}
