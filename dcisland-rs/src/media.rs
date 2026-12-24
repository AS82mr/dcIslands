//! Native Windows SMTC (System Media Transport Controls) live media engine.
//!
//! Fetches active track title, artist, album, app name, playback state, smooth extrapolated
//! timeline position, album cover PNG (cached under `%TEMP%\dcisland_art`), and dominant
//! vibrant accent color directly from Spotify, Apple Music, Chrome, Edge, YouTube Music, VLC.

use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::{DataReader, InputStreamOptions};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

use crate::updater;

#[derive(Clone, Debug)]
pub struct MediaSnapshot {
    pub has_media: bool,
    pub is_playing: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub app_name: String,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub timeline_anchor: Instant,
    pub art_path: Option<PathBuf>,
    pub accent_rgb: u32,
}

impl Default for MediaSnapshot {
    fn default() -> Self {
        Self {
            has_media: false,
            is_playing: false,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            app_name: String::new(),
            position_secs: 0.0,
            duration_secs: 0.0,
            timeline_anchor: Instant::now(),
            art_path: None,
            accent_rgb: 0x00B7C3,
        }
    }
}

impl PartialEq for MediaSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.has_media == other.has_media
            && self.is_playing == other.is_playing
            && self.title == other.title
            && self.artist == other.artist
            && self.album == other.album
            && self.app_name == other.app_name
            && (self.position_secs - other.position_secs).abs() < 0.25
            && (self.duration_secs - other.duration_secs).abs() < 0.25
            && self.art_path == other.art_path
            && self.accent_rgb == other.accent_rgb
    }
}

impl MediaSnapshot {
    /// Smoothly extrapolates current playback position at 240 Hz between SMTC polls.
    pub fn live_position_secs(&self, now: Instant) -> f64 {
        if !self.has_media {
            return 0.0;
        }
        let base = if self.is_playing {
            self.position_secs + now.saturating_duration_since(self.timeline_anchor).as_secs_f64()
        } else {
            self.position_secs
        };
        if self.duration_secs > 0.5 {
            base.clamp(0.0, self.duration_secs)
        } else {
            base.max(0.0)
        }
    }

    pub fn live_progress(&self, now: Instant) -> f32 {
        if self.duration_secs > 0.5 {
            (self.live_position_secs(now) / self.duration_secs).clamp(0.0, 1.0) as f32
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
    Seek(f64),
    Poke,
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
                let first_cmd = match rx.recv_timeout(Duration::from_millis(120)) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                };

                if let Some(ref m) = mgr {
                    let mut did_cmd = false;
                    let mut did_seek = false;
                    let mut run_cmd = |cmd: MediaCmd| {
                        if matches!(cmd, MediaCmd::Poke) {
                            did_cmd = true;
                            return;
                        }
                        if let Some(sess) = pick_session(m) {
                            did_cmd = true;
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
                                MediaCmd::Seek(secs) => {
                                    did_seek = true;
                                    let ticks = (secs.max(0.0) * 10_000_000.0).round() as i64;
                                    let _ = sess.TryChangePlaybackPositionAsync(ticks).and_then(|op| op.join());
                                }
                                MediaCmd::Poke => {}
                            }
                        }
                    };
                    if let Some(c) = first_cmd {
                        run_cmd(c);
                        while let Ok(c) = rx.try_recv() {
                            run_cmd(c);
                        }
                    }

                    if did_seek {
                        thread::sleep(Duration::from_millis(90));
                    } else if did_cmd {
                        thread::sleep(Duration::from_millis(45));
                    }

                    let next = read_snapshot(m, &mut last_art_key, &mut last_art_path, &mut last_accent);
                    if let Ok(mut guard) = state_bg.lock() {
                        *guard = next;
                    }
                }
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

    pub fn poke(&self) {
        let _ = self.tx.send(MediaCmd::Poke);
    }
}

fn pick_session(
    mgr: &GlobalSystemMediaTransportControlsSessionManager,
) -> Option<windows::Media::Control::GlobalSystemMediaTransportControlsSession> {
    if let Ok(cur) = mgr.GetCurrentSession() {
        return Some(cur);
    }
    let list = mgr.GetSessions().ok()?;
    let count = list.Size().ok()?;
    for i in 0..count {
        if let Ok(s) = list.GetAt(i) {
            if let Ok(pi) = s.GetPlaybackInfo() {
                if let Ok(st) = pi.PlaybackStatus() {
                    if st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing {
                        return Some(s);
                    }
                }
            }
        }
    }
    if count > 0 { list.GetAt(0).ok() } else { None }
}

