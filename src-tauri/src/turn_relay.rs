use futures_util::{StreamExt, stream};
use serde::Deserialize;
use serde_json::json;
use std::{io, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{net::UdpSocket, time::timeout};
use turn::client::{Client, ClientConfig};
use url::Url;
use webrtc_util::Conn;
#[path = "turn_tls.rs"]
mod turn_tls;

/// TLS with the bundled Mozilla roots. reqwest's default verifier asks the OS,
/// and on Android that needs JNI setup VmaX never does: the first HTTPS request
/// aborted the app ("rustls-platform-verifier … android.rs:90").
pub(crate) fn webpki_tls() -> rustls::ClientConfig {
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .expect("ring supports the default TLS versions")
        .with_root_certificates(roots)
        .with_no_client_auth()
}

/// Every reqwest client in VmaX goes through this.
pub(crate) fn https() -> reqwest::ClientBuilder {
    reqwest::Client::builder().tls_backend_preconfigured(webpki_tls())
}

const ALLOCATION_TIMEOUT: Duration = Duration::from_millis(1500);
const CLOUDFLARE_TIMEOUT: Duration = Duration::from_secs(2);
// Short-lived: a leaked credential stops working within two hours.
const CLOUDFLARE_TTL_SECONDS: u32 = 7_200;
const MAX_CREDENTIAL_RESPONSE_BYTES: usize = 64 * 1024;
const MAX_TURN_ENDPOINTS: usize = 4;
const TURN_SEND_QUEUE: usize = 256;

#[derive(Deserialize)]
#[serde(untagged)]
enum IceServers {
    /// Cloudflare and Turnix: `{"iceServers": [...]}`.
    Object {
        #[serde(rename = "iceServers")]
        ice_servers: Vec<IceServer>,
    },
    /// Metered: a bare array.
    List(Vec<IceServer>),
}

#[derive(Deserialize)]
struct IceServer {
    urls: IceUrls,
    username: Option<String>,
    credential: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum IceUrls {
    Single(String),
    Multiple(Vec<String>),
}

struct TurnCredentials {
    server: String,
    username: String,
    password: String,
}

fn udp_turn_endpoint(url: &str) -> Option<String> {
    let address = url.strip_prefix("turn:")?;
    let (host, transport) = address
        .split_once('?')
        .unwrap_or((address, "transport=udp"));
    if transport != "transport=udp" || host.contains(['/', '@', '#', '\\']) {
        return None;
    }
    let address = Url::parse(&format!("turn://{host}")).ok()?;
    let host = match address.host()? {
        url::Host::Domain(domain) => domain.to_owned(),
        url::Host::Ipv4(ip) => ip.to_string(),
        url::Host::Ipv6(_) => return None,
    };
    let port = address.port().unwrap_or(3478);
    (port != 0).then(|| format!("{host}:{port}"))
}

impl IceServers {
    fn udp_credentials(self) -> Vec<TurnCredentials> {
        let (Self::Object { ice_servers } | Self::List(ice_servers)) = self;
        let mut endpoints = Vec::<TurnCredentials>::new();
        for entry in ice_servers {
            let (Some(username), Some(password)) = (entry.username, entry.credential) else {
                continue;
            };
            if username.is_empty() || password.is_empty() {
                continue;
            }
            let urls = match entry.urls {
                IceUrls::Single(url) => vec![url],
                IceUrls::Multiple(urls) => urls,
            };
            for url in urls {
                if let Some(server) = udp_turn_endpoint(&url)
                    && !endpoints.iter().any(|entry| entry.server == server)
                {
                    endpoints.push(TurnCredentials {
                        server,
                        username: username.clone(),
                        password: password.clone(),
                    });
                    if endpoints.len() == MAX_TURN_ENDPOINTS {
                        return endpoints;
                    }
                }
            }
        }
        endpoints
    }
}

fn cloudflare_endpoint(key_id: &str) -> Option<Url> {
    if key_id.is_empty()
        || key_id.len() > 128
        || !key_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return None;
    }
    Url::parse(&format!(
        "https://rtc.live.cloudflare.com/v1/turn/keys/{key_id}/credentials/generate-ice-servers"
    ))
    .ok()
}

fn credential_client() -> Option<reqwest::Client> {
    https()
        .timeout(CLOUDFLARE_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()
}

async fn fetch_cloudflare_credentials(endpoint: Url, token: &str) -> Option<Vec<TurnCredentials>> {
    let request = credential_client()?
        .post(endpoint)
        .bearer_auth(token)
        .json(&json!({ "ttl": CLOUDFLARE_TTL_SECONDS }));
    fetch_ice_servers(request).await
}

/// Turnix (free 10 GB/month, no card): short-lived credentials from an API token.
async fn fetch_turnix_credentials(token: &str) -> Option<Vec<TurnCredentials>> {
    let request = credential_client()?
        .post("https://turnix.io/api/v1/credentials/ice")
        .bearer_auth(token)
        .json(&json!({ "ttl": CLOUDFLARE_TTL_SECONDS }));
    fetch_ice_servers(request).await
}

fn metered_endpoint(app: &str, api_key: &str) -> Option<Url> {
    let app = app.trim().trim_end_matches(".metered.live");
    if app.is_empty() || app.len() > 63 || !app.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return None;
    }
    let mut url = Url::parse(&format!("https://{app}.metered.live/api/v1/turn/credentials")).ok()?;
    url.query_pairs_mut().append_pair("apiKey", api_key);
    Some(url)
}

/// Metered (free tier, no card): credentials from the app name and API key.
async fn fetch_metered_credentials(app: &str, api_key: &str) -> Option<Vec<TurnCredentials>> {
    fetch_ice_servers(credential_client()?.get(metered_endpoint(app, api_key)?)).await
}

async fn fetch_ice_servers(request: reqwest::RequestBuilder) -> Option<Vec<TurnCredentials>> {
    let mut response = request.send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if body.len() + chunk.len() > MAX_CREDENTIAL_RESPONSE_BYTES {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    Some(
        serde_json::from_slice::<IceServers>(&body)
            .ok()?
            .udp_credentials(),
    )
}

pub(crate) struct TurnRelay {
    client: Option<Client>,
    allocation: Option<Arc<dyn Conn + Send + Sync>>,
}

/// The host's own relays, read from the local secret store at session start.
#[derive(Debug, Clone, Default)]
pub(crate) struct RelayPlan {
    /// Cloudflare Realtime TURN `(key id, API token)`.
    pub cloudflare: Option<(String, String)>,
    /// Turnix API token (free tier, no card).
    pub turnix: Option<String>,
    /// Metered `(app name, API key)` (free tier, no card).
    pub metered: Option<(String, String)>,
    /// Self-hosted `vmax-relay udp` as `(host:port, shared secret)`.
    pub custom_relay: Option<(String, String)>,
    /// "Force Custom Relay": try the self-hosted relay before Cloudflare.
    pub prefer_custom: bool,
    /// Stop using Cloudflare once this month reaches 900 GB.
    pub pause_cloudflare_at_limit: bool,
}

impl TurnRelay {
    pub(crate) async fn regional(
        domain: &str,
        udp_port: u16,
        tls_port: u16,
        username: String,
        password: String,
    ) -> Option<Self> {
        if let Some(relay) = timeout(
            ALLOCATION_TIMEOUT,
            Self::allocate(
                format!("{domain}:{udp_port}"),
                username.clone(),
                password.clone(),
            ),
        )
        .await
        .ok()
        .and_then(Result::ok)
        {
            return Some(relay);
        }

        timeout(Duration::from_secs(3), async {
            let conn = turn_tls::TlsConn::connect(domain, tls_port).await?;
            let addr = conn.remote_addr().expect("TLS TURN connection has a peer");
            Self::allocate_on(addr.to_string(), username, password, Arc::new(conn)).await
        })
        .await
        .ok()
        .and_then(Result::ok)
    }

    pub(crate) async fn configured(custom: Option<(String, String, String)>, plan: RelayPlan) -> Option<Self> {
        if let Some((url, username, password)) = custom {
            let url = url.trim();
            let url = if url.starts_with("turn:") { url.to_owned() } else { format!("turn:{url}") };
            match udp_turn_endpoint(&url) {
                Some(server) => {
                    if let Some(relay) = Self::first_available(vec![TurnCredentials { server, username, password }]).await {
                        return Some(relay);
                    }
                    tracing::warn!("Custom TURN server did not accept an allocation; trying the built-in fallback");
                }
                None => tracing::warn!(%url, "Custom TURN server must look like turn:host:3478"),
            }
        }
        let custom_relay = || async {
            let (server, secret) = plan.custom_relay.as_ref()?;
            match timeout(ALLOCATION_TIMEOUT * 2, crate::vmax_relay_client::VmaxRelayConn::allocate(server, secret)).await {
                Ok(Ok(conn)) => Some(Self { client: None, allocation: Some(Arc::new(conn)) }),
                Ok(Err(error)) => {
                    tracing::warn!(%error, "Custom VmaX relay did not open a port");
                    None
                }
                Err(_) => {
                    tracing::warn!("Custom VmaX relay did not answer in time");
                    None
                }
            }
        };
        if plan.prefer_custom && let Some(relay) = custom_relay().await {
            return Some(relay);
        }
        let cloudflare = plan.cloudflare.clone().or_else(|| {
            Some((
                std::env::var("VMAX_CLOUDFLARE_TURN_KEY_ID").ok()?,
                std::env::var("VMAX_CLOUDFLARE_TURN_API_TOKEN").ok()?,
            ))
        });
        if let Some((key_id, token)) = cloudflare {
            if crate::relay_usage::cloudflare_paused(plan.pause_cloudflare_at_limit) {
                tracing::warn!("Cloudflare TURN paused: this month's relayed traffic reached 900 GB");
            } else if let Some(endpoint) = cloudflare_endpoint(&key_id)
                && !token.is_empty()
                && let Some(credentials) = fetch_cloudflare_credentials(endpoint, &token).await
                && let Some(mut relay) = Self::first_available(credentials).await
            {
                relay.count_cloudflare_usage();
                return Some(relay);
            } else {
                tracing::debug!("Managed TURN unavailable; trying the configured fallback");
            }
        }
        // Free, no-card providers. They stop at their own monthly cap (HTTP 429), so no local pause.
        if let Some(token) = plan.turnix.as_deref()
            && let Some(credentials) = fetch_turnix_credentials(token).await
            && let Some(relay) = Self::first_available(credentials).await
        {
            return Some(relay);
        }
        if let Some((app, key)) = plan.metered.as_ref()
            && let Some(credentials) = fetch_metered_credentials(app, key).await
            && let Some(relay) = Self::first_available(credentials).await
        {
            return Some(relay);
        }
        if !plan.prefer_custom && let Some(relay) = custom_relay().await {
            return Some(relay);
        }

        Self::first_available(vec![TurnCredentials {
            server: std::env::var("VMAX_TURN_SERVER").ok()?,
            username: std::env::var("VMAX_TURN_USERNAME").ok()?,
            password: std::env::var("VMAX_TURN_PASSWORD").ok()?,
        }])
        .await
    }

    async fn first_available(credentials: Vec<TurnCredentials>) -> Option<Self> {
        stream::iter(credentials)
            .map(|credentials| async move {
                timeout(
                    ALLOCATION_TIMEOUT,
                    Self::allocate(
                        credentials.server,
                        credentials.username,
                        credentials.password,
                    ),
                )
                .await
                .ok()?
                .ok()
            })
            .buffer_unordered(MAX_TURN_ENDPOINTS)
            .filter_map(std::future::ready)
            .next()
            .await
    }

    async fn allocate(server: String, username: String, password: String) -> io::Result<Self> {
        let conn = UdpSocket::bind("0.0.0.0:0").await?;
        crate::stun::tune_media_buffers(&socket2::SockRef::from(&conn))?;
        Self::allocate_on(server, username, password, Arc::new(conn)).await
    }

    async fn allocate_on(
        server: String,
        username: String,
        password: String,
        conn: Arc<dyn Conn + Send + Sync>,
    ) -> io::Result<Self> {
        let client = Client::new(ClientConfig {
            stun_serv_addr: server.clone(),
            turn_serv_addr: server,
            username,
            password,
            realm: String::new(),
            software: String::new(),
            rto_in_ms: 0,
            conn,
            vnet: None,
        })
        .await
        .map_err(io::Error::other)?;
        client.listen().await.map_err(io::Error::other)?;
        let allocation = client.allocate().await.map_err(io::Error::other)?;
        allocation.local_addr().map_err(io::Error::other)?;
        Ok(Self {
            client: Some(client),
            allocation: Some(Arc::new(QueuedSend::new(Arc::new(allocation)))),
        })
    }

    /// Wraps the allocation so its traffic counts toward the monthly Cloudflare budget.
    fn count_cloudflare_usage(&mut self) {
        if let Some(inner) = self.allocation.take() {
            self.allocation = Some(Arc::new(Counted { inner }));
        }
    }

    pub(crate) fn conn(&self) -> Arc<dyn Conn + Send + Sync> {
        Arc::clone(self.allocation.as_ref().expect("successful allocation"))
    }

    pub(crate) fn local_addr(&self) -> Option<SocketAddr> {
        self.allocation.as_ref()?.local_addr().ok()
    }
}

/// Relayed sends go through a bounded queue so a TLS/TCP stall or a TURN permission round trip
/// never blocks the caller's media pump; a full queue drops the packet like a lossy link.
struct QueuedSend {
    inner: Arc<dyn Conn + Send + Sync>,
    queue: tokio::sync::mpsc::Sender<(Vec<u8>, SocketAddr)>,
}

impl QueuedSend {
    fn new(inner: Arc<dyn Conn + Send + Sync>) -> Self {
        let (queue, mut pending) =
            tokio::sync::mpsc::channel::<(Vec<u8>, SocketAddr)>(TURN_SEND_QUEUE);
        let conn = Arc::clone(&inner);
        tokio::spawn(async move {
            while let Some((packet, target)) = pending.recv().await {
                let _ = conn.send_to(&packet, target).await;
            }
        });
        Self { inner, queue }
    }
}

#[async_trait::async_trait]
impl Conn for QueuedSend {
    async fn connect(&self, addr: SocketAddr) -> webrtc_util::Result<()> {
        self.inner.connect(addr).await
    }
    async fn recv(&self, buf: &mut [u8]) -> webrtc_util::Result<usize> {
        self.inner.recv(buf).await
    }
    async fn recv_from(&self, buf: &mut [u8]) -> webrtc_util::Result<(usize, SocketAddr)> {
        self.inner.recv_from(buf).await
    }
    async fn send(&self, buf: &[u8]) -> webrtc_util::Result<usize> {
        self.inner.send(buf).await
    }
    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> webrtc_util::Result<usize> {
        self.queue
            .try_send((buf.to_vec(), target))
            .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "TURN send queue full"))?;
        Ok(buf.len())
    }
    fn local_addr(&self) -> webrtc_util::Result<SocketAddr> {
        self.inner.local_addr()
    }
    fn remote_addr(&self) -> Option<SocketAddr> {
        self.inner.remote_addr()
    }
    async fn close(&self) -> webrtc_util::Result<()> {
        self.inner.close().await
    }
    fn as_any(&self) -> &(dyn std::any::Any + Send + Sync) {
        self
    }
}

