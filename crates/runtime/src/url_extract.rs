use std::time::{Duration, Instant};

use regex::Regex;
use serde::Deserialize;

/// Extracted service URL and optional API response latency.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtractedUrl {
    pub url: String,
    pub latency_ms: Option<u32>,
}

impl ExtractedUrl {
    /// Creates an extracted URL record.
    pub fn new(url: impl Into<String>, latency_ms: Option<u32>) -> Self {
        Self {
            url: url.into(),
            latency_ms,
        }
    }
}

#[derive(Debug, Deserialize)]
struct NgrokTunnelList {
    #[serde(default)]
    tunnels: Vec<NgrokTunnel>,
}

#[derive(Debug, Deserialize)]
struct NgrokTunnel {
    #[serde(default)]
    public_url: String,
}

/// Applies `pattern` against one stdout/stderr log line, returning capture group 1 (or group 0).
pub fn extract_url_from_line(pattern: &str, line: &str) -> Option<String> {
    let re = Regex::new(pattern).ok()?;
    extract_url_with_regex(&re, line)
}

/// Applies a pre-compiled `Regex` against one stdout/stderr log line.
pub fn extract_url_with_regex(re: &Regex, line: &str) -> Option<String> {
    let caps = re.captures(line)?;
    caps.get(1)
        .or_else(|| caps.get(0))
        .map(|matched| matched.as_str().trim().to_string())
        .filter(|url| !url.is_empty())
}

/// Parses an ngrok `/api/tunnels` JSON response, preferring HTTPS URLs.
pub fn parse_ngrok_tunnels_json(body: &str) -> Option<ExtractedUrl> {
    let parsed: NgrokTunnelList = serde_json::from_str(body).ok()?;
    let mut best: Option<String> = None;

    for tunnel in parsed.tunnels {
        let trimmed = tunnel.public_url.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("https://") {
            return Some(ExtractedUrl::new(trimmed.to_string(), None));
        }
        if best.is_none() {
            best = Some(trimmed.to_string());
        }
    }

    best.map(|url| ExtractedUrl::new(url, None))
}

/// Queries an ngrok local inspection API endpoint and measures RTT latency in milliseconds.
pub async fn query_ngrok_api(client: &reqwest::Client, api_url: &str) -> Option<ExtractedUrl> {
    let start = Instant::now();
    let response = tokio::time::timeout(Duration::from_millis(900), client.get(api_url).send())
        .await
        .ok()?
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let body = response.text().await.ok()?;
    let latency_ms = start.elapsed().as_millis().min(u32::MAX as u128) as u32;
    let mut extracted = parse_ngrok_tunnels_json(&body)?;
    extracted.latency_ms = Some(latency_ms);
    Some(extracted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_urls_from_common_dev_tool_output() {
        let vite = "  ➜  Local:   http://localhost:5173/";
        assert_eq!(
            extract_url_from_line(r"https?://localhost:\d+/?", vite).as_deref(),
            Some("http://localhost:5173/")
        );

        let aspnet =
            "info: Microsoft.Hosting.Lifetime[14] Now listening on: https://localhost:7041";
        assert_eq!(
            extract_url_from_line(r"Now listening on:\s*(https?://\S+)", aspnet).as_deref(),
            Some("https://localhost:7041")
        );

        let cf = "2026-11-20 INF |  https://gentle-river.trycloudflare.com";
        assert_eq!(
            extract_url_from_line(r"https://[a-z0-9-]+\.trycloudflare\.com", cf).as_deref(),
            Some("https://gentle-river.trycloudflare.com")
        );
    }

    #[test]
    fn parses_ngrok_json_preferring_https() {
        let json = r#"{
            "tunnels": [
                { "public_url": "http://example-dev.ngrok-free.app" },
                { "public_url": "https://example-dev.ngrok-free.app" }
            ]
        }"#;
        let extracted = parse_ngrok_tunnels_json(json).expect("ngrok tunnel");
        assert_eq!(extracted.url, "https://example-dev.ngrok-free.app");
    }
}
