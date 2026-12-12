## VmaX 6.2.6

Focus: VmaX keeps itself up to date.

- **Automatic updates on Windows.** VmaX looks for a new version when it starts and every 6 hours. It downloads the update, checks it against the fingerprint GitHub publishes for the file, and uses it the next time you open VmaX. Press Restart now to switch right away.
- **Never during a session.** VmaX doesn't check or download while you host or join, and it stops a download if a session starts.
- **Android and Linux** show a notice with a Download button, because VmaX can't replace itself there.
- **Get this version yourself once.** 6.2.5 and older can't update themselves, so download 6.2.6 by hand. Later versions arrive on their own.

## VmaX 6.2.5

Focus: control administrator apps from anywhere, and a phone mouse that works in games.

- **VmaX now starts as administrator on Windows.** Windows ignores remote clicks on administrator windows such as Task Manager unless VmaX is an administrator too. Windows asks each time VmaX starts; choose No and VmaX opens normally. Turn it off in Settings with "Run as administrator".
- **What that means for sharing.** While VmaX runs as administrator, anyone you let control this PC can control administrator apps too. Only share invites with people you trust. Windows' own Yes/No prompts and the lock screen still have to be answered at the PC.
- **Android trackpad in games.** Swiping now sends real mouse movement when a game hides its pointer, so the camera keeps turning instead of stopping at the screen edge. Taps are held long enough for games to notice.
- **Left and Right mouse buttons on Android.** Hold one while sliding another finger to drag, or to aim and shoot.
- **The crosshair button works on Android.** It switches the trackpad to game-style movement.

The phone changes were tested with simulated touches, not yet on a real phone.

## VmaX 6.2.4

Focus: fewer visible hitches on 2.4 GHz Wi-Fi, for PC and Android viewers.

- **Wi-Fi stalls are now hidden, not just repaired.** 6.2.3 recovered most lost frames on 2.4 GHz, but they still arrived late and showed as a hitch, because the playback buffer ignored short stalls. The Windows and Android viewers now notice stalls that keep coming back and hold just enough video to cover them (50 ms at most). In simulated busy 2.4 GHz conditions, visible hitches fell from 52 to 10 in 30 seconds; on a weak signal, from 81 to 17.
- **What it costs.** On those simulated 2.4 GHz links the buffer adds about 20 ms of delay (busy) to 40 ms (weak signal). A clean connection gets no extra delay, and a 40 ms internet connection about 1 ms.
- **Resends get time to arrive.** A damaged frame now waits long enough for its missing packets even when the Wi-Fi radio stalls, so far fewer problems end in a full-picture refresh.

These figures come from VmaX's network simulator, not from a real 2.4 GHz network.

## VmaX 6.2.3

Focus: smooth play on 2.4 GHz Wi-Fi, for both the hosting PC and the viewer.

- **Lost Wi-Fi packets are resent instead of freezing the picture.** On a home network VmaX now asks the host to resend the few packets Wi-Fi drops, which takes a few milliseconds. Before, one burst of loss (common on 2.4 GHz) meant waiting for a full-picture refresh. In testing with busy 2.4 GHz conditions, shown frames went from 91% to 99% and full-picture refreshes from 11 to 1, for about 1 ms of extra delay. Over long internet paths, where a resend costs more than it saves, VmaX keeps the previous behavior automatically.
- **Smooth playback on Android over Wi-Fi.** The phone now plays frames at the host's steady rhythm with a small buffer sized to the link, like the Windows viewer already did. On a clean link nothing is added; when Wi-Fi bunches frames up, the phone shows them evenly instead of freezing and then skipping.
- **Android keeps Wi-Fi awake while streaming.** Wi-Fi power saving put the phone's radio to sleep between packets, adding delay spikes. While video is on screen VmaX now holds Wi-Fi in low-latency mode.
- **No more Wi-Fi scan hitches on Windows.** Windows scans for other networks about once a minute, freezing Wi-Fi traffic for about 100 ms each time. During a session VmaX switches Wi-Fi to media streaming mode on the hosting PC and the Windows viewer, and Windows restores the normal settings when the session ends.

## VmaX 6.2.2

