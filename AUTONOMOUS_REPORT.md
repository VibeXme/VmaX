# Autonomous run: far-distance P2P, BYO relay, optional sync

Branch: `feat/far-distance-p2p-byo-relay-sync` (from `main` b3fea52). `main` was not touched.

## Commits

1. **Phase 1:** stronger FEC floor, input redundancy helpers, path telemetry.
2. **Phases 2–3:** host BYO relays (Cloudflare TURN, `vmax-relay udp`), path policy, optional encrypted sync.
3. **Report:** this file.

## What changed

### Phase 1: direct path

- **Already present, kept:**
  - Dual-stack sockets with IPv6 candidates preferred.
  - UDP keepalives every 200 ms.
  - Hole punching with port prediction.
  - NVENC with 0 B-frames, ULL tuning, intra refresh and CBR at 1-frame VBV.
  - Frame pacing over 60% of the frame interval.
- **STUN:** Cloudflare is now first in the list, then Google.
- **FEC:** adaptive parity now stays between 10% and 25%. The default is 12%, raised to 12% minimum when RTT ≥ 45 ms or jitter ≥ 4 ms.
- **Input:** the QUIC path now sends mouse motion with redundancy, reusing the hybrid path's `motion::History`, which resends the last 2 relative moves in every datagram. Clicks and keys stay on the reliable stream.
- **Bitrate:** the default is now 12 Mbps, inside the 8–12 Mbps target for long distances.
- **Overlay:** shows Direct IPv6, Direct IPv4 or Relay, plus RTT, jitter (RFC 3550 style), loss, bitrate and FPS.
- **Not added: birthday-paradox port probing.** It sends hundreds of probes, looks like a port scan to ISPs, and the existing port predictor already covers sequential-allocation NATs. When direct fails, the relay tiers below take over.

### Phase 2: relay tiers

- **Tier 1, direct:** unchanged and always tried first.
- **Tier 2, the host's own Cloudflare Realtime TURN key** (Settings → Relay):
  - Mints credentials that last 2 hours (TTL 7200 s).
  - The guest needs no setup. The host holds the allocation, and the guest only receives the relayed address, so keys never go into invites.
  - Monthly usage is counted on the host: a warning at 800 GB, and an optional pause at 900 GB (on by default).
- **Free relays that need no card** (Settings → Relay → "Free relays"). Each host adds their own free account; nothing is shared or built into the app.

  | Provider | Free per month | What the host enters |
  |---|---|---|
  | ExpressTURN | 1,000 GB | Server, username and password, saved into the existing custom TURN fields. Tried first. |
  | Turnix | 10 GB | API token. VmaX fetches 2-hour credentials. |
  | Metered | small trial tier | App name and API key. VmaX fetches credentials. |

  - These providers enforce their own monthly limits (Turnix answers HTTP 429), so VmaX doesn't pause them itself.
  - Cloudflare is now labelled optional in the app, because it needs a card on file.
  - Order tried: custom TURN (ExpressTURN) → the self-hosted relay, when Force relay is on → Cloudflare → Turnix → Metered → the self-hosted relay → the env fallback. The app's built-in regional relay grant, when the server offers one, is still tried before all of these on the auto path.
- **Tier 3, a self-hosted relay:** `vmax-relay udp --secret <TOKEN>`.
  - Hosts register with an HMAC-SHA256 token tied to an expiry (at most 24 h).
  - Only the registered host can send out of its port, so it can't be used as an open relay.
  - Limits: 64 hosts, and idle ports close after 60 s.
  - Deploy guide: `deploy/udp-relay/README.md`.
- **Path choice:** direct wins whenever it connects; the relay is used only when direct fails or Force relay is on. (An earlier RTT-based fallback was removed: one slow handshake reading on Wi-Fi kept sessions on the relay.)
  - "Force relay" (the existing host toggle) tries the self-hosted relay first.
  - Limit: the choice is made when the session starts. Moving a live QUIC connection to another path mid-session is not done.
