## VmaX 6.0.8

Focus: no account needed, and more connections that hold 60 FPS.

- **No sign-in:** the account login, cloud Computers and Accounts pages are gone. Connect with an invite link, QR code, or a saved computer under Friends. `vmax://` links opened from a browser or chat now join directly.
- **UPnP port mapping:** an internet host now asks its router to open its UDP port and offers that address as an extra direct connection. This gets direct UDP through most home routers even when the other side is behind strict NAT, instead of falling back to the TCP relay.
- **Your own UDP relay (TURN):** Settings → Network & Audio takes a TURN server (for example a free Cloudflare or Metered account). When a direct path is impossible the session stays on UDP instead of the TCP relay, where lost packets stall video.
- **Relay warning:** the stream's diagnostics panel explains when a session is on the TCP relay and how to fix it.

### Downloads

- `VmaX.exe` for Windows
- `VmaX-Android-arm64.apk` for Android ARM64
- `VmaX-Relay-Linux-x86_64.tar.gz` for a self-hosted Linux signaling relay

Android may require a clean install if the APK signing certificate differs from your installed version. Uninstalling removes local app data.

See the [regional relay guide](https://github.com/VibeXme/VmaX/blob/v6.0.8/deploy/server/README.md) for self-hosting.
