<p align="center">
  <a href="https://vibexme.github.io/VmaX/"><img src="docs/screenshots/banner.png" alt="VmaX: play your PC from your phone. Click to open the website and try the demo." width="100%"></a>
</p>

<p align="center">
  <a href="https://github.com/VibeXme/VmaX/releases/latest"><img src="https://img.shields.io/github/v/release/VibeXme/VmaX?style=for-the-badge&label=version&color=ff7a00&labelColor=0b1720" alt="Latest version"></a>
  <a href="https://github.com/VibeXme/VmaX/releases"><img src="https://img.shields.io/github/downloads/VibeXme/VmaX/total?style=for-the-badge&color=19dceb&labelColor=0b1720" alt="Total downloads"></a>
</p>

<h3 align="center"><a href="https://vibexme.github.io/VmaX/">Try the demo in your browser</a></h3>
<p align="center">Aim from the phone, set the ping yourself, and feel what 40 ms is like.</p>

## Download

| Your device | File | What it does |
| --- | --- | --- |
| **Windows 10 or 11** | [VmaX.exe](https://github.com/VibeXme/VmaX/releases/latest/download/VmaX.exe) | Host or view. One file, no installer |
| **Android 8 or later** | [VmaX-Android-arm64.apk](https://github.com/VibeXme/VmaX/releases/latest/download/VmaX-Android-arm64.apk) | View and control, with a touch mouse and controller |
| **Linux, 64-bit** | [AppImage](https://github.com/VibeXme/VmaX/releases/latest/download/VmaX-Linux-x86_64.AppImage), [.deb](https://github.com/VibeXme/VmaX/releases/latest/download/VmaX-Linux-amd64.deb) or [.rpm](https://github.com/VibeXme/VmaX/releases/latest/download/VmaX-Linux-x86_64.rpm) | View and control |

> [!NOTE]
> VmaX isn't code-signed, so Windows shows "Unknown publisher". It also asks to run as administrator, so people you let in can use apps like Task Manager. You can turn that off in Settings.

## Start in a minute

1. On the PC you want to share, open **Host** and press **Start Hosting**.
2. Copy the invite link, or show the QR code.
3. On the other device, open the link or tap **Scan QR**.

> [!WARNING]
> Treat the invite link like a password. Whoever has the full link joins without approval and can control your PC while you're hosting.

<details>
<summary><b>Join from your own devices without a link</b></summary>

1. Sign in to the same VmaX account on both devices.
2. On your PC, open **Host** and turn on **Always available**.
3. On the other device, open **Connect** and pick your PC.

There's no code and no approval, so use a strong password for your account.

</details>

## What you get

- **1080p at 60 FPS by default**, encoded and decoded on your graphics hardware.
- **A direct connection when possible.** A relay takes over only when the direct path fails or turns bad.
- **Help on weak Wi-Fi.** Nearby connections resend lost packets, and the bitrate drops before your ping climbs.
- **A phone that works as a mouse.** Swipe to look around in games, and hold Left or Right to drag or aim.
- **Up to four people on one PC**, each with a controller. The first one also gets the keyboard and mouse.
- **Control over guests.** Keyboard, mouse and controller each have their own switch.
- **No account needed.** Sign in only if you want your devices and settings to follow you.

Windows' own Yes/No prompts and the lock screen can't be controlled remotely. Someone has to answer those at the PC.

## Screenshots

| Connect | Host |
| --- | --- |
| ![The Connect page, with a box for an invite link or code](docs/screenshots/home.png) | ![The Host page, with the Start Hosting button](docs/screenshots/sessions.png) |

<details>
<summary><b>Streaming settings</b></summary>

![Settings for resolution, frame rate and bitrate](docs/screenshots/settings.png)

</details>

## How it connects

Your PC and the other device connect straight to each other over an encrypted link (QUIC over UDP). If that fails, the traffic goes through a relay instead.

Each side checks the other's certificate against a SHA-256 fingerprint, so neither trusts an unknown computer.

Playing over a long distance? The [setup guide](SETUP.md) shows how to add a free relay account in about three minutes.

## For developers

<details>
<summary><b>Run it and test it</b></summary>

```powershell
npm install
npm run tauri dev
```

The Vite dev server listens on <http://localhost:1420>, matching `devUrl` in
`src-tauri/tauri.conf.json`.

### Tests

```powershell
cd src-tauri
cargo test --lib
```

</details>

<details>
<summary><b>Build for Windows and Android</b></summary>

### Windows

Requirements:

- Rust stable, `x86_64-pc-windows-msvc` target
- Node.js 20+
- Visual Studio 2022 Build Tools with the **Desktop development with C++** workload
- Windows 10/11 SDK
- NSIS (only for the installer)

```powershell
npm install
powershell -NoProfile -ExecutionPolicy Bypass -File .\build_vmax_release.ps1
```

Outputs at the repository root:

- `VmaX.exe` — portable executable
- `VmaX-Setup.exe` — NSIS installer

### Android

Requirements:

- Android SDK (platform 34, build-tools 34+) and NDK
- JDK 17+
- Rust target `aarch64-linux-android`

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\setup_android_env.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File .\build_vmax_release.ps1 -SkipWindows -SkipInstaller
```

Output: `VmaX-Android-arm64.apk`

> On Windows without Developer Mode, Tauri cannot create the jniLibs symlink, so
> the build script copies the compiled `libvmax_lib.so` into the Gradle project
> before packaging.

</details>

<details>
<summary><b>Set up or host a relay</b></summary>

For a regional **Auto** endpoint with room codes and authenticated TURN over UDP and TLS, use the [regional VPS deployment guide](deploy/server/README.md).

VmaX prefers a direct QUIC path when the peers can establish one. For internet
hosting, the Windows app can automatically select from configured VmaX
WebSocket relays. It verifies bidirectional packet forwarding and ranks the
working relays by the median of three packet round trips measured from the
host. This is a host-side comparison, so it does not predict the viewer's
network path or capture-to-display latency.

### Optional TURN over UDP

With a VmaX 5.3.4 or later viewer and signaling server, a compatible Windows
host can use an authenticated IPv4 TURN allocation. To configure automatic
credentials on a host with Cloudflare Realtime TURN support, create a TURN key
in the Cloudflare dashboard and set
`VMAX_CLOUDFLARE_TURN_KEY_ID` and `VMAX_CLOUDFLARE_TURN_API_TOKEN` in the
host application's launch environment. The host requests temporary credentials
and uses the first advertised UDP endpoint that successfully allocates a relay.
Keep the scoped API token private and configure it only on the hosting machine.

For another provider or a fallback when Cloudflare is unavailable, set:

- `VMAX_TURN_SERVER` — UDP TURN endpoint as `hostname:port`, such as
  `turn.cloudflare.com:3478`.
- `VMAX_TURN_USERNAME` and `VMAX_TURN_PASSWORD` — TURN client credentials
  issued by your provider. Use scoped, short-lived credentials when available.

The viewer does not need those credentials. VmaX verifies the UDP route with
authenticated packets before switching traffic to it. Direct UDP takes
priority, and WebSocket forwarding remains available when UDP is blocked
or the TURN allocation is unavailable. Update self-hosted signaling servers
so they can pass TURN addresses in session setup. Endpoint availability,
bandwidth charges and latency depend on the operator and network.

### Self-host a WebSocket signaling relay

To run a relay on a machine near your players:

```sh
cargo build --manifest-path relay-server/Cargo.toml --release --locked
VMAX_RELAY_PORT=8787 ./relay-server/target/release/vmax-relay
```

The relay listens on loopback. Put a TLS reverse proxy with WebSocket support
in front of it. For example, use this Caddy configuration with your own DNS name:

```caddyfile
relay.example.com {
    reverse_proxy 127.0.0.1:8787
}
```

Run one instance per region and add the resulting `wss://` URLs in Network
options or as a comma-separated `VMAX_PUBLIC_RELAY_URLS` value on the Windows
host. Use a regional DNS name for each instance so both peers reach the same
relay when using an invite. The relay software has no usage fee. Infrastructure
and bandwidth depend on your hosting provider.

</details>

<details>
<summary><b>Where things are in this repo</b></summary>

| Path | Purpose |
| --- | --- |
| `src/` | React + TypeScript frontend |
| `src-tauri/` | Rust backend (Tauri v2), capture, encode, transport |
| `src-tauri/windows/` | NSIS installer script and prerequisites |
| `relay-server/` | Signaling relay you can host yourself |
| `src-tauri/shaders/` | HLSL shaders for NV12/CAS presentation |
| `docs/screenshots/` | Screenshots used in this README |
| `tools/` | Asset generation helpers |
| `build_vmax_release.ps1` | Windows + installer + Android build driver |
| `setup_android_env.ps1` | Android SDK/JDK/NDK environment setup |

</details>

## License

VmaX is free to use but not open source. See the [Licence](LICENSE.md), [Terms of Use](TERMS.md) and [Privacy Policy](PRIVACY.md).
