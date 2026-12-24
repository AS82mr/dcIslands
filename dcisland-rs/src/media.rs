//! Native Windows SMTC (System Media Transport Controls) live media engine.
//!
//! Fetches active track title, artist, album, app name, playback state, progress timeline,
//! album cover PNG (cached under `%TEMP%\dcisland_art`), and dominant vibrant accent color
//! directly from Spotify, Apple Music, Chrome, Edge, YouTube Music, VLC, and more.

use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::{DataReader, InputStreamOptions};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

use crate::updater;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaSnapshot {
    pub has_media: bool,
    pub is_playing: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub app_name: String,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub art_path: Option<PathBuf>,
    pub accent_rgb: u32,
}

impl MediaSnapshot {
    pub fn progress(&self) -> f32 {
        if self.duration_secs > 0.5 {
            (self.position_secs / self.duration_secs).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum MediaCmd {
    TogglePlayPause,
    Next,
    Previous,
}

pub struct MediaService {
    state: Arc<Mutex<MediaSnapshot>>,
    tx: Sender<MediaCmd>,
}

impl MediaService {
    pub fn start() -> Self {
        let state = Arc::new(Mutex::new(MediaSnapshot::default()));
        let state_bg = state.clone();
        let (tx, rx) = channel::<MediaCmd>();

        thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let mut last_art_key = String::new();
            let mut last_art_path: Option<PathBuf> = None;
            let mut last_accent: u32 = 0x00B7C3;

            let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .ok()
                .and_then(|op| op.join().ok());

            loop {
                // Drain pending media transport controls immediately
                if let Some(ref m) = mgr {
                    while let Ok(cmd) = rx.try_recv() {
                        if let Some(sess) = pick_session(m) {
                            match cmd {
                                MediaCmd::TogglePlayPause => {
                                    let _ = sess.TryTogglePlayPauseAsync().and_then(|op| op.join());
                                }
                                MediaCmd::Next => {
                                    let _ = sess.TrySkipNextAsync().and_then(|op| op.join());
                                }
                                MediaCmd::Previous => {
                                    let _ = sess.TrySkipPreviousAsync().and_then(|op| op.join());
                                }
                            }
                        }
                    }

                    let next = read_snapshot(m, &mut last_art_key, &mut last_art_path, &mut last_accent);
                    if let Ok(mut guard) = state_bg.lock() {
                        *guard = next;
                    }
                }
                thread::sleep(Duration::from_millis(350));
            }
            #[allow(unreachable_code)]
            unsafe {
                CoUninitialize();
            }
        });

        Self { state, tx }
    }

    pub fn snapshot(&self) -> MediaSnapshot {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn send(&self, cmd: MediaCmd) {
        let _ = self.tx.send(cmd);
    }
}

fn pick_session(mgr: &GlobalSystemMediaTransportControlsSessionManager) -> Option<windows::Media::Control::GlobalSystemMediaTransportControlsSession> {
    if let Ok(cur) = mgr.GetCurrentSession() {
        let playing = cur
            .GetPlaybackInfo()
            .ok()
            .and_then(|pi| pi.PlaybackStatus().ok())
            .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
            .unwrap_or(false);
        if playing {
            return Some(cur);
        }
        // Fallback: if another session is actively playing, prefer it
        if let Ok(list) = mgr.GetSessions() {
            if let Ok(n) = list.Size() {
                for i in 0..n {
                    if let Ok(s) = list.GetAt(i) {
                        let is_p = s
                            .GetPlaybackInfo()
                            .ok()
                            .and_then(|pi| pi.PlaybackStatus().ok())
                            .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
                            .unwrap_or(false);
                        if is_p {
                            return Some(s);
                        }
                    }
                }
            }
        }
        return Some(cur);
    }
    None
}

fn prettify_app(aumid: &str) -> String {
    let low = aumid.to_ascii_lowercase();
    if low.contains("spotify") { return "Spotify".into(); }
    if low.contains("apple") || low.contains("music") && low.contains("zune") { return "Apple Music".into(); }
    if low.contains("chrome") { return "Chrome".into(); }
    if low.contains("msedge") || low.contains("edge") { return "Edge".into(); }
    if low.contains("firefox") { return "Firefox".into(); }
    if low.contains("brave") { return "Brave".into(); }
    if low.contains("vlc") { return "VLC".into(); }
    if low.contains("tidal") { return "TIDAL".into(); }
    if low.contains("deezer") { return "Deezer".into(); }
    if low.contains("discord") { return "Discord".into(); }
    let base = aumid.rsplit(['\\', '/']).next().unwrap_or(aumid);
    base.split(['!', '.']).next().unwrap_or("Media").to_string()
}

fn dominant_accent_from_bytes(bytes: &[u8]) -> u32 {
    let Ok(img) = image::load_from_memory(bytes) else {
        return 0x00B7C3;
    };
    let small = img.thumbnail(32, 32).to_rgb8();
    let mut best_score = -1.0f32;
    let mut best_rgb = 0x00B7C3u32;
    let (mut sr, mut sg, mut sb, mut cnt) = (0u64, 0u64, 0u64, 0u64);

    for px in small.pixels() {
        let (r, g, b) = (px[0] as f32, px[1] as f32, px[2] as f32);
        sr += px[0] as u64;
        sg += px[1] as u64;
        sb += px[2] as u64;
        cnt += 1;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let sat = if max > 1.0 { (max - min) / max } else { 0.0 };
        let lum = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0;
        // Prefer crisp vibrant mid-bright hues that pop beautifully on dark obsidian islands
        if lum > 0.22 && lum < 0.88 && sat > 0.28 {
            let score = sat * (1.0 - (lum - 0.56).abs());
            if score > best_score {
                best_score = score;
                best_rgb = ((px[0] as u32) << 16) | ((px[1] as u32) << 8) | (px[2] as u32);
            }
        }
    }
    if best_score > 0.0 {
        best_rgb
    } else if cnt > 0 {
        (((sr / cnt) as u32) << 16) | (((sg / cnt) as u32) << 8) | ((sb / cnt) as u32)
    } else {
        0x00B7C3
    }
}

fn read_thumbnail_bytes(props: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties) -> Option<Vec<u8>> {
    let thumb = props.Thumbnail().ok()?;
    let stream = thumb.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > 8 * 1024 * 1024 {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    let _ = reader.SetInputStreamOptions(InputStreamOptions::Partial);
    let loaded = reader.LoadAsync(size as u32).ok()?.join().ok()?;
    let mut buf = vec![0u8; loaded as usize];
    if reader.ReadBytes(&mut buf).is_ok() && !buf.is_empty() {
        Some(buf)
    } else {
        None
    }
}

fn read_snapshot(
    mgr: &GlobalSystemMediaTransportControlsSessionManager,
    last_art_key: &mut String,
    last_art_path: &mut Option<PathBuf>,
    last_accent: &mut u32,
) -> MediaSnapshot {
    let Some(sess) = pick_session(mgr) else {
        return MediaSnapshot::default();
    };
    let app_id = sess.SourceAppUserModelId().map(|s| s.to_string_lossy()).unwrap_or_default();
    let is_playing = sess
        .GetPlaybackInfo()
        .ok()
        .and_then(|pi| pi.PlaybackStatus().ok())
        .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
        .unwrap_or(false);

    let props = match sess.TryGetMediaPropertiesAsync().ok().and_then(|op| op.join().ok()) {
        Some(p) => p,
        None => return MediaSnapshot::default(),
    };

    let title = props.Title().map(|s| s.to_string_lossy()).unwrap_or_default().trim().to_string();
    let artist = props.Artist().map(|s| s.to_string_lossy()).unwrap_or_default().trim().to_string();
    let album = props.AlbumTitle().map(|s| s.to_string_lossy()).unwrap_or_default().trim().to_string();
    if title.is_empty() && artist.is_empty() {
        return MediaSnapshot::default();
    }

    let (pos_s, dur_s) = sess
        .GetTimelineProperties()
        .ok()
        .map(|tl| {
            let start = tl.StartTime().map(|t| t.Duration as f64 / 10_000_000.0).unwrap_or(0.0);
            let end = tl.EndTime().map(|t| t.Duration as f64 / 10_000_000.0).unwrap_or(0.0);
            let pos = tl.Position().map(|t| t.Duration as f64 / 10_000_000.0).unwrap_or(0.0);
            ((pos - start).max(0.0), (end - start).max(0.0))
        })
        .unwrap_or((0.0, 0.0));

    let art_key = format!("{app_id}|{title}|{artist}|{album}");
    if art_key != *last_art_key {
        *last_art_key = art_key.clone();
        *last_art_path = None;
        *last_accent = 0x00B7C3;
        if let Some(bytes) = read_thumbnail_bytes(&props) {
            *last_accent = dominant_accent_from_bytes(&bytes);
            if let Ok(img) = image::load_from_memory(&bytes) {
                let art_dir = std::env::temp_dir().join("dcisland_art");
                let _ = fs::create_dir_all(&art_dir);
                let hash = &updater::sha256_bytes(art_key.as_bytes())[..12];
                let out_path = art_dir.join(format!("{hash}.png"));
                let sq = img.resize_to_fill(160, 160, image::imageops::FilterType::Triangle);
                if sq.save(&out_path).is_ok() {
                    *last_art_path = Some(out_path);
                }
            }
        }
    }

    MediaSnapshot {
        has_media: true,
        is_playing,
        title,
        artist,
        album,
        app_name: prettify_app(&app_id),
        position_secs: pos_s,
        duration_secs: dur_s,
        art_path: last_art_path.clone(),
        accent_rgb: *last_accent,
    }
}
