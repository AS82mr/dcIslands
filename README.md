<div align="center">

<img src="assets/banner.png" alt="dcIsland — Native Dynamic Island & Companion Hub for Windows and RustyFiles" width="100%" />

<br />

[![Release](https://img.shields.io/github/v/release/AS82mr/dcIsland?style=flat-square&color=00B7C3&label=release)](https://github.com/AS82mr/dcIsland/releases/latest)
[![Platform](https://img.shields.io/badge/platform-windows--x64-1e293b?style=flat-square)](https://github.com/AS82mr/dcIsland/releases)
[![License](https://img.shields.io/badge/license-MIT-334155?style=flat-square)](LICENSE)

**A standalone Dynamic Island desktop bar and central companion hub for Windows and RustyFiles.**  
See what is playing with live album art and playback controls, adjust system volume with a scroll HUD, catch incoming Windows notifications, and connect companion addons like [HyperGit](https://github.com/AS82mr/HyperGit) in one place.

</div>

---

## Showcases

### Dynamic Island vs. MacBook Notch, Volume HUD &amp; Hub Alerts
When docked to the top edge, switch anytime between the floating **Dynamic Island** pill (`10px` below the bezel, rounded all around) and a flush **MacBook Notch** (`0px` cutout with a flat top edge). Hover or scroll over the pill for an instant volume HUD, and get smooth expandable notification banners from Windows and connected addons.

<div align="center">
  <img src="assets/island-vs-notch.png" alt="dcIsland floating pill vs MacBook Notch, Volume HUD, and Hub notification" width="96%" />
</div>

### Live Now Playing &amp; Connected Activity
Reads active Windows media sessions (Spotify, YouTube Music, browsers, local players) via SMTC — displaying album artwork, dominant accent tinting, an animated equalizer, progress scrubber, transport controls, master volume slider, and your active connected addon status (like HyperGit's current repo and dirty count).

<div align="center">
  <img src="assets/hub-now-playing.png" alt="dcIsland expanded Media tab with live Now Playing and HyperGit pill" width="760" />
</div>

### Companion Addon Hub &amp; Settings
Companion addons register themselves automatically over local loopback TCP (`%APPDATA%\dcisland\hub.json`) — showing connection status, live activity, and a one-click **Open / Toggle** action. Customize surface styles (**Liquid**, Obsidian, Tint, Solid, OLED), built-in themes (including Pitch Black Yellow/Black), non-destructive RustyFiles theme sync, top-edge style, auto-hide (with invisible mode), and SHA-256 verified updates.

<div align="center">
  <img src="assets/hub-addons-settings.png" alt="dcIsland Addons Hub and Settings" width="96%" />
</div>

---

## What It Does

- **Top-Edge Style Toggle:** Choose between **Dynamic Island** (floating rounded pill) and **MacBook Notch** (flush top cutout) — plus **Left**, **Right**, and free-floating drag-and-drop placement on multi-monitor setups.
- **Now Playing (SMTC):** Live track title, artist, source app, album art thumbnail, adaptive accent color, animated equalizer, progress bar, and Previous / Play-Pause / Next controls.
- **Volume &amp; Mute HUD:** Monitors Windows Core Audio (`IAudioEndpointVolume`) and displays a compact pill HUD whenever volume changes or when you scroll the mouse wheel over the collapsed island.
- **Windows Notifications:** Watches incoming Windows 11 toast notifications locally (read-only temp copy of `wpndatabase.db` via `winsqlite3.dll`) and lists recent notifications in the **Notifs** tab.
- **Central Addon Hub:** Exposes a tiny local loopback JSON-lines protocol (`127.0.0.1`, port published in `%APPDATA%\dcisland\hub.json`) so addons like **HyperGit v1.0.4+** can register, stream live repo/branch/change counts, send commit/push/publish alerts, and wake directly from the hub.
- **RustyFiles Theme Sync:** Mirrors your RustyFiles theme pack, mode, font, and accent color — toggling sync off restores your previous standalone choices.
- **Safe Updates &amp; Persistent Configs:** Atomic config writes (`.tmp`/`.bak`), built-in SHA-256 verified updater targeting GitHub Releases (with optional beta channel), and automatic RustyFiles `installed.json` version sync.

---

## Companion Addon Hub Protocol (v1)

`dcIsland` listens on `127.0.0.1:47821` (falling back to an ephemeral port if taken) and writes:

```json
{
  "port": 47821,
  "pid": 12345,
  "version": "0.1.0",
  "protocol": 1
}
```

to `%APPDATA%\dcisland\hub.json`. Any companion addon can send newline-delimited JSON messages:

```json
{"type":"register","id":"myaddon","name":"MyAddon","version":"1.0.0","accent":"#00B7C3","exe":"C:\\path\\to\\myaddon.exe","toggle_args":["--show"]}
{"type":"activity","id":"myaddon","title":"Project","subtitle":"main · 2 changes","badge":"2","accent":"#00B7C3","active":true}
{"type":"notify","id":"myaddon","app":"MyAddon","title":"Build passed","body":"All checks green.","accent":"#34D399"}
```

No background daemon or cloud service is involved — everything stays strictly on loopback.

---

## Shortcuts &amp; CLI Flags

| Shortcut / Flag | Action |
| :--- | :--- |
| `Ctrl+Alt+I` | Toggle expand / collapse from anywhere |
| Scroll on collapsed pill | Adjust Windows master volume |
| Drag pill or header grip | Move freely or snap to Top, Left, or Right edge |
| `Space` (focused) | Play / Pause active media |
| `Esc` | Collapse the island |
| `--show` | Launch expanded (or signal the running instance to expand) |
| `--config <path>` | Use an alternate config JSON file (useful for testing) |
| `--version` / `-V` | Print version and exit |
| `--uninstall` | Remove the Windows autostart entry and exit |

---

## Build from Source

Requires Windows x64, Rust (MSVC toolchain), Windows SDK `10.0.26100`, and LLVM/Clang (matching the `rf-gpui` build environment):

```powershell
cd dcisland-rs
.\build.ps1 -Mode check
.\build.ps1 -Mode test
.\build.ps1 -Mode release
```

The standalone release binary is written to `dcisland-rs\target\release\dcisland.exe`.

---

## License

MIT © 2026 [AS82mr](https://github.com/AS82mr)
