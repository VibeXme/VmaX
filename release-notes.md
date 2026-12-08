## VmaX 6.0.7

Focus: steady 1080p 60 FPS over the internet, Parsec-style settings.

- **Steadier frame rate over WAN:** larger send queue (no keyframe spiral when the link stalls), the pacer no longer drops a queued frame when the next one arrives, Constant FPS on by default, and the frame rate no longer steps down when bitrate drops.
- **Three gaming presets, all 1080p 60 FPS or higher:** 1080p 60 · Internet gaming, 1080p 120 · Competitive, 1440p 120 · LAN.
- **Performance mode:** Lowest latency / Balanced / Best quality in General settings, which sets how much encoder work each frame gets. No mode lowers the frame rate.
- **Host and Client settings tabs:** stream settings for this PC as host are now separate from how this PC shows a stream as client (graphics backend, sharpening, packet recovery window, stats overlay).
- **Host threads run at higher priority** on Windows, so a busy game is less likely to starve the encoder and packet pacer.
- **Lower audio latency:** playback prefill cut from 30 ms to 20 ms.
- **Loss recovery:** forward error correction tuned up to 25% parity on lossy links. The experimental NACK retransmission ships disabled; simulation showed it did not help.

### Downloads

- `VmaX.exe` for Windows
- `VmaX-Android-arm64.apk` for Android ARM64
- `VmaX-Relay-Linux-x86_64.tar.gz` for a self-hosted Linux signaling relay

Android may require a clean install if the APK signing certificate differs from your installed version. Uninstalling removes local app data.

See the [regional relay guide](https://github.com/VibeXme/VmaX/blob/v6.0.7/deploy/server/README.md) for self-hosting.