- **Always available no longer means always hosting.** With it on, your PC just listens quietly: no screen capture, no encoder. When your phone or another PC on your account taps Connect, the PC starts hosting, the device joins, and hosting stops again a minute after it leaves.

## VmaX 6.2.1

- **Google sign-in on Android and in every download.** Tap Sign in with Google, pick your account in the browser, and VmaX opens again signed in. Email sign-in still works too.
- **Android no longer closes when you sign in.** Every secure web request (account sign-in, settings sync, Cloudflare relay) crashed the Android app; they now use the certificate list built into VmaX.

## VmaX 6.2.0 (not published separately; included in 6.2.1)

- **Sign in on first launch (optional):** create an account with email (or Google, where available) or skip. VmaX works fully without an account.
- **My devices:** PCs signed in with the same account show up on the Connect page. Press Connect: no link, QR code or approval needed. Friends on other accounts still join with your invite link or QR code.
- **Settings saved online:** when you're signed in, your VmaX settings follow you to every device. Your free TURN login syncs too, encrypted with your Sync PIN.
- **Always available:** a hosting PC starts hosting when VmaX opens and again after every session, so your devices connect instantly.
- **Stats overlay:** the stats bar no longer sits in a large black box while streaming on Windows.

## VmaX 6.1.1

- **Stays peer-to-peer:** 6.1.0 could move a working direct connection onto the relay after one slow reading on Wi-Fi, and then never switch back. Direct now wins whenever it connects.
- **Force relay fallback:** with Force relay on and no relay account of your own, VmaX uses the regional relay instead of the slow public one.

## VmaX 6.1.0

Focus: steadier long-distance play, free relays you control, and optional sign-in.

- **Better far-away connections:** VmaX tries a direct path first and only falls back to a relay when the direct path fails or is bad. Stronger error correction keeps the picture clean on lossy links.
- **Free relays, no card needed:** add your own ExpressTURN (1,000 GB a month), Turnix or Metered account in Settings → Relay. Cloudflare and a self-hosted relay are also supported. VmaX never ships anyone else's keys.
- **Cloudflare usage guard:** VmaX counts relay data, warns at 800 GB and pauses Cloudflare at 900 GB a month.
- **Optional account sync:** sign in with Google or email to carry your relay keys to every PC. Keys are encrypted with your Sync PIN before they leave your PC. VmaX still works fully without signing in.
- See SETUP.md for each optional step.

## VmaX 6.0.12

Focus: no more "seizure" picture on bad internet, lower ping on mobile networks, safer public relays.

- **Keyframe storm fixed:** one lost frame used to start a loop of full-picture refreshes (about 3 a second on a 5G link), so the picture kept jumping. Now the viewer waits one round trip before asking again, the host doesn't start a second refresh while one is still on its way, frames queued behind a refresh are no longer thrown away, and a refresh is never cut off halfway. The browser viewer, Windows viewer and phone all got this fix.
- **No broken frames on screen:** after a lost frame, the viewer no longer decodes frames that depend on it, so you see a short pause instead of smeared blocks.
- **Bitrate follows your connection:** the host can now drop below 10 Mbps when the link is congested, ignores normal mobile jitter, and climbs back quickly afterwards instead of staying blurry for a minute.
- **Direct connection behind mobile-carrier NAT:** when the viewer is on 5G/4G, the host now learns the viewer's real address from its probes, so more sessions use the fast direct path instead of a slower relay.
- **No more stuck keys:** key and button releases are no longer lost or applied out of order, so keys don't stay held down on the host.
- **Smoother host:** the host encodes as soon as a new frame is captured instead of on its own timer, and no longer drops to 30 FPS after two brief hiccups.
- **Safer public relays:** relays no longer list room codes anyone can join, and a relay keeps running after a single failed connection.
- **Relay sessions survive:** a session that moved from the relay to a direct path no longer ends on a short gap after the relay closed.
- **Fixes:** the QR scanner now accepts invites from Auto mode; presets no longer switch you to the older connection path; a dropped viewer rejoins automatically; the screen keeps working after a graphics reset; the mouse pointer is drawn into the hardware-encoded stream.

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
