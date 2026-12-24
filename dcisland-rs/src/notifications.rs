//! Zero-dependency Windows 11 notification listener using built-in `winsqlite3.dll`.
//!
//! Works completely unpackaged (no MSIX sparse package needed!) by snapshotting
//! `%LOCALAPPDATA%\Microsoft\Windows\Notifications\wpndatabase.db` (+ WAL/SHM) to a
//! private temp folder whenever its mtime updates, querying toast payloads, and
//! parsing `<text>` nodes cleanly.

use std::ffi::{CStr, CString, OsStr, c_char, c_int, c_void};
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{PCSTR, PCWSTR};

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_OPEN_READONLY: c_int = 1;

type FnOpenV2 = unsafe extern "C" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int;
type FnClose = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnPrepareV2 = unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char) -> c_int;
type FnStep = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnFinalize = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnColInt64 = unsafe extern "C" fn(*mut c_void, c_int) -> i64;
type FnColText = unsafe extern "C" fn(*mut c_void, c_int) -> *const c_char;

struct WinSqlite {
    open_v2: FnOpenV2,
    close: FnClose,
    prepare_v2: FnPrepareV2,
    step: FnStep,
    finalize: FnFinalize,
    col_int64: FnColInt64,
    col_text: FnColText,
}

impl WinSqlite {
    fn load() -> Option<Self> {
        let dll: Vec<u16> = OsStr::new(r"C:\Windows\System32\winsqlite3.dll").encode_wide().chain(Some(0)).collect();
        unsafe {
            let h = LoadLibraryW(PCWSTR(dll.as_ptr())).ok()?;
            macro_rules! sym {
                ($name:literal, $ty:ty) => {{
                    let p = GetProcAddress(h, PCSTR(concat!($name, "\0").as_ptr()))?;
                    std::mem::transmute::<_, $ty>(p)
                }};
            }
            Some(Self {
                open_v2: sym!("sqlite3_open_v2", FnOpenV2),
                close: sym!("sqlite3_close", FnClose),
                prepare_v2: sym!("sqlite3_prepare_v2", FnPrepareV2),
                step: sym!("sqlite3_step", FnStep),
                finalize: sym!("sqlite3_finalize", FnFinalize),
                col_int64: sym!("sqlite3_column_int64", FnColInt64),
                col_text: sym!("sqlite3_column_text", FnColText),
            })
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToastItem {
    pub id: String,
    pub app: String,
    pub app_id: String,
    pub title: String,
    pub body: String,
    pub accent_rgb: u32,
    pub timestamp_secs: u64,
    pub from_addon: bool,
}

pub fn decode_xml_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let bytes = s.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi_rel) = s[i..].find(';') {
                let ent = &s[i + 1..i + semi_rel];
                let decoded = match ent {
                    "amp" => Some("&".to_string()),
                    "lt" => Some("<".to_string()),
                    "gt" => Some(">".to_string()),
                    "quot" => Some("\"".to_string()),
                    "apos" => Some("'".to_string()),
                    _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                        u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32).map(|c| c.to_string())
                    }
                    _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32).map(|c| c.to_string()),
                    _ => None,
                };
                if let Some(d) = decoded {
                    out.push_str(&d);
                    i += semi_rel + 1;
                    continue;
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn parse_toast_xml(xml: &str) -> (String, String) {
    let mut texts = Vec::new();
    let mut pos = 0;
    while let Some(rel) = xml[pos..].find("<text") {
        let start = pos + rel;
        let Some(gt_rel) = xml[start..].find('>') else { break };
        let open_end = start + gt_rel;
        if xml[start..open_end].ends_with('/') {
            pos = open_end + 1;
            continue;
        }
        let content_start = open_end + 1;
        let Some(close_rel) = xml[content_start..].find("</text>") else { break };
        let inner = decode_xml_entities(xml[content_start..content_start + close_rel].trim());
        if !inner.is_empty() {
            texts.push(inner);
        }
        pos = content_start + close_rel + 7;
        if texts.len() >= 3 {
            break;
        }
    }
    let title = texts.first().cloned().unwrap_or_default();
    let body = if texts.len() > 1 {
        texts[1..].join(" · ")
    } else {
        String::new()
    };
    (title, body)
}

pub fn prettify_app_id(raw: &str) -> (String, u32) {
    let low = raw.to_ascii_lowercase();
    if low.contains("discord") { return ("Discord".into(), 0x5865F2); }
    if low.contains("whatsapp") { return ("WhatsApp".into(), 0x25D366); }
    if low.contains("telegram") { return ("Telegram".into(), 0x26A5E4); }
    if low.contains("slack") { return ("Slack".into(), 0xE01E5A); }
    if low.contains("spotify") { return ("Spotify".into(), 0x1DB954); }
    if low.contains("chrome") { return ("Chrome".into(), 0x4285F4); }
    if low.contains("msedge") || low.contains("edge") { return ("Edge".into(), 0x0EA5E9); }
    if low.contains("outlook") || low.contains("mail") { return ("Mail".into(), 0x0078D4); }
    if low.contains("code") { return ("VS Code".into(), 0x007ACC); }
    if low.contains("steam") { return ("Steam".into(), 0x66C0F4); }
    if low.contains("hypergit") { return ("HyperGit".into(), 0x00B7C3); }
    if low.contains("rustyfiles") { return ("RustyFiles".into(), 0x00B7C3); }
    if low.contains("windows") || low.contains("security") || low.contains("system") {
        return ("Windows".into(), 0x60A5FA);
    }
    let seg = raw.split(['!', '_', '\\', '/']).next().unwrap_or("App");
    let clean = seg.split('.').last().unwrap_or(seg).trim();
    let name = if clean.is_empty() { "App".into() } else { clean.chars().take(18).collect() };
    (name, 0x38BDF8)
}

fn filetime_to_unix_secs(ft: i64) -> u64 {
    const EPOCH_DIFF: i64 = 116_444_736_000;
    let secs = ft / 10_000_000 - EPOCH_DIFF;
    if secs > 0 { secs as u64 } else { now_secs() }
}

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn read_wpn_toasts(sql: &WinSqlite, src_db: &PathBuf, tmp_dir: &PathBuf) -> Vec<(i64, ToastItem)> {
    let _ = fs::create_dir_all(tmp_dir);
    let dst = tmp_dir.join("wpn.db");
    if fs::copy(src_db, &dst).is_err() {
        return Vec::new();
    }
    for ext in ["-wal", "-shm"] {
        let s = PathBuf::from(format!("{}{ext}", src_db.to_string_lossy()));
        let d = PathBuf::from(format!("{}{ext}", dst.to_string_lossy()));
        if s.is_file() {
            let _ = fs::copy(&s, &d);
        } else {
            let _ = fs::remove_file(&d);
        }
    }

    let Ok(c_path) = CString::new(dst.to_string_lossy().to_string()) else {
        return Vec::new();
    };
    let query = CString::new(
        "SELECT n.Id, n.ArrivalTime, n.Payload, COALESCE(h.PrimaryId, '') \
         FROM Notification n LEFT JOIN NotificationHandler h ON n.HandlerId = h.RecordId \
         WHERE n.Type = 'toast' ORDER BY n.ArrivalTime DESC LIMIT 20",
    )
    .unwrap();

    let mut out = Vec::new();
    unsafe {
        let mut db: *mut c_void = std::ptr::null_mut();
        if (sql.open_v2)(c_path.as_ptr(), &mut db, SQLITE_OPEN_READONLY, std::ptr::null()) != SQLITE_OK || db.is_null() {
            return out;
        }
        let mut stmt: *mut c_void = std::ptr::null_mut();
        if (sql.prepare_v2)(db, query.as_ptr(), -1, &mut stmt, std::ptr::null_mut()) == SQLITE_OK && !stmt.is_null() {
            while (sql.step)(stmt) == SQLITE_ROW {
                let id = (sql.col_int64)(stmt, 0);
                let arrival = (sql.col_int64)(stmt, 1);
                let p_ptr = (sql.col_text)(stmt, 2);
                let a_ptr = (sql.col_text)(stmt, 3);
                let payload = if p_ptr.is_null() { String::new() } else { CStr::from_ptr(p_ptr).to_string_lossy().into_owned() };
                let app_raw = if a_ptr.is_null() { String::new() } else { CStr::from_ptr(a_ptr).to_string_lossy().into_owned() };
                let (title, body) = parse_toast_xml(&payload);
                if title.is_empty() && body.is_empty() {
                    continue;
                }
                let (app, accent_rgb) = prettify_app_id(&app_raw);
                out.push((
                    id,
                    ToastItem {
                        id: format!("win-{id}"),
                        app,
                        app_id: app_raw,
                        title,
                        body,
                        accent_rgb,
                        timestamp_secs: filetime_to_unix_secs(arrival),
                        from_addon: false,
                    },
                ));
            }
            let _ = (sql.finalize)(stmt);
        }
        let _ = (sql.close)(db);
    }
    out
}

pub struct NotificationWatcher {
    pending: Arc<Mutex<Vec<ToastItem>>>,
    history: Arc<Mutex<Vec<ToastItem>>>,
}

impl NotificationWatcher {
    pub fn start() -> Self {
        let pending = Arc::new(Mutex::new(Vec::new()));
        let history = Arc::new(Mutex::new(Vec::new()));
        let p_bg = pending.clone();
        let h_bg = history.clone();

        thread::spawn(move || {
            let Some(sql) = WinSqlite::load() else {
                return;
            };
            let src_db = dirs::data_local_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("Microsoft")
                .join("Windows")
                .join("Notifications")
                .join("wpndatabase.db");
            let tmp_dir = std::env::temp_dir().join("dcisland_wpn");
            let mut last_stamp = 0u128;
            let mut high_water: i64 = -1;

            loop {
                if src_db.is_file() {
                    let wal = PathBuf::from(format!("{}-wal", src_db.to_string_lossy()));
                    let stamp = [src_db.as_path(), wal.as_path()]
                        .iter()
                        .filter_map(|p| fs::metadata(p).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos())
                        .max()
                        .unwrap_or(0);
                    if stamp != last_stamp {
                        last_stamp = stamp;
                        let rows = read_wpn_toasts(&sql, &src_db, &tmp_dir);
                        if high_water < 0 {
                            // Seed history silently on startup without firing old toast banners
                            high_water = rows.iter().map(|(id, _)| *id).max().unwrap_or(0);
                            if let Ok(mut hg) = h_bg.lock() {
                                *hg = rows.into_iter().take(12).map(|(_, it)| it).collect();
                            }
                        } else {
                            let mut fresh = Vec::new();
                            let mut new_max = high_water;
                            for (id, item) in rows {
                                if id > high_water {
                                    if id > new_max {
                                        new_max = id;
                                    }
                                    fresh.push(item);
                                }
                            }
                            high_water = new_max;
                            if !fresh.is_empty() {
                                fresh.reverse(); // oldest -> newest
                                if let Ok(mut pg) = p_bg.lock() {
                                    pg.extend(fresh.clone());
                                }
                                if let Ok(mut hg) = h_bg.lock() {
                                    for it in fresh {
                                        hg.insert(0, it);
                                    }
                                    hg.truncate(25);
                                }
                            }
                        }
                    }
                }
                thread::sleep(Duration::from_millis(800));
            }
        });

        Self { pending, history }
    }

    pub fn drain_new(&self) -> Vec<ToastItem> {
        self.pending.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default()
    }

    pub fn initial_history(&self) -> Vec<ToastItem> {
        self.history.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_windows_toast_xml() {
        let xml = r#"<toast><visual><binding template="ToastGeneric"><text>New message &amp; link</text><text>Hey! Ready to ship v1.0?</text></binding></visual></toast>"#;
        let (title, body) = parse_toast_xml(xml);
        assert_eq!(title, "New message & link");
        assert_eq!(body, "Hey! Ready to ship v1.0?");
    }

    #[test]
    fn prettify_known_apps() {
        assert_eq!(prettify_app_id("com.squirrel.Discord.Discord"), ("Discord".into(), 0x5865F2));
        assert_eq!(prettify_app_id("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), ("Spotify".into(), 0x1DB954));
    }
}