fn prettify_app(aumid: &str) -> String {
    let low = aumid.to_ascii_lowercase();
    if low.contains("spotify") { "Spotify".into() }
    else if low.contains("chrome") { "Chrome".into() }
    else if low.contains("msedge") || low.contains("edge") { "Edge".into() }
    else if low.contains("firefox") { "Firefox".into() }
    else if low.contains("applemusic") || low.contains("itunes") { "Apple Music".into() }
    else if low.contains("vlc") { "VLC".into() }
    else if low.contains("foobar") { "foobar2000".into() }
    else if low.contains("tidal") { "TIDAL".into() }
    else if low.contains("zune") || low.contains("mediaplayer") { "Media Player".into() }
    else {
        let base = aumid.split('!').next().unwrap_or(aumid);
        let stem = base.trim_end_matches(".exe").trim_end_matches(".EXE");
        let last = stem.rsplit('.').next().unwrap_or(stem);
        if last.is_empty() { "Media".into() } else { last.into() }
    }
}

fn dominant_accent_from_bytes(bytes: &[u8]) -> u32 {
    let Ok(img) = image::load_from_memory(bytes) else {
        return 0x00B7C3;
    };
    let small = img.resize_exact(16, 16, image::imageops::FilterType::Triangle).to_rgba8();
    let mut best_score = -1.0f32;
    let mut best_rgb = 0x00B7C3u32;
    let mut sr = 0u64;
    let mut sg = 0u64;
    let mut sb = 0u64;
    let mut cnt = 0u64;
    for px in small.pixels() {
        let (r, g, b) = (px[0] as f32, px[1] as f32, px[2] as f32);
        let mx = r.max(g).max(b);
        let mn = r.min(g).min(b);
        let sat = if mx > 1.0 { (mx - mn) / mx } else { 0.0 };
        let lum = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0;
        sr += px[0] as u64;
        sg += px[1] as u64;
        sb += px[2] as u64;
        cnt += 1;
        if lum > 0.22 && lum < 0.85 {
            let score = sat * (1.0 - (lum - 0.55).abs());
            if score > best_score {
                best_score = score;
                best_rgb = ((px[0] as u32) << 16) | ((px[1] as u32) << 8) | (px[2] as u32);
            }
        }
    }
    let picked = if best_score > 0.18 {
        best_rgb
    } else if cnt > 0 {
        (((sr / cnt) as u32) << 16) | (((sg / cnt) as u32) << 8) | ((sb / cnt) as u32)
    } else {
        0x00B7C3
    };
    ensure_oled_contrast(picked)
}

/// Keeps album-art accents crisp & legible on pure `#000000` OLED surfaces.
/// Very dark / monochrome covers lift smoothly to crisp silver-white (`>= 135` luminance)
/// so the Play button, progress bar, and app badge never blend into black.
pub fn ensure_oled_contrast(rgb_hex: u32) -> u32 {
    let r = ((rgb_hex >> 16) & 0xFF) as f32;
    let g = ((rgb_hex >> 8) & 0xFF) as f32;
    let b = (rgb_hex & 0xFF) as f32;
    let lum = 0.299 * r + 0.587 * g + 0.114 * b;
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let sat = if mx > 1.0 { (mx - mn) / mx } else { 0.0 };
    if lum >= 122.0 {
        return rgb_hex;
    }
    if sat < 0.18 {
        return 0xE2E8F0;
    }
    let scale = (148.0 / lum.max(18.0)).clamp(1.15, 4.5);
    let nr = (r * scale).round().clamp(0.0, 255.0) as u32;
    let ng = (g * scale).round().clamp(0.0, 255.0) as u32;
    let nb = (b * scale).round().clamp(0.0, 255.0) as u32;
    (nr << 16) | (ng << 8) | nb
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
        timeline_anchor: Instant::now(),
        art_path: last_art_path.clone(),
        accent_rgb: *last_accent,
    }
}
