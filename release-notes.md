## VmaX 6.0.6

- **NVENC Reference Picture Invalidation (RPI):** Enabled 4-frame DPB (`REF_4`) on NVENC hardware that supports `SUPPORT_REF_PIC_INVALIDATION` and wired `nvEncInvalidateRefFrames` directly into the host loss-recovery path. Short packet-loss gaps (1-3 frames) now recover cleanly in one RTT against the viewer's last intact frame with no IDR bandwidth spike and no multi-frame intra-refresh smear, falling back automatically to intra-refresh or IDR on wider gaps.

### Downloads

- `VmaX.exe` for Windows
- `VmaX-Android-arm64.apk` for Android ARM64
- `VmaX-Relay-Linux-x86_64.tar.gz` for a self-hosted Linux signaling relay

Android may require a clean install if the APK signing certificate differs from your installed version. Uninstalling removes local app data.

See the [regional relay guide](https://github.com/VibeXme/VmaX/blob/v6.0.6/deploy/server/README.md) for self-hosting.