/// Counts relayed bytes for the monthly Cloudflare budget.
struct Counted {
    inner: Arc<dyn Conn + Send + Sync>,
}

#[async_trait::async_trait]
impl Conn for Counted {
    async fn connect(&self, addr: SocketAddr) -> webrtc_util::Result<()> {
        self.inner.connect(addr).await
    }
    async fn recv(&self, buf: &mut [u8]) -> webrtc_util::Result<usize> {
        let len = self.inner.recv(buf).await?;
        crate::relay_usage::add(true, len as u64);
        Ok(len)
    }
    async fn recv_from(&self, buf: &mut [u8]) -> webrtc_util::Result<(usize, SocketAddr)> {
        let (len, from) = self.inner.recv_from(buf).await?;
        crate::relay_usage::add(true, len as u64);
        Ok((len, from))
    }
    async fn send(&self, buf: &[u8]) -> webrtc_util::Result<usize> {
        let len = self.inner.send(buf).await?;
        crate::relay_usage::add(true, len as u64);
        Ok(len)
    }
    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> webrtc_util::Result<usize> {
        let len = self.inner.send_to(buf, target).await?;
        crate::relay_usage::add(true, len as u64);
        Ok(len)
    }
    fn local_addr(&self) -> webrtc_util::Result<SocketAddr> {
        self.inner.local_addr()
    }
    fn remote_addr(&self) -> Option<SocketAddr> {
        self.inner.remote_addr()
    }
    async fn close(&self) -> webrtc_util::Result<()> {
        self.inner.close().await
    }
    fn as_any(&self) -> &(dyn std::any::Any + Send + Sync) {
        self
    }
}

