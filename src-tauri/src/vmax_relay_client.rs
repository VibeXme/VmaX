//! Host side of the self-hosted VmaX UDP relay (Tier 3).
//!
//! Registers with `vmax-relay udp`, then behaves like a TURN allocation: the
//! guest sends QUIC to the relayed port, and this `Conn` delivers it here.

use std::{io, net::SocketAddr, sync::Arc, time::Duration};

use tokio::{
    net::UdpSocket,
    sync::{Mutex, mpsc},
    task::JoinHandle,
    time::timeout,
};
use webrtc_util::Conn;

use crate::vmax_relay_wire::{self as wire, Frame};

const REGISTER_TIMEOUT: Duration = Duration::from_millis(1500);
const REFRESH_EVERY: Duration = Duration::from_secs(15);
const TOKEN_LIFETIME_SECS: u64 = 2 * 60 * 60;

pub(crate) struct VmaxRelayConn {
    sock: Arc<UdpSocket>,
    relayed: SocketAddr,
    inbound: Mutex<mpsc::Receiver<(Vec<u8>, SocketAddr)>>,
    tasks: [JoinHandle<()>; 2],
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn register_frame(secret: &[u8], room: &str) -> Vec<u8> {
    let expiry = unix_now() + TOKEN_LIFETIME_SECS;
    Frame::Register { expiry, room, mac: wire::token(secret, room, expiry) }.encode()
}

impl VmaxRelayConn {
    /// `server` is `host:port` of a `vmax-relay udp` instance.
    pub(crate) async fn allocate(server: &str, secret: &str) -> io::Result<Self> {
        if secret.len() < wire::MIN_SECRET_LEN {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "relay secret is too short"));
        }
        let server_addr = tokio::net::lookup_host(server.trim())
            .await?
            .next()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "relay address did not resolve"))?;
        let bind: SocketAddr = if server_addr.is_ipv4() { "0.0.0.0:0".parse().unwrap() } else { "[::]:0".parse().unwrap() };
        let sock = Arc::new(UdpSocket::bind(bind).await?);
        sock.connect(server_addr).await?;
        let room = format!("host-{:016x}", rand::random::<u64>());
        let secret = secret.as_bytes().to_vec();

        sock.send(&register_frame(&secret, &room)).await?;
        let mut buf = vec![0u8; 2048];
        let port = timeout(REGISTER_TIMEOUT, async {
            loop {
                let len = sock.recv(&mut buf).await?;
                match wire::decode(&buf[..len]) {
                    Some(Frame::Allocated { port }) => return Ok(port),
                    Some(Frame::Rejected) => {
                        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "relay refused the shared secret"));
                    }
                    _ => {}
                }
            }
        })
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "relay did not answer"))??;

        let (tx, rx) = mpsc::channel(512);
        let reader = {
            let sock = Arc::clone(&sock);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 2048];
                while let Ok(len) = sock.recv(&mut buf).await {
                    if let Some(Frame::Data { peer, payload }) = wire::decode(&buf[..len]) {
                        // A full queue drops the datagram like a lossy link.
                        let _ = tx.try_send((payload.to_vec(), peer));
                    }
                }
            })
        };
        let refresher = {
            let sock = Arc::clone(&sock);
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(REFRESH_EVERY).await;
                    if sock.send(&register_frame(&secret, &room)).await.is_err() {
                        break;
                    }
                }
            })
        };
        Ok(Self {
            sock,
            relayed: SocketAddr::new(server_addr.ip(), port),
            inbound: Mutex::new(rx),
            tasks: [reader, refresher],
        })
    }
}

impl Drop for VmaxRelayConn {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

#[async_trait::async_trait]
impl Conn for VmaxRelayConn {
    async fn connect(&self, _addr: SocketAddr) -> webrtc_util::Result<()> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "relay conn is unconnected").into())
    }
    async fn recv(&self, buf: &mut [u8]) -> webrtc_util::Result<usize> {
        Ok(self.recv_from(buf).await?.0)
    }
    async fn recv_from(&self, buf: &mut [u8]) -> webrtc_util::Result<(usize, SocketAddr)> {
        let (packet, peer) = self
            .inbound
            .lock()
            .await
            .recv()
            .await
            .ok_or_else(|| io::Error::new(io::ErrorKind::ConnectionAborted, "relay closed"))?;
        let len = packet.len().min(buf.len());
        buf[..len].copy_from_slice(&packet[..len]);
        Ok((len, peer))
    }
    async fn send(&self, _buf: &[u8]) -> webrtc_util::Result<usize> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "use send_to").into())
    }
    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> webrtc_util::Result<usize> {
        let frame = Frame::Send { peer: target, payload: buf }.encode();
        self.sock.send(&frame).await?;
        Ok(buf.len())
    }
    fn local_addr(&self) -> webrtc_util::Result<SocketAddr> {
        Ok(self.relayed)
    }
    fn remote_addr(&self) -> Option<SocketAddr> {
        None
    }
    async fn close(&self) -> webrtc_util::Result<()> {
        for task in &self.tasks {
            task.abort();
        }
        Ok(())
    }
    fn as_any(&self) -> &(dyn std::any::Any + Send + Sync) {
        self
    }
}
