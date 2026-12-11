//! "Always available" without hosting: a light iroh listener (no capture, no
//! encoder) that starts hosting when one of the account's devices asks, then
//! answers with the fresh invite. The wake link lives only in the account's own
//! Firestore document, like a live invite does.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use iroh::{
    endpoint::Connection,
    protocol::{AcceptError, ProtocolHandler, Router},
};
use rand::{Rng, distr::Alphanumeric};
use tauri::{AppHandle, Emitter, Manager};

const WAKE_ALPN: &[u8] = b"vmax/wake/1";
const KEY_LEN: usize = 32;
/// Hosting binds an endpoint and opens the capture: allow it time on a slow PC.
const HOST_START_TIMEOUT: Duration = Duration::from_secs(60);

static LISTENER: tokio::sync::Mutex<Option<(Router, String)>> = tokio::sync::Mutex::const_new(None);

#[derive(Debug, Clone)]
struct Wake {
    app: AppHandle,
    key: Arc<str>,
}

impl ProtocolHandler for Wake {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        if let Err(error) = self.answer(&connection).await {
            tracing::debug!(%error, "Wake request refused or failed");
        }
        Ok(())
    }
}

impl Wake {
    async fn answer(&self, connection: &Connection) -> Result<()> {
        let (mut send, mut recv) = tokio::time::timeout(Duration::from_secs(5), connection.accept_bi()).await??;
        let key = tokio::time::timeout(Duration::from_secs(5), recv.read_to_end(KEY_LEN)).await??;
        // Constant-time compare: the key is the only thing guarding this listener.
        let expected = self.key.as_bytes();
        let diff = key.iter().zip(expected).fold(0u8, |acc, (a, b)| acc | (a ^ b));
        ensure!(key.len() == expected.len() && diff == 0, "wrong wake key");
        let _ = self.app.emit("vmax://wake-request", ());
        let invite = wait_for_invite(&self.app).await?;
        send.write_all(invite.as_bytes()).await?;
        send.finish()?;
        // Keep the connection until the device has read the invite.
        let _ = tokio::time::timeout(Duration::from_secs(10), connection.closed()).await;
        Ok(())
    }
}

/// The invite of the hosting session the wake request started (or one already waiting).
async fn wait_for_invite(app: &AppHandle) -> Result<String> {
    let deadline = tokio::time::Instant::now() + HOST_START_TIMEOUT;
    while tokio::time::Instant::now() < deadline {
        if let Ok(snapshot) = crate::commands::get_network_snapshot(app.state()).await
            && snapshot.role == Some(crate::network::SessionRole::Host)
            && snapshot.phase == crate::network::ConnectionPhase::WaitingForPeer
            && let Some(invite) = snapshot.invite_uri
        {
            return Ok(invite);
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    bail!("The PC did not start hosting in time")
}

/// (ticket, key) from `vmax://wake?ticket=…&key=…`.
fn parse_wake_link(link: &str) -> Result<(iroh_tickets::endpoint::EndpointTicket, String)> {
    let url = url::Url::parse(link.trim()).context("Invalid wake link")?;
    ensure!(url.scheme() == "vmax" && url.host_str() == Some("wake"), "Not a wake link");
    let field = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
    let key = field("key").filter(|key| key.len() == KEY_LEN).context("Wake link has no key")?;
    let ticket = super::parse_host_ticket(&field("ticket").context("Wake link has no ticket")?)?;
    Ok((ticket, key))
}

/// Starts (or stops) listening for wake requests. Returns the wake link to publish.
#[tauri::command]
pub async fn wake_listen(app: AppHandle, on: bool) -> Result<Option<String>, String> {
    let mut listener = LISTENER.lock().await;
    if !on {
        if let Some((router, _)) = listener.take() {
            let _ = router.shutdown().await;
        }
        return Ok(None);
    }
    if let Some((_, link)) = listener.as_ref() {
        return Ok(Some(link.clone()));
    }
    let endpoint = super::bind_host().await.map_err(|e| e.to_string())?;
    let key: String = rand::rng().sample_iter(Alphanumeric).take(KEY_LEN).map(char::from).collect();
    let mut link = url::Url::parse("vmax://wake").expect("static URL");
    link.query_pairs_mut()
        .append_pair("ticket", &super::host_ticket(&endpoint))
        .append_pair("key", &key);
    let router = Router::builder(endpoint).accept(WAKE_ALPN, Wake { app, key: key.into() }).spawn();
    let link = link.to_string();
    *listener = Some((router, link.clone()));
    Ok(Some(link))
}

/// Asks an account device to start hosting and returns its invite.
#[tauri::command]
pub async fn wake_device(link: String) -> Result<String, String> {
    async {
        let (ticket, key) = parse_wake_link(&link)?;
        let endpoint = super::bind_client().await?;
        let connection = tokio::time::timeout(Duration::from_secs(25), endpoint.connect(ticket.endpoint_addr().clone(), WAKE_ALPN))
            .await
            .context("The PC did not answer")??;
        let (mut send, mut recv) = connection.open_bi().await?;
        send.write_all(key.as_bytes()).await?;
        send.finish()?;
        let invite = tokio::time::timeout(HOST_START_TIMEOUT + Duration::from_secs(10), recv.read_to_end(8192))
            .await
            .context("The PC did not start hosting in time")??;
        connection.close(0u32.into(), b"done");
        endpoint.close().await;
        let invite = String::from_utf8(invite).context("Invalid invite")?;
        ensure!(invite.starts_with("vmax://join"), "The PC answered with an invalid invite");
        Ok(invite)
    }
    .await
    .map_err(|error: anyhow::Error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh_tickets::Ticket;

    #[test]
    fn wake_links_need_a_key_and_ticket() {
        assert!(parse_wake_link("vmax://join/auto?ticket=x&key=y").is_err());
        assert!(parse_wake_link("vmax://wake?ticket=x").is_err());
        assert!(parse_wake_link(&format!("vmax://wake?ticket=bad&key={}", "k".repeat(KEY_LEN))).is_err());
        assert!(parse_wake_link("vmax://wake?ticket=bad&key=short").is_err());
        let id = iroh::SecretKey::from_bytes(&[7; 32]).public();
        let ticket = iroh_tickets::endpoint::EndpointTicket::new(iroh::EndpointAddr::new(id));
        let link = format!("vmax://wake?ticket={}&key={}", ticket.encode_string(), "k".repeat(KEY_LEN));
        let (parsed, key) = parse_wake_link(&link).expect("valid link");
        assert_eq!((parsed.endpoint_addr().id, key.len()), (id, KEY_LEN));
    }
}