impl Drop for TurnRelay {
    fn drop(&mut self) {
        let client = self.client.take();
        let allocation = self.allocation.take();
        let counted = allocation.as_ref().is_some_and(|a| a.as_any().is::<Counted>());
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if let Some(allocation) = allocation {
                    let _ = timeout(Duration::from_secs(1), allocation.close()).await;
                }
                if let Some(client) = client {
                    let _ = client.close().await;
                }
                if counted {
                    crate::relay_usage::flush();
                }
            });
        }
    }
}

/// Settings "Test TURN": one real UDP allocation with the same parser and timeout rules as sessions.
pub(crate) async fn check(server: &str, username: String, password: String) -> Result<Duration, String> {
    let server = server.trim();
    let url = if server.starts_with("turn:") { server.to_owned() } else { format!("turn:{server}") };
    let endpoint = udp_turn_endpoint(&url).ok_or("Use turn:host:3478 over UDP. IPv6 and TCP/TLS are not supported.")?;
    let started = std::time::Instant::now();
    // Longer than ALLOCATION_TIMEOUT: a manual test can wait for a distant relay.
    let relay = timeout(Duration::from_secs(5), TurnRelay::allocate(endpoint, username, password))
        .await
        .map_err(|_| "No answer within 5 s. Check the host, port and firewall.".to_string())?
        .map_err(|error| format!("TURN refused the allocation: {error}"))?;
    drop(relay);
    Ok(started.elapsed())
}

