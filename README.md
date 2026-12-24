<div align="center">

<img src="assets/banner.png" alt="dcIsland — Native Dynamic Island & Companion Hub for Windows and RustyFiles" width="100%" />

<br />

[![Release](https://img.shields.io/github/v/release/AS82mr/dcIslands?style=flat-square&color=00B7C3&label=release)](https://github.com/AS82mr/dcIslands/releases/latest)
[![Platform](https://img.shields.io/badge/platform-windows--x64-1e293b?style=flat-square)](https://github.com/AS82mr/dcIslands/releases)
[![License](https://img.shields.io/badge/license-MIT-334155?style=flat-square)](LICENSE)

**A standalone Dynamic Island desktop bar and central companion hub for Windows and RustyFiles.**  
Live music playback with smooth seeking and album art, instant shell-hooked **Volume**, **Display Brightness**, and **Keyboard Backlight** HUDs, incoming Windows notifications, optional **Expand on hover**, and a local hub for companion addons like [HyperGit](https://github.com/AS82mr/HyperGit).

</div>

---

## Showcases

### Dynamic Island vs. MacBook Notch, Volume HUD &amp; Live Hub Alerts
When docked to the top edge, switch anytime between the floating **Dynamic Island** pill (`10px` below the bezel, rounded all around) and a flush **MacBook Notch** (`0px` cutout with a flat top edge). Hardware volume, brightness, and keyboard backlight changes pop smooth pill HUDs right at the top of your screen, alongside expandable alerts from Windows and connected addons.

<div align="center">
  <img src="assets/island-vs-notch.png" alt="dcIsland floating pill vs MacBook Notch, Volume HUD, and Hub notification" width="96%" />
</div>

### Live Now Playing, Seeking, Volume, Brightness &amp; Keyboard Backlight
A dedicated audio and hardware control surface — reads active Windows media sessions (Spotify, YouTube Music, browsers, local players) via SMTC with album artwork, adaptive accent tinting, smooth equalizer scaling on play/pause, extrapolated live timeline with click/drag seeking, **Master Volume**, **Display Brightness** (WMI + DDC/CI fallback), and **Keyboard Backlight** (`Off / Low / Med / High` on supported ASUS HID keyboards).

<div align="center">
  <img src="assets/hub-now-playing.png" alt="dcIsland Media tab with Now Playing, Volume, Display Brightness, and Keyboard Backlight" width="760" />
</div>

### Companion Addon Hub &amp; Settings
Companion addons register themselves cleanly in the dedicated **Addons** tab over local loopback TCP (`%APPDATA%\dcisland\hub.json`) — showing live connection status, repo activity, and one-click **Open**. Customize **Dynamic Island | MacBook Notch**, **Expand on hover** vs. click-to-open, surface styles (**Liquid**, Obsidian, Tint, Solid, OLED), built-in themes (including Pitch Black Yellow/Black), non-destructive RustyFiles theme sync, invisible auto-hide, and SHA-256 verified updates.

<div align="center">
  <img src="assets/hub-addons-settings.png" alt="dcIsland Addons Hub and Settings" width="96%" />
</div>

---

## What It Does

- **Top-Edge Style Toggle:** Choose between **Dynamic Island** (floating rounded pill) and **MacBook Notch** (flush top cutout) — plus **Left**, **Right**, and free-floating drag-and-drop placement on multi-monitor setups.
- **Click or Hover to Open:** Off by default (click required so the pill stays out of your way); flip **Expand on hover** in Settings to open automatically when hovering.
- **Now Playing (SMTC):** Live track title, artist, source app, album art thumbnail, adaptive accent color, smooth play/pause spring transitions, extrapolated timeline with click/drag seeking, and instant Previous / Play-Pause / Next controls.
- **Shell-Hooked Volume &amp; Mute HUD:** Uses the Windows `eMultimedia` endpoint (matching the taskbar mixer and Bluetooth/headphone switches) with a passive read-only `WH_KEYBOARD_LL` observer so hardware volume keys wake the HUD instantly without intercepting keys.
- **Display Brightness HUD:** Native in-process COM WMI (`WmiMonitorBrightness` / `WmiSetBrightness`, zero subprocess lag) with `dxva2.dll` DDC/CI fallback for external desktop monitors.
- **Keyboard Backlight HUD:** Native HID control and passive Fn-key listener on supported ASUS ROG/TUF/Zenbook keyboards (`VID_0B05` `0xFF31`), gracefully hidden on unsupported hardware.
- **Windows Notifications:** Watches incoming Windows 11 toast notifications locally (read-only temp copy of `wpndatabase.db` via `winsqlite3.dll`) and lists recent notifications in the **Notifs** tab.
- **Central Addon Hub:** Dedicated **Addons** tab backed by a local loopback JSON-lines protocol (`127.0.0.1`, port published in `%APPDATA%\dcisland\hub.json`) so addons like **HyperGit v1.0.4+** can register, stream live repo/branch/change counts, send commit/push/publish alerts, and wake directly from the hub.
- **RustyFiles Theme Sync:** Mirrors your RustyFiles theme pack, mode, font, and accent color — toggling sync off restores your previous standalone choices.
- **Safe Updates &amp; Persistent Configs:** Atomic config writes (`.tmp`/`.bak`), built-in SHA-256 verified updater targeting GitHub Releases (with optional beta channel), and automatic RustyFiles `installed.json` version sync.

---

## Companion Addon Hub Protocol (v1)

`dcIsland` listens on `127.0.0.1:47821` (falling back to an ephemeral port if taken) and writes:

```json
{
  "port": 47821,
  "pid": 12345,
  "version": "0.2.0",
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