- **Secrets:** stored on the host in a DPAPI-sealed file (`relay-secrets.bin`; owner-only 0600 outside Windows). The webview can only ask whether a key is saved. It never reads the key.

### Phase 3: optional sync (`cloud_sync.rs`)

- **Firebase Auth REST:** email/password, or Google through a loopback PKCE sign-in.
- **Firestore REST:** a single document, `/users/{uid}`.
- **No** Cloud Functions, **no** service-account keys. VmaX works fully offline and without signing in.
- **Encryption:** relay secrets are encrypted with AES-256-GCM, using a key derived from the Sync PIN with PBKDF2-HMAC-SHA256 (600k rounds). The uid is authenticated data, so a backup copied into another account won't decrypt. Firestore only ever sees ciphertext plus usage numbers.
- **When Firestore is used:** only on an explicit Upload or Restore. Sessions never read it.
- **Files:**
  - `firebase/firestore.rules` allows `request.auth != null && request.auth.uid == userId` on `/users/{userId}` and denies everything else.
  - `firebase.config.example.json` and `.env.example`.
  - `.env` and `firebase.config.json` are in `.gitignore`.

## Commands and results

Run from the repo root:

```powershell
cd src-tauri; cargo check --lib                      # clean, no warnings
cd src-tauri; cargo test --lib --locked -- --skip concurrent_direct_and_relay_streams_survive_repeated_frame_gaps
cargo test --locked --manifest-path relay-server/Cargo.toml   # 34 passed
cargo build --release --locked --manifest-path relay-server/Cargo.toml   # ok
npx tsc --noEmit                                       # ok
node tools/check-presets.mts                           # presets OK
npm run tauri -- build --no-bundle                     # ok: src-tauri/target/release/vmax.exe
```

- **App lib tests:** 306 passed, 0 failed, 3 ignored. One older test expected the 2% FEC floor and was updated to the new 10% floor.
- **Skipped test:** `concurrent_direct_and_relay_streams_survive_repeated_frame_gaps` needs inbound UDP, which the local firewall blocks.

Tests added:

- **FEC under random loss** (`protocol::fec_loss_tests`), delivery measured at 5%, 10% and 15% loss.
  - **What it checks:**
    - Every frame whose blocks lost no more packets than they had parity packets is delivered byte-identical.
    - At 5% loss, at least 80% of frames arrive.
  - **Measured delivery:**

    | Loss | Frames delivered |
    |---|---|
    | 5% | 85% |
    | 10% | 50% |
    | 15% | 21% |
  - **Limit:** these numbers are for 35-packet frames with two parity packets per 16-packet block.
- **Encrypted sync** (`cloud_sync::tests`):
  - the PIN round-trip;
  - rejection of a wrong PIN, a different uid, or tampered ciphertext;
  - a fresh salt and nonce on every seal;
  - checks that the Firestore document holds only ciphertext.
- **Relay secret auth and loopback forwarding** (`relay-server udp_relay::tests`), including the app's `VmaxRelayConn`.
- **Monthly usage** (`relay_usage::tests`): month math and the 800/900 GB thresholds.

Secret audit: the regex scan of `git diff b3fea52..HEAD` for API keys, tokens, PEM blocks and long hex strings found nothing. The only secrets in tests are made-up test strings.

## 2-minute test checklist (Panagarh ↔ Durgapur)

1. Both PCs run the new build. The host opens Settings → Relay and confirms its keys show as saved (optional).
2. The host clicks Host and the guest joins with the invite.
3. Open the overlay and check the path label:
   - **Direct IPv6** or **Direct IPv4** is ideal.
   - **Relay** means direct failed or was lossy.
4. Play for 60 s. Check: RTT under 40 ms, jitter under 5 ms, loss under 1%, steady 60 FPS, and bitrate at about 12 Mbps.
5. If you see stutter on direct, tick **Force relay** in Host options, start again, and compare the numbers.
6. On the host, check Settings → Relay → usage. It should only grow when the path label says Relay.
