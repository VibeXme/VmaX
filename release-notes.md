## VmaX 6.0.9

Focus: a steady stream, a cleaner app, and a Linux build.

- **Linux app:** an AppImage that runs on most distros (download, `chmod +x`, run), plus `.deb` and `.rpm` packages. It works as a viewer.
- **New interface:** a calmer layout with Connect, Host and Friends tabs, grouped settings and a bottom tab bar on phones.
- **Touch controller fits any screen:** buttons are placed from the screen corners and shrink to fit, so no layout or size setting pushes them off screen. The mirrored layout keeps the D-pad and face buttons in the right order.
- **No join prompt:** anyone with your invite link joins straight away. Share the link only with people you trust.
- **Black screen fixed:** when the phone's video decoder restarts mid-stream, the picture now comes back instead of staying black.
- **Keyboard fixed:** if Windows drops the keyboard hook, typing switches back to normal input on its own, and keys held before capture started no longer get stuck.
- **Auto connection over mobile data:** longer timeouts for the relay and direct checks, so 5G connections pick the direct path instead of failing or falling back to the relay.
- **Steadier frame rate:** when the encoder can't keep up with 60 FPS, the host holds a smooth 30 instead of stuttering, and returns to 60 when it can.
- **New defaults:** 1080p, 40 Mbps, sharpness 55.

### Downloads

- `VmaX.exe` for Windows
- `VmaX-Android-arm64.apk` for Android ARM64
- `VmaX-Linux-x86_64.AppImage` for any 64-bit Linux, plus `VmaX-Linux-amd64.deb` and `VmaX-Linux-x86_64.rpm`
- `VmaX-Relay-Linux-x86_64.tar.gz` for a self-hosted Linux signaling relay

Android may require a clean install if the APK signing certificate differs from your installed version. Uninstalling removes local app data.

See the [regional relay guide](https://github.com/VibeXme/VmaX/blob/v6.0.9/deploy/server/README.md) for self-hosting.
