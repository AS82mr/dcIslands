//! Central Addon Hub IPC server (loopback TCP JSON-lines, protocol v1).
//!
//! Writes `%APPDATA%\dcisland\hub.json` (`port`, `pid`, `version`, `protocol`) so
//! companion addons like **HyperGit** can register themselves, stream live activity
//! (e.g. repo / branch / dirty count), and push rich Dynamic Island notifications.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

use serde::{Deserialize, Serialize};

use crate::config;
use crate::notifications::{ToastItem, now_secs};
use crate::theme::parse_hex_rgba;
use crate::updater;

pub const DEFAULT_PORT: u16 = 47821;
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HubInfoFile {
    #[allow(dead_code)]
    pub port: u16,
    pub pid: u32,
    pub version: String,
    pub protocol: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AddonActivity {
    pub title: String,
    pub subtitle: String,
    pub badge: String,
    pub accent_rgb: u32,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConnectedAddon {
    pub id: String,
    pub name: String,
    pub version: String,
    pub accent_rgb: u32,
    pub exe: String,
    pub toggle_args: Vec<String>,
    pub connected: bool,
    pub last_seen_secs: u64,
    pub activity: Option<AddonActivity>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HubMessage {
    Register {
        id: String,
        name: String,
        #[serde(default)]
        version: String,
        #[serde(default)]
        accent: String,
        #[serde(default)]
        exe: String,
        #[serde(default)]
        toggle_args: Vec<String>,
    },
    Activity {
        id: String,
        title: String,
        #[serde(default)]
        subtitle: String,
        #[serde(default)]
        badge: String,
        #[serde(default)]
        accent: String,
        #[serde(default = "default_true")]
        active: bool,
    },
    Notify {
        id: String,
        #[serde(default)]
        app: String,
        title: String,
        #[serde(default)]
        body: String,
        #[serde(default)]
        accent: String,
    },
}

fn default_true() -> bool {
    true
}

pub struct AddonHub {
    #[allow(dead_code)]
    pub port: u16,
    addons: Arc<Mutex<HashMap<String, ConnectedAddon>>>,
    pending_toasts: Arc<Mutex<Vec<ToastItem>>>,
    seq: Arc<std::sync::atomic::AtomicU64>,
}

fn discover_hypergit_exe() -> Option<PathBuf> {
    let mut cands = Vec::new();
    if let Some(local) = dirs::data_local_dir() {
        cands.push(local.join("rustyfiles").join("addons").join("hypergit").join("hypergit.exe"));
    }
    if let Ok(cur) = std::env::current_exe() {
        if let Some(parent) = cur.parent() {
            cands.push(parent.join("hypergit.exe"));
        }
    }
    if let Some(desk) = dirs::desktop_dir() {
        cands.push(desk.join("HyperGit").join("hypergit-rs").join("target").join("release").join("hypergit.exe"));
    }
    cands.into_iter().find(|p| p.is_file())
}

fn write_hub_file(port: u16) {
    let p = config::hub_file_path();
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let info = HubInfoFile {
        port,
        pid: std::process::id(),
        version: updater::CURRENT_VERSION.into(),
        protocol: 1,
    };
    if let Ok(json) = serde_json::to_string_pretty(&info) {
        let tmp = p.with_extension("json.tmp");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, &p);
        }
    }
}

pub fn handle_hub_line(
    line: &str,
    addons: &Arc<Mutex<HashMap<String, ConnectedAddon>>>,
    pending_toasts: &Arc<Mutex<Vec<ToastItem>>>,
    seq: &Arc<std::sync::atomic::AtomicU64>,
) -> bool {
    let Ok(msg) = serde_json::from_str::<HubMessage>(line.trim()) else {
        return false;
    };
    let now = now_secs();
    match msg {
        HubMessage::Register { id, name, version, accent, exe, toggle_args } => {
            let acc = parse_hex_rgba(&accent).map(|(c, _)| c).unwrap_or(0x00B7C3);
            if let Ok(mut map) = addons.lock() {
                let prev_act = map.get(&id).and_then(|a| a.activity.clone());
                map.insert(
                    id.clone(),
                    ConnectedAddon {
                        id,
                        name,
                        version,
                        accent_rgb: acc,
                        exe,
                        toggle_args: if toggle_args.is_empty() { vec!["--show".into()] } else { toggle_args },
                        connected: true,
                        last_seen_secs: now,
                        activity: prev_act,
                    },
                );
            }
        }
        HubMessage::Activity { id, title, subtitle, badge, accent, active } => {
            let acc = parse_hex_rgba(&accent).map(|(c, _)| c);
            if let Ok(mut map) = addons.lock() {
                if let Some(a) = map.get_mut(&id) {
                    a.connected = true;
                    a.last_seen_secs = now;
                    a.activity = if active {
                        Some(AddonActivity {
                            title,
                            subtitle,
                            badge,
                            accent_rgb: acc.unwrap_or(a.accent_rgb),
                            active,
                        })
                    } else {
                        None
                    };
                } else {
                    map.insert(
                        id.clone(),
                        ConnectedAddon {
                            id: id.clone(),
                            name: id,
                            version: String::new(),
                            accent_rgb: acc.unwrap_or(0x00B7C3),
                            exe: String::new(),
                            toggle_args: vec!["--show".into()],
                            connected: true,
                            last_seen_secs: now,
                            activity: active.then_some(AddonActivity {
                                title,
                                subtitle,
                                badge,
                                accent_rgb: acc.unwrap_or(0x00B7C3),
                                active,
                            }),
                        },
                    );
                }
            }
        }
        HubMessage::Notify { id, app, title, body, accent } => {
            let acc = parse_hex_rgba(&accent).map(|(c, _)| c).unwrap_or(0x00B7C3);
            let app_name = if !app.is_empty() {
                app
            } else {
                addons
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&id).map(|a| a.name.clone()))
                    .unwrap_or_else(|| id.clone())
            };
            let n = seq.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if let Ok(mut pg) = pending_toasts.lock() {
                pg.push(ToastItem {
                    id: format!("hub-{n}"),
                    app: app_name,
                    app_id: id,
                    title,
                    body,
                    accent_rgb: acc,
                    timestamp_secs: now,
                    from_addon: true,
                });
            }
        }
    }
    true
}

