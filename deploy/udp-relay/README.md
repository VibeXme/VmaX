# Self-hosted UDP relay

`vmax-relay udp` is a small authenticated UDP relay for a cheap VPS. Use it when a direct
host-to-guest connection fails (strict NAT, bad ISP routes).

- Only hosts that know the secret can register (HMAC token, expiry at most 24 h).
- Only the registered host can send out of its port, so it is not an open relay.
- Media is QUIC, end-to-end encrypted between host and guest. The relay never sees plaintext.
- Max 64 hosts. A relay port closes after 60 s without a refresh.

## Command

```
vmax-relay udp --secret <TOKEN> [--bind 0.0.0.0:3479]
```

Prefer the environment variables, so the secret does not show up in `ps`:

- `VMAX_UDP_RELAY_SECRET`: the secret
- `VMAX_UDP_RELAY_BIND`: control bind address (default `0.0.0.0:3479`)

The secret must be at least 16 characters. Generate one with `openssl rand -hex 24`.

## Network

Open in the VPS firewall and the cloud security list:

- UDP `3479` inbound: control port.
- UDP in the OS ephemeral range, one port per active host (Linux: typically `32768-60999`).

## Quick start: Oracle Cloud Always Free (Ubuntu VM)

1. **Create the VM.** Compute > Instances > Create. Pick an Always Free shape (Ampere A1 or
   AMD Micro) with the Ubuntu image. Keep the public IPv4 address.
2. **Open the VCN.** Networking > Virtual Cloud Networks > your VCN > Security Lists > Default
   Security List > Add Ingress Rules. Source `0.0.0.0/0`, protocol UDP, ports `3479` and
   `32768-60999`.
3. **Open the VM firewall.** Oracle's Ubuntu image rejects traffic by default. With ufw:

   ```
   sudo ufw allow 3479/udp
   sudo ufw allow 32768:60999/udp
   ```

   With iptables, insert the rules before the REJECT rule and persist them:

   ```
   sudo iptables -I INPUT -p udp --dport 3479 -j ACCEPT
   sudo iptables -I INPUT -p udp --dport 32768:60999 -j ACCEPT
   sudo apt install -y iptables-persistent && sudo netfilter-persistent save
   ```

## 1-command Docker

Build from the repository root (the Dockerfile copies paths relative to it):

```
docker build -f deploy/server/Dockerfile -t vmax-relay .
```

The image's `ENTRYPOINT` is the binary, so pass only `udp`:

```
docker run -d --name vmax-relay --restart unless-stopped --network host \
  -e VMAX_UDP_RELAY_SECRET=<your-secret> vmax-relay udp
```

`--network host` is required so the ephemeral relay ports are reachable on the VPS address.

## systemd unit

Copy a release build of `vmax-relay` (`cargo build --release --manifest-path relay-server/Cargo.toml`)
to `/usr/local/bin/`, then create `/etc/systemd/system/vmax-relay.service`:

```ini
[Unit]
Description=VmaX self-hosted UDP relay
After=network-online.target
Wants=network-online.target

[Service]
ExecStart=/usr/local/bin/vmax-relay udp
Environment=VMAX_UDP_RELAY_SECRET=<your-secret>
Environment=VMAX_UDP_RELAY_BIND=0.0.0.0:3479
Restart=always
DynamicUser=yes

[Install]
WantedBy=multi-user.target
```

```
sudo systemctl daemon-reload
sudo systemctl enable --now vmax-relay
```

## Verify

```
ss -ulpn | grep 3479
```

`vmax-relay` should be bound to `0.0.0.0:3479`. The log should contain:

```
VmaX UDP relay listening at 0.0.0.0:3479
```

Logs: `journalctl -u vmax-relay -f` (systemd) or `docker logs -f vmax-relay` (Docker).

## Connect VmaX

Host > Settings > Relay > Self-hosted relay: enter `your-vps-ip-or-name:3479` and the same
secret, then Save. Optionally tick Force relay in Host options. Guests need nothing.

## Cost

Oracle Always Free includes 10 TB per month outbound. Relayed 1080p60 at about 12 Mbps is
roughly 5.4 GB per hour, so 10 TB covers about 1,800 hours per month.
