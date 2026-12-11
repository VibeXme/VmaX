//! Wire format of the self-hosted VmaX UDP relay (`vmax-relay udp`).
//!
//! Shared by the app (host side) and relay-server through `#[path]`.
//! A host registers with an HMAC token derived from the relay's shared secret;
//! the relay then opens one UDP port for that host. Datagrams any peer sends
//! to that port reach the host as `Data`, and the host answers with `Send`.
//! The relay only forwards `Send` from the registered host address, so it can
//! never be used as an open relay.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use ring::hmac;

pub const MAGIC: &[u8; 5] = b"VMXR1";
/// Longest a registration token stays valid.
pub const MAX_TOKEN_LIFETIME_SECS: u64 = 24 * 60 * 60;
pub const MIN_SECRET_LEN: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame<'a> {
    /// Host -> relay: claim (or refresh) a relayed port.
    Register { expiry: u64, room: &'a str, mac: [u8; 32] },
    /// Relay -> host: the relayed port is open.
    Allocated { port: u16 },
    /// Relay -> host: a peer sent `payload` to the relayed port.
    Data { peer: SocketAddr, payload: &'a [u8] },
    /// Host -> relay: send `payload` from the relayed port to `peer`.
    Send { peer: SocketAddr, payload: &'a [u8] },
    /// Relay -> host: registration refused (bad token or relay full).
    Rejected,
}

const REGISTER: u8 = 1;
const ALLOCATED: u8 = 2;
const DATA: u8 = 3;
const SEND: u8 = 4;
const REJECTED: u8 = 5;

/// Token a host presents for `room` until `expiry` (unix seconds).
pub fn token(secret: &[u8], room: &str, expiry: u64) -> [u8; 32] {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret);
    let mut ctx = hmac::Context::with_key(&key);
    ctx.update(b"vmax-relay-v1");
    ctx.update(&expiry.to_be_bytes());
    ctx.update(room.as_bytes());
    let tag = ctx.sign();
    let mut out = [0u8; 32];
    out.copy_from_slice(tag.as_ref());
    out
}

/// Checks a registration in constant time; also rejects expired or far-future tokens.
pub fn verify(secret: &[u8], room: &str, expiry: u64, mac: &[u8; 32], now: u64) -> bool {
    if expiry < now || expiry > now + MAX_TOKEN_LIFETIME_SECS || room.is_empty() {
        return false;
    }
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret);
    let mut msg = Vec::with_capacity(13 + 8 + room.len());
    msg.extend_from_slice(b"vmax-relay-v1");
    msg.extend_from_slice(&expiry.to_be_bytes());
    msg.extend_from_slice(room.as_bytes());
    hmac::verify(&key, &msg, mac).is_ok()
}

fn put_addr(out: &mut Vec<u8>, addr: SocketAddr) {
    match addr.ip() {
        IpAddr::V4(ip) => {
            out.push(4);
            out.extend_from_slice(&ip.octets());
        }
        IpAddr::V6(ip) => {
            out.push(6);
            out.extend_from_slice(&ip.octets());
        }
    }
    out.extend_from_slice(&addr.port().to_be_bytes());
}

fn take_addr(bytes: &[u8]) -> Option<(SocketAddr, &[u8])> {
    let (&family, rest) = bytes.split_first()?;
    let (ip, rest) = match family {
        4 => {
            let octets: [u8; 4] = rest.get(..4)?.try_into().ok()?;
            (IpAddr::V4(Ipv4Addr::from(octets)), &rest[4..])
        }
        6 => {
            let octets: [u8; 16] = rest.get(..16)?.try_into().ok()?;
            (IpAddr::V6(Ipv6Addr::from(octets)), &rest[16..])
        }
        _ => return None,
    };
    let port = u16::from_be_bytes(rest.get(..2)?.try_into().ok()?);
    Some((SocketAddr::new(ip, port), &rest[2..]))
}

impl Frame<'_> {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        match self {
            Frame::Register { expiry, room, mac } => {
                out.push(REGISTER);
                out.extend_from_slice(&expiry.to_be_bytes());
                out.push(room.len().min(255) as u8);
                out.extend_from_slice(&room.as_bytes()[..room.len().min(255)]);
                out.extend_from_slice(mac);
            }
            Frame::Allocated { port } => {
                out.push(ALLOCATED);
                out.extend_from_slice(&port.to_be_bytes());
            }
            Frame::Data { peer, payload } | Frame::Send { peer, payload } => {
                out.push(if matches!(self, Frame::Data { .. }) { DATA } else { SEND });
                put_addr(&mut out, *peer);
                out.extend_from_slice(payload);
            }
            Frame::Rejected => out.push(REJECTED),
        }
        out
    }
}

pub fn decode(bytes: &[u8]) -> Option<Frame<'_>> {
    let rest = bytes.strip_prefix(MAGIC.as_slice())?;
    let (&kind, rest) = rest.split_first()?;
    match kind {
        REGISTER => {
            let expiry = u64::from_be_bytes(rest.get(..8)?.try_into().ok()?);
            let len = usize::from(*rest.get(8)?);
            let room = std::str::from_utf8(rest.get(9..9 + len)?).ok()?;
            let mac: [u8; 32] = rest.get(9 + len..9 + len + 32)?.try_into().ok()?;
            Some(Frame::Register { expiry, room, mac })
        }
        ALLOCATED => Some(Frame::Allocated { port: u16::from_be_bytes(rest.get(..2)?.try_into().ok()?) }),
        DATA | SEND => {
            let (peer, payload) = take_addr(rest)?;
            Some(if kind == DATA { Frame::Data { peer, payload } } else { Frame::Send { peer, payload } })
        }
        REJECTED => Some(Frame::Rejected),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        let mac = token(b"0123456789abcdef", "ABCD-1234", 100);
        let peer: SocketAddr = "[2001:db8::7]:4433".parse().unwrap();
        for frame in [
            Frame::Register { expiry: 100, room: "ABCD-1234", mac },
            Frame::Allocated { port: 50_001 },
            Frame::Data { peer, payload: b"quic" },
            Frame::Send { peer: "1.2.3.4:9".parse().unwrap(), payload: b"" },
            Frame::Rejected,
        ] {
            assert_eq!(decode(&frame.encode()), Some(frame));
        }
        assert_eq!(decode(b"VMXR1\x09"), None);
        assert_eq!(decode(b"junk"), None);
    }

    #[test]
    fn only_the_right_secret_and_a_live_token_pass() {
        let secret = b"a-long-shared-secret";
        let mac = token(secret, "room", 1_000);
        assert!(verify(secret, "room", 1_000, &mac, 900));
        assert!(!verify(b"another-secret-xx", "room", 1_000, &mac, 900), "wrong secret");
        assert!(!verify(secret, "other", 1_000, &mac, 900), "token is bound to its room");
        assert!(!verify(secret, "room", 1_000, &mac, 1_001), "expired");
        assert!(!verify(secret, "room", 1_000 + MAX_TOKEN_LIFETIME_SECS + 1, &token(secret, "room", 1_000 + MAX_TOKEN_LIFETIME_SECS + 1), 0), "too far ahead");
    }
}
