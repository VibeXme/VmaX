## VmaX 6.0.5

- **Native AV1 & HEVC 4:4:4 Decode on Windows:** Enabled hardware Media Foundation D3D11 decoding for `AV1` (`MFVideoFormat_AV1`) and `HEVC 4:4:4` (`AYUV`) in the native viewer, and fixed `CodecTier::Av1` mapping.
- **Adaptive Micro-Jitter Pacer on Windows:** Replaced the single-slot frame overwrite in the native D3D11 viewer with a bounded 4-frame queue and a 64-frame `p95` arrival-jitter pacer (`0 ms` on LAN, up to `10 ms` on jittery Wi-Fi/WAN), plus a `4 ms` swapchain ready wait so decoded frames are not dropped right before vblank.
- **True 10-bit Swapchain & CAS Presentation:** `HEVC Main10` (`P010`) now presents to a `DXGI_FORMAT_R10G10B10A2_UNORM` swapchain with matching 10-bit FidelityFX CAS sharpening (and automatic `BGRA8` fallback on 8-bit-only displays).

### Downloads

- `VmaX.exe` for Windows
- `VmaX-Android-arm64.apk` for Android ARM64
- `VmaX-Relay-Linux-x86_64.tar.gz` for a self-hosted Linux signaling relay

Android may require a clean install if the APK signing certificate differs from your installed version. Uninstalling removes local app data.

See the [regional relay guide](https://github.com/VibeXme/VmaX/blob/v6.0.5/deploy/server/README.md) for self-hosting.
