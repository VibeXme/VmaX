## VmaX 6.0.11

Focus: smooth 60 FPS over the internet, safer joining by code.

- **No more freezes from busy moments:** received frames now wait in a short queue instead of a single slot. Before, if the app was busy for a moment, the next frame was thrown away and the picture froze until a new keyframe arrived (measured about 1.6 times a second on an internet session).
- **Controller driver download:** when the host is missing the free ViGEmBus controller driver, the host screen shows a notice with a Download driver button.
- **Blocked input is explained:** the host warns when the game in front runs as administrator, which makes Windows silently drop remote keyboard and mouse.
- **Overlay:** Ctrl+Shift+M opens it even while the game has the keyboard, opening it frees a locked mouse, it no longer flickers over the hardware video, and the top bar shows ping and packet loss.
- **Fixed bitrate protects latency:** Fixed mode steps down while the link is clearly congested and climbs back to your target afterwards, instead of filling the upload.
- **Diagnostics:** the Windows hardware viewer is labeled "D3D11 hardware (native)".
- **Smoother on bad internet (Windows viewer):** frames are now shown at the host's steady rhythm, with a small buffer sized to the link's jitter. A clean link adds nothing; a jittery one adds up to 50 ms, so a late frame no longer bunches up with the next one.
- **Bunched-up frames stay smooth:** the Windows viewer decodes every frame of a burst and shows the newest, instead of discarding one and freezing.
- **Hardware decoder recovers instead of giving up:** a stalled decoder is restarted, up to 3 times in a row, instead of switching the whole session to the slower WebCodecs decoder.
- **No refresh burst every 2 seconds:** the host repainted the full picture in a single frame every 120 frames. Each refresh is now spread over 60 frames, so there's no bitrate spike or blur pulse.
- **Direct connections with a VPN or tunnel running:** VmaX now offers every home-network address, not only the one the tunnel picks.
- **Correct keyframe marking:** only frames a decoder can really start from are marked as keyframes. Before, a frame that only repeated the stream's setup headers could be marked too, and a phone decoder restarting on it got no full picture.
- **Joining by code asks first (Auto connection):** with the full invite link, viewers still join at once. Someone who types only the 8-character code now gets an "Allow?" prompt on the host PC, because the code is easy to see or overhear. Deny removes just that viewer; hosting continues. With a fixed QUIC or Raw UDP connection, the code and link still join at once.
- **NVIDIA power helper:** skipped on PCs without an NVIDIA driver, and its error is written to the log when it can't change the setting.
- **Startup:** an unusual character in a launch argument no longer crashes the app.
- **Cleanup:** removed about 800 lines of unused code.

### Downloads

- `VmaX.exe` for Windows
- `VmaX-Android-arm64.apk` for Android ARM64
- `VmaX-Linux-x86_64.AppImage` for any 64-bit Linux, plus `VmaX-Linux-amd64.deb` and `VmaX-Linux-x86_64.rpm`
- `VmaX-Relay-Linux-x86_64.tar.gz` for a self-hosted Linux signaling relay

Earlier GitHub APKs were each signed with a different key, so Android may refuse to update over them. Uninstall the old app first (this removes saved PCs and settings).

See the [regional relay guide](https://github.com/VibeXme/VmaX/blob/v6.0.11/deploy/server/README.md) for self-hosting.
