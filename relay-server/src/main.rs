// The app and the standalone relay use the same wire protocol implementation.
#![allow(dead_code)]

#[path = "../../src-tauri/src/signaling.rs"]
mod signaling;
#[path = "../../src-tauri/src/stun.rs"]
mod stun;
#[path = "../../src-tauri/src/vmax_relay_ice.rs"]
mod vmax_relay_ice;
mod regional;
mod udp_relay;
#[path = "../../src-tauri/src/vmax_relay_wire.rs"]
mod vmax_relay_wire;
#[path = "../../src-tauri/src/net/regional_wire.rs"]
mod regional_wire;

#[cfg(test)]
#[path = "../../src-tauri/src/relay_probe.rs"]
mod relay_probe;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    // `vmax-relay udp --secret <TOKEN> [--bind 0.0.0.0:3479]`; env VMAX_UDP_RELAY_SECRET keeps
    // the secret out of the process list.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("udp") {
        let flag = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
        let secret = flag("--secret")
            .or_else(|| std::env::var("VMAX_UDP_RELAY_SECRET").ok())
            .ok_or("usage: vmax-relay udp --secret <TOKEN> [--bind 0.0.0.0:3479]")?;
        let bind = flag("--bind")
            .or_else(|| std::env::var("VMAX_UDP_RELAY_BIND").ok())
            .unwrap_or_else(|| "0.0.0.0:3479".into());
        return udp_relay::run(&bind, secret).await;
    }
    if let Ok(bind) = std::env::var("VMAX_REGIONAL_BIND") {
        return regional::run(&bind).await;
    }
    let port = std::env::var("VMAX_RELAY_PORT")
        .map(|value| value.parse::<u16>())
        .unwrap_or(Ok(8787))?;
    let mut server = signaling::LocalSignalingServer::start(&format!("127.0.0.1:{port}")).await?;
    eprintln!("VmaX relay listening at {}", server.local_addr);
    tokio::signal::ctrl_c().await?;
    server.stop();
    Ok(())
}

#[cfg(test)]
#[path = "../../src-tauri/src/relay_upgrade.rs"]
mod relay_upgrade;
#[cfg(test)]
#[path = "../../src-tauri/src/turn_relay.rs"]
mod turn_relay;
#[cfg(test)]
#[path = "../../src-tauri/src/relay_usage.rs"]
mod relay_usage;
#[cfg(test)]
#[path = "../../src-tauri/src/vmax_relay_client.rs"]
mod vmax_relay_client;