// Do not ask an internet relay to send probes to a peer's advertised LANs.
pub(crate) fn is_public_peer(addr: SocketAddr) -> bool {
    let std::net::IpAddr::V4(ip) = crate::stun::canonical_addr(addr).ip() else {
        return false;
    };
    let [first, second, _, _] = ip.octets();
    addr.port() != 0
        && first != 0
        && first < 224
        && !(first == 100 && (64..=127).contains(&second))
        && !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_documentation()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relay_upgrade::{RelayUpgrade, UdpRoutes};

    #[tokio::test]
    async fn queued_turn_send_never_waits_for_a_stalled_connection() {
        struct Stalled;
        #[async_trait::async_trait]
        impl Conn for Stalled {
            async fn connect(&self, _: SocketAddr) -> webrtc_util::Result<()> { Ok(()) }
            async fn recv(&self, _: &mut [u8]) -> webrtc_util::Result<usize> { std::future::pending().await }
            async fn recv_from(&self, _: &mut [u8]) -> webrtc_util::Result<(usize, SocketAddr)> { std::future::pending().await }
            async fn send(&self, _: &[u8]) -> webrtc_util::Result<usize> { std::future::pending().await }
            async fn send_to(&self, _: &[u8], _: SocketAddr) -> webrtc_util::Result<usize> { std::future::pending().await }
            fn local_addr(&self) -> webrtc_util::Result<SocketAddr> { Ok(([127, 0, 0, 1], 1).into()) }
            fn remote_addr(&self) -> Option<SocketAddr> { None }
            async fn close(&self) -> webrtc_util::Result<()> { Ok(()) }
            fn as_any(&self) -> &(dyn std::any::Any + Send + Sync) { self }
        }
        let conn = QueuedSend::new(Arc::new(Stalled));
        let target = ([192, 0, 2, 1], 3478).into();
        let results = timeout(Duration::from_secs(1), async {
            let mut results = Vec::new();
            for _ in 0..TURN_SEND_QUEUE + 2 {
                results.push(conn.send_to(b"media", target).await.is_ok());
            }
            results
        })
        .await
        .expect("a stalled TURN connection must not block senders");
        assert!(results[0]);
        assert!(!results[TURN_SEND_QUEUE + 1]);
    }

    #[tokio::test]
    async fn test_turn_rejects_unsupported_addresses_before_touching_the_network() {
        for bad in ["turn:[::1]:3478", "turns:relay.example:5349", "turn:relay.example:3478?transport=tcp", "turn:"] {
            assert!(check(bad, String::new(), String::new()).await.is_err(), "{bad} should be refused");
        }
    }
    use crate::signaling::DatagramRoute;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;
    use tokio::sync::watch;
    use turn::{
        auth::StaticAuthHandler,
        relay::relay_static::RelayAddressGeneratorStatic,
        server::{
            Server,
            config::{ConnConfig, ServerConfig},
        },
    };
    use webrtc_util::vnet::net::Net;

    #[test]
    fn free_provider_formats_parse_to_udp_turn_endpoints() {
        // Metered returns a bare array with single-string urls.
        let metered: IceServers = serde_json::from_value(json!([
            {"urls": "stun:standard.relay.metered.ca:80"},
            {"urls": "turn:standard.relay.metered.ca:80", "username": "u", "credential": "p"},
            {"urls": "turn:standard.relay.metered.ca:443?transport=tcp", "username": "u", "credential": "p"}
        ])).unwrap();
        let endpoints = metered.udp_credentials();
        assert_eq!(endpoints.len(), 1);
        assert_eq!(endpoints[0].server, "standard.relay.metered.ca:80");
        // Turnix uses the iceServers object with url arrays.
        let turnix: IceServers = serde_json::from_value(json!({"iceServers": [
            {"urls": ["stun:stun.turnix.io:3478"]},
            {"username": "id", "credential": "c", "urls": ["turn:us-west.turnix.io:3478?transport=udp", "turns:us-west.turnix.io:443?transport=tcp"]}
        ], "expiresAt": "2026-10-30T13:00:00.000Z"})).unwrap();
        assert_eq!(turnix.udp_credentials()[0].server, "us-west.turnix.io:3478");
        // App names cannot redirect the request elsewhere.
        assert!(metered_endpoint("myapp", "k").unwrap().as_str().starts_with("https://myapp.metered.live/"));
        assert!(metered_endpoint("evil.com/x", "k").is_none());
    }

    #[test]
    fn cloudflare_credentials_use_only_supported_udp_addresses() {
        assert!(cloudflare_endpoint("../invalid").is_none());
        assert_eq!(
            cloudflare_endpoint("test-key").unwrap().host_str(),
            Some("rtc.live.cloudflare.com")
        );
        let credentials = serde_json::from_value::<IceServers>(json!({
            "iceServers": [
                {"urls": "stun:stun.example.test:3478"},
                {"urls": [
                    "turns:turn.example.test:5349?transport=tcp",
                    "turn:turn.example.test:3478?transport=tcp",
                    "turn:turn.example.test",
                    "turn:turn.example.test:3478?transport=udp",
                    "turn:turn.example.test:53?transport=udp",
                    "turn:invalid@turn.example.test:3478",
                ], "username": "viewer", "credential": "temporary"},
                {"urls": "turn:192.0.2.1:3478", "username": "", "credential": "invalid"},
            ]
        }))
        .unwrap()
        .udp_credentials();
        assert_eq!(credentials.len(), 2);
        assert_eq!(credentials[0].server, "turn.example.test:3478");
        assert_eq!(credentials[1].server, "turn.example.test:53");
    }

    #[tokio::test]
    async fn managed_credentials_authenticate_and_carry_media_on_a_real_turn_allocation() {
        let server_socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let server_addr = server_socket.local_addr().unwrap();
        let server = Server::new(ServerConfig {
            conn_configs: vec![ConnConfig {
                conn: Arc::new(server_socket),
                relay_addr_generator: Box::new(RelayAddressGeneratorStatic {
                    relay_address: "127.0.0.1".parse().unwrap(),
                    address: "127.0.0.1".into(),
                    net: Arc::new(Net::new(None)),
                }),
            }],
            realm: "vmax-test".into(),
            auth_handler: Arc::new(
                StaticAuthHandler::new([("viewer".into(), "test-password".into())].into()).unwrap(),
            ),
            channel_bind_timeout: Duration::ZERO,
            alloc_close_notify: None,
        })
        .await
        .unwrap();

        timeout(Duration::from_secs(5), async {
            let idle_turn = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let idle_turn_addr = idle_turn.local_addr().unwrap();
            let http = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let endpoint = Url::parse(&format!(
                "http://{}/credentials",
                http.local_addr().unwrap()
            ))
            .unwrap();
            let provider = tokio::spawn(async move {
                let (mut connection, _) = http.accept().await.unwrap();
                let mut request = Vec::new();
                BufReader::new(&mut connection)
                    .read_until(b'}', &mut request)
                    .await
                    .unwrap();
                let request = String::from_utf8(request).unwrap();
                assert!(request.starts_with("POST /credentials HTTP/1.1\r\n"));
                assert!(
                    request
                        .to_ascii_lowercase()
                        .contains("\r\nauthorization: bearer token\r\n")
                );
                assert!(request.ends_with(r#"{"ttl":7200}"#));
                let body = json!({"iceServers": [{
                    "urls": [format!("turn:{idle_turn_addr}"), format!("turn:{server_addr}")],
                    "username": "viewer",
                    "credential": "test-password"
                }]});
                let body = body.to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                connection.write_all(response.as_bytes()).await.unwrap();
            });
            let credentials = fetch_cloudflare_credentials(endpoint, "token")
                .await
                .unwrap();
            provider.await.unwrap();
            let relay = TurnRelay::first_available(credentials).await.unwrap();
            let turn_addr = relay.local_addr().unwrap();
            let peer = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
            let peer_addr = peer.local_addr().unwrap();
            let host_app = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let peer_app = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let host_bridge = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
            let peer_bridge = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
            host_bridge
                .connect(host_app.local_addr().unwrap())
                .await
                .unwrap();
            peer_bridge
                .connect(peer_app.local_addr().unwrap())
                .await
                .unwrap();
            let (_key_tx, key) = watch::channel(Some([31; 32]));
            let (host_path, mut host_rx) = watch::channel(None);
            let (peer_path, mut peer_rx) = watch::channel(None);
            let host_receive = tokio::spawn(
                RelayUpgrade {
                    udp: relay.conn(),
                    candidates: vec![peer_addr],
                    fallback_candidate: None,
                    host: true,
                    key: key.clone(),
                    path: host_path,
                }
                .receive(host_bridge),
            );
            let peer_receive = tokio::spawn(
                RelayUpgrade {
                    udp: peer.clone(),
                    candidates: vec![],
                    fallback_candidate: Some(turn_addr),
                    host: false,
                    key,
                    path: peer_path,
                }
                .receive(peer_bridge),
            );

            assert_eq!(
                *host_rx.wait_for(Option::is_some).await.unwrap(),
                Some(peer_addr)
            );
            assert_eq!(
                *peer_rx.wait_for(Option::is_some).await.unwrap(),
                Some(turn_addr)
            );
            let routes = UdpRoutes {
                direct: (None, watch::channel(None).1),
                turn: (Some(relay.conn()), host_rx),
            };
            assert!(
                tokio::spawn(async move { routes.try_send(b"host media").await })
                    .await
                    .unwrap()
            );
            peer.send_to(b"peer input", turn_addr).await.unwrap();
            let mut packet = [0; 32];
            let size = peer_app.recv(&mut packet).await.unwrap();
            assert_eq!(&packet[..size], b"host media");
            let size = host_app.recv(&mut packet).await.unwrap();
            assert_eq!(&packet[..size], b"peer input");
            host_receive.abort();
            peer_receive.abort();
        })
        .await
        .unwrap();
        server.close().await.unwrap();
    }
}
