# Daikin Menubar Remote (unofficial)

**English** · [繁體中文](README.zh-TW.md)

A small remote for Daikin air conditioners fitted with a **BRP072A42** Wi-Fi adapter. It lives in the macOS menu bar or the Windows system tray and talks to the adapter directly over your local network. Written in Rust with [egui](https://github.com/emilk/egui): one small native executable, no web view.

Unofficial. Not affiliated with or endorsed by Daikin.

<img src="docs/screenshot.png" width="320" alt="The control panel">

## What it does

- Power, mode (auto / cool / dry / heat / fan) and target temperature
- Indoor and outdoor temperature
- Fan speed and swing, on indoor units that expose them (see [Compatibility](#compatibility))
- Finds units on your network, or add one by IP. Several units are supported.
- Away from home: shows the unit's status through the vendor's cloud relay (view only, see below)
- English, 繁體中文 and 日本語. Follows the system language; can be changed at the bottom of the panel.

## Download

Get the latest build from the [Releases](../../releases) page.

| System | File |
|---|---|
| macOS 11 or later (Apple Silicon and Intel) | `DaikinMenubarRemote-macos.dmg` or `.zip` |
| Windows 10 / 11 (64-bit) | `DaikinMenubarRemote-windows-x64.exe` (portable, nothing to install) |

The builds are not signed with a paid certificate, so the system warns the first time:

- **macOS**: right-click the app → **Open** → **Open**. Or open it once, then *System Settings → Privacy & Security → Open Anyway*.
- **Windows**: on the SmartScreen prompt choose **More info → Run anyway**.

## Using it

1. Start the app. A snowflake icon appears in the menu bar (macOS) or the system tray (Windows); the panel opens.
2. Press **Scan**, or type the adapter's IP address and press **Add**.
3. Click the icon to show or hide the panel. Clicking elsewhere hides it. Right-click the icon to quit.

Drag the bar at the top of the panel to move it; that pins it in place and keeps it open. The 📌 button turns pinning on and off.

Tip: reserve a fixed IP for the adapter in your router's DHCP settings, so its address never changes.

### Away from home

Sign in with the out-of-home account you registered in the vendor's phone app (*Away from home? Sign in to the cloud*). When the adapter cannot be reached locally, the panel then shows its status through the cloud relay.

**Through the cloud the status can be viewed but not changed.** The relay accepts the commands but the adapter does not apply them, so the controls are disabled there. To control the unit from outside, connect to your home network with a VPN (many routers have a VPN server built in); the app then works exactly as at home.

The password is checked with the cloud and stored in the macOS Keychain or Windows Credential Manager, never in the app's settings file.

### Troubleshooting

*Diagnostics* at the bottom of the panel lists the most recent requests and raw replies, with account IDs and passwords masked. The field next to *Copy* sends a request you type yourself, for example `/aircon/get_model_info`. Include the log when reporting a problem.

## Compatibility

Developed and tested against one setup: adapter **BRP072A42**, firmware **3.4.3**, region code **`th`** (Asia / Oceania).

- **Fan speed and swing depend on the indoor unit, not the adapter.** Some indoor units accept these commands and ignore them; the app hides controls the unit does not report.
- **Other adapters with the same local HTTP API** (for example BRP069A4x / BRP069B4x) will probably work locally, but are untested.
- **Adapters with an HTTPS-only or cloud-only API** (for example BRP069C4x, BRP072C) are not supported.
- **The cloud relay address is the one region `th` uses.** Adapters from other regions report elsewhere; change `CLOUD_BASE` in `src/daikin.rs`. Local control is unaffected.
- **Think twice before updating the adapter firmware.** Updates for related adapters have removed the local API.

To check whether your adapter speaks this API, open `http://<adapter-ip>/aircon/get_control_info` in a browser. A line starting with `ret=OK` means it does.

## Privacy and security

- The app talks only to your adapter and, when you sign in, to the cloud relay. No analytics, no other servers.
- Settings (units, language, pinning) are stored in `~/Library/Application Support/app.daikin-menubar-remote/` (macOS) or `%APPDATA%\app.daikin-menubar-remote\` (Windows).
- The adapter's local API has no authentication: anyone on your network can control the unit, and `http://<adapter-ip>/common/basic_info` shows the account ID in clear text. That is how the adapter works, with or without this app. Keep it on a network you trust and never forward its port to the internet.

## Build from source

Requires [Rust](https://rustup.rs) (stable). On Windows also the Visual Studio Build Tools with the C++ workload.

```sh
cargo run              # run in development
cargo test             # protocol, settings and translation tests (a fake adapter is built in)
cargo build --release  # target/release/daikin-menubar-remote(.exe)
```

The macOS `.app` bundle and the release files are made by `.github/workflows/build.yml`; pushing a tag such as `v0.1.0` publishes a release.

| Path | What it is |
|---|---|
| `src/daikin.rs` | Protocol client: discovery, status, control, cloud route, request log |
| `src/app.rs` | The panel (egui) |
| `src/i18n.rs` | Translations. To add a language, add a table and a line in `Lang::ALL`. |
| `src/store.rs` | Settings file and keychain |
| `src/tray.rs`, `src/platform.rs` | Tray icon; showing, hiding and placing the panel |
| `src/fonts.rs` | Uses the system's CJK font, so nothing large is bundled |

## How it works

The adapter serves a plain-text HTTP API on port 80:

| Endpoint | Purpose |
|---|---|
| `/common/basic_info` | Name, firmware, registered cloud account |
| `/aircon/get_control_info` | Power, mode, target temperature |
| `/aircon/get_sensor_info` | Indoor and outdoor temperature |
| `/aircon/set_control_info` | Apply settings (the full set must be sent each time) |

The cloud relay accepts the same paths with `id`, `spw` and `port` added. Discovery uses the vendor's UDP broadcast on port 30050 together with a sweep of the local /24.

## Disclaimer

An independent hobby project built on an undocumented interface. It may stop working if the adapter firmware or the cloud service changes. Daikin is a trademark of Daikin Industries, Ltd. Use at your own risk.

## License

[MIT](LICENSE)
