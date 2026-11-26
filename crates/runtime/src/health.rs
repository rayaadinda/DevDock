use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

use devdock_core::HealthProbe;
use tokio::net::TcpStream;
use tokio::time::timeout;

/// Result of running one non-blocking service health check.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProbeOutcome {
    pub healthy: bool,
    pub latency_ms: Option<u32>,
}

impl ProbeOutcome {
    /// Creates a `ProbeOutcome`.
    pub fn new(healthy: bool, latency_ms: Option<u32>) -> Self {
        Self {
            healthy,
            latency_ms,
        }
    }
}

/// Evaluates `probe` with short non-blocking timeouts suitable for the 2-second poll tick.
pub async fn run_health_probe(
    client: &reqwest::Client,
    probe: &HealthProbe,
    process_alive: bool,
    stdout_matched: bool,
) -> ProbeOutcome {
    match probe {
        HealthProbe::TcpPort { port } => probe_tcp_port(*port).await,
        HealthProbe::Http {
            url,
            expected_status,
        } => probe_http(client, url, *expected_status).await,
        HealthProbe::StdoutRegex { .. } => ProbeOutcome::new(process_alive && stdout_matched, None),
        HealthProbe::ProcessAlive => ProbeOutcome::new(process_alive, None),
    }
}

async fn probe_tcp_port(port: u16) -> ProbeOutcome {
    let start = Instant::now();
    let v4 = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    if matches!(
        timeout(Duration::from_millis(500), TcpStream::connect(v4)).await,
        Ok(Ok(_))
    ) {
        let ms = start.elapsed().as_millis().min(u32::MAX as u128) as u32;
        return ProbeOutcome::new(true, Some(ms));
    }

    let v6 = SocketAddr::from((Ipv6Addr::LOCALHOST, port));
    if matches!(
        timeout(Duration::from_millis(500), TcpStream::connect(v6)).await,
        Ok(Ok(_))
    ) {
        let ms = start.elapsed().as_millis().min(u32::MAX as u128) as u32;
        return ProbeOutcome::new(true, Some(ms));
    }

    ProbeOutcome::new(false, None)
}

async fn probe_http(client: &reqwest::Client, url: &str, expected_status: u16) -> ProbeOutcome {
    let start = Instant::now();
    let response = match timeout(Duration::from_millis(900), client.get(url).send()).await {
        Ok(Ok(res)) => res,
        _ => return ProbeOutcome::new(false, None),
    };
    let ms = start.elapsed().as_millis().min(u32::MAX as u128) as u32;
    let healthy = response.status().as_u16() == expected_status;
    ProbeOutcome::new(healthy, Some(ms))
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    #[tokio::test]
    async fn tcp_probe_detects_bound_and_closed_ports() {
        let client = reqwest::Client::new();
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral test port");
        let port = listener.local_addr().expect("addr").port();

        let up = run_health_probe(&client, &HealthProbe::TcpPort { port }, false, false).await;
        assert!(up.healthy);
        assert!(up.latency_ms.is_some());

        drop(listener);
        let down = run_health_probe(&client, &HealthProbe::TcpPort { port }, false, false).await;
        assert!(!down.healthy);
    }
}