fn serve_client(
    stream: TcpStream,
    addons: Arc<Mutex<HashMap<String, ConnectedAddon>>>,
    pending_toasts: Arc<Mutex<Vec<ToastItem>>>,
    seq: Arc<std::sync::atomic::AtomicU64>,
) {
    let reader = BufReader::new(stream);
    for line in reader.lines().take(64) {
        let Ok(ln) = line else { break };
        if ln.trim().is_empty() {
            continue;
        }
        handle_hub_line(&ln, &addons, &pending_toasts, &seq);
    }
}

impl AddonHub {
    pub fn start(publish_hub_file: bool) -> Self {
        let addons = Arc::new(Mutex::new(HashMap::new()));
        let pending_toasts = Arc::new(Mutex::new(Vec::new()));
        let seq = Arc::new(std::sync::atomic::AtomicU64::new(1));

        // Auto-discover installed HyperGit so the Addons tab is useful immediately
        if let Some(hg) = discover_hypergit_exe() {
            if let Ok(mut map) = addons.lock() {
                map.insert(
                    "hypergit".into(),
                    ConnectedAddon {
                        id: "hypergit".into(),
                        name: "HyperGit".into(),
                        version: "discovered".into(),
                        accent_rgb: 0x00B7C3,
                        exe: hg.to_string_lossy().into_owned(),
                        toggle_args: vec!["--show".into()],
                        connected: false,
                        last_seen_secs: 0,
                        activity: None,
                    },
                );
            }
        }

        let listener = TcpListener::bind(("127.0.0.1", DEFAULT_PORT))
            .or_else(|_| TcpListener::bind(("127.0.0.1", 0)));
        let port = listener
            .as_ref()
            .ok()
            .and_then(|l| l.local_addr().ok())
            .map(|a| a.port())
            .unwrap_or(0);

        if publish_hub_file && port > 0 {
            write_hub_file(port);
        }

        if let Ok(l) = listener {
            let a_bg = addons.clone();
            let t_bg = pending_toasts.clone();
            let s_bg = seq.clone();
            thread::spawn(move || {
                for incoming in l.incoming() {
                    if let Ok(stream) = incoming {
                        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                        let (a, t, s) = (a_bg.clone(), t_bg.clone(), s_bg.clone());
                        thread::spawn(move || serve_client(stream, a, t, s));
                    }
                }
            });
        }

        Self { port, addons, pending_toasts, seq }
    }

    pub fn list_addons(&self) -> Vec<ConnectedAddon> {
        let mut out: Vec<ConnectedAddon> = self
            .addons
            .lock()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        out.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.name.cmp(&b.name)));
        out
    }

    pub fn drain_toasts(&self) -> Vec<ToastItem> {
        self.pending_toasts
            .lock()
            .map(|mut g| std::mem::take(&mut *g))
            .unwrap_or_default()
    }

    pub fn launch_addon(&self, addon: &ConnectedAddon) -> bool {
        if addon.exe.is_empty() {
            return false;
        }
        let mut cmd = Command::new(&addon.exe);
        cmd.args(&addon.toggle_args).creation_flags(CREATE_NO_WINDOW);
        cmd.spawn().is_ok()
    }

    pub fn launch_addon_by_id(&self, id: &str) -> bool {
        let found = self.addons.lock().ok().and_then(|m| m.get(id).cloned());
        if let Some(a) = found {
            self.launch_addon(&a)
        } else {
            false
        }
    }

    #[allow(dead_code)]
    pub fn inject_line(&self, line: &str) -> bool {
        handle_hub_line(line, &self.addons, &self.pending_toasts, &self.seq)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn hub_tcp_register_activity_and_notify() {
        let hub = AddonHub {
            port: 0,
            addons: Arc::new(Mutex::new(HashMap::new())),
            pending_toasts: Arc::new(Mutex::new(Vec::new())),
            seq: Arc::new(std::sync::atomic::AtomicU64::new(1)),
        };
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let (a, t, s) = (hub.addons.clone(), hub.pending_toasts.clone(), hub.seq.clone());
        let handle = thread::spawn(move || {
            let (conn, _) = listener.accept().unwrap();
            serve_client(conn, a, t, s);
        });

        let mut client = TcpStream::connect(addr).unwrap();
        writeln!(client, r##"{{"type":"register","id":"hypergit","name":"HyperGit","version":"1.0.4","accent":"#00B7C3"}}"##).unwrap();
        writeln!(client, r##"{{"type":"activity","id":"hypergit","title":"HyperGit","subtitle":"main","badge":"3","accent":"#00B7C3","active":true}}"##).unwrap();
        writeln!(client, r##"{{"type":"notify","id":"hypergit","app":"HyperGit","title":"Pushed to main","body":"All commits live!","accent":"#34D399"}}"##).unwrap();
        drop(client);
        handle.join().unwrap();

        let list = hub.list_addons();
        assert_eq!(list.len(), 1);
        assert!(list[0].connected);
        assert_eq!(list[0].activity.as_ref().unwrap().badge, "3");

        let toasts = hub.drain_toasts();
        assert_eq!(toasts.len(), 1);
        assert_eq!(toasts[0].title, "Pushed to main");
    }
}
