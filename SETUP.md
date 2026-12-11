# VmaX setup: everything you do by hand

VmaX works with **no setup at all**: install, press Host, send the invite, and your friend presses Join. Everything below is optional and makes far-away or difficult connections better.

| What | Who | Needed? | Cost |
|---|---|---|---|
| 1. Free relay account | Host only | Recommended for long distances | Free, no card |
| 2. Account sync (sign in) | Anyone | Optional | Free |
| 3. Google sign-in | Developer, once | Optional | Free |
| 4. Self-hosted relay | Host only | Optional | Free VPS |
| 5. Cloudflare TURN | Host only | Optional | Needs a card on file |

Guests never need any of this.

---

## 1. Free relay (host, about 3 minutes)

The relay is only used when a direct connection fails or is bad.

**ExpressTURN (best: 1,000 GB a month free)**
1. Go to https://expressturn.com and sign up for the **Free** plan.
2. In its dashboard, copy the **server address**, **username** and **password**.
3. In VmaX, open Settings → **Relay** → Free relays → 1. ExpressTURN, and paste the three values. They save as you type.

**Turnix (backup: 10 GB a month free)**
1. Go to https://turnix.io, sign up, and create an **API token**.
2. In VmaX, open Settings → Relay → 2. Turnix, paste the token, and press **Save**.

**Metered (small backup)**
1. Sign up at https://dashboard.metered.ca/signup and create a TURN app.
2. In VmaX, open Settings → Relay → 3. Metered. Paste the **app name** (the part before `.metered.live`) and the **API key**, then press **Save**.

VmaX tries these in order and uses the first one that answers. One hour of 1080p60 relayed at 12 Mbps uses about 5.4 GB.

---

## 2. Account sync (keeps relay keys on all your PCs)

**One-time setup on each PC (until this is built into a release):**
1. Open https://console.firebase.google.com → project **vmax-sync** → ⚙ Project settings → General.
2. Copy **Web API Key**.
3. Open `%LOCALAPPDATA%\com.vmax.app\firebase.config.json` in Notepad. Replace `PASTE_WEB_API_KEY_HERE` with the key and save.
4. Restart VmaX.

**Use it:**
1. Open Settings → Relay → Account sync.
2. Type a **Sync PIN** of 6 or more characters. Pick one you'll remember: it can't be recovered.
3. **Create account**, or **Sign in**, or **Sign in with Google** (once part 3 is done).
4. On the first PC, add your relay keys (part 1), then press **Upload**.
5. On every other PC, type the same PIN and sign in. Your relay keys come over automatically.

Firebase only ever stores your keys encrypted with your PIN.

---

## 3. Google sign-in (already done for project vmax-sync)

Already set up:
- Desktop OAuth client **VmaX desktop** created; its Client ID is already in your local `firebase.config.json`.
- Audience is External and In production, so any Google account can sign in.
- The client ID is safelisted in Firebase → Google provider.

Left for you, once:
1. Paste the client's **Client secret** into `googleClientSecret` in `%LOCALAPPDATA%\com.vmax.app\firebase.config.json`. Google says this secret is not confidential for desktop apps.
   - If you closed the dialog without copying it, open https://console.cloud.google.com/auth/clients?project=vmax-sync → VmaX desktop → **Add secret**.
2. Restart VmaX.

To recreate it in another project: Google Cloud → Google Auth Platform → Clients → Create client → **Desktop app**. Then safelist the Client ID in Firebase → Authentication → Sign-in method → Google.

**For a public release:** put the same values in the build environment instead (`VMAX_FIREBASE_API_KEY`, `VMAX_FIREBASE_PROJECT_ID`, `VMAX_GOOGLE_CLIENT_ID`, `VMAX_GOOGLE_CLIENT_SECRET`; see `.env.example`). Never commit them. Every user then gets sign-in with no file to edit.

---

## 4. Self-hosted relay (optional)

Run `vmax-relay udp --secret <TOKEN>` on a free VPS. See `deploy/udp-relay/README.md`. Then in VmaX, open Settings → Relay → Self-hosted relay, enter `your-server:3479` and the secret, and press Save.

## 5. Cloudflare TURN (optional, needs a card)

Free up to 1,000 GB a month, but Cloudflare asks for a payment card before turning it on. In VmaX, open Settings → Relay → Cloudflare and follow the 3 steps. VmaX warns you at 800 GB and pauses Cloudflare at 900 GB.

---

## Quick test with a friend

1. Both PCs run the same VmaX version.
2. The host presses **Host** and sends the invite. The friend pastes it and presses **Join Stream**.
3. Open the overlay. **Direct IPv6** or **Direct IPv4** is best. **Relay** means the backup is working.
4. If the host is on 2.4 GHz Wi-Fi: use Ethernet or 5 GHz. A relay can't fix bad Wi-Fi.
