## VmaX 6.0.10

Focus: hold 1080p at 60 FPS.

- **NVIDIA GPUs stay at full speed while hosting:** VmaX now sets NVIDIA's "Prefer maximum performance" power mode for itself (its own "VmaX" driver profile, nothing else is changed). On a quiet desktop the GPU used to clock down until encoding took 20 ms a frame and the stream fell to 30 FPS; it now stays around 6–7 ms and holds 60 FPS. Laptops with two GPUs keep capturing the screen normally.
- **Phone decoder recovers in a blink:** when an Android hardware decoder stops taking frames, VmaX restarts it after 0.2 s instead of freezing for 2 s and then switching to the slower WebView decoder for the rest of the session. An occasional stall no longer costs smooth video for good.
- **Host page text:** now says that anyone with the invite link joins right away.

### Downloads

- `VmaX.exe` for Windows
- `VmaX-Android-arm64.apk` for Android ARM64
- `VmaX-Linux-x86_64.AppImage` for any 64-bit Linux, plus `VmaX-Linux-amd64.deb` and `VmaX-Linux-x86_64.rpm`
- `VmaX-Relay-Linux-x86_64.tar.gz` for a self-hosted Linux signaling relay

Android may require a clean install if the APK signing certificate differs from your installed version. Uninstalling removes local app data.

See the [regional relay guide](https://github.com/VibeXme/VmaX/blob/v6.0.10/deploy/server/README.md) for self-hosting.
