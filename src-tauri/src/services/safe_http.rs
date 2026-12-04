use futures::StreamExt;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, LOCATION};
use reqwest::redirect::Policy;
use reqwest::Client;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::str::FromStr;
use std::time::Duration;
use tokio::net::lookup_host;
use url::Url;

#[derive(Debug, Clone)]
pub struct SafeFetchOptions {
    pub allowed_domains: Option<Vec<String>>,
    pub allow_subdomains: bool,
    pub blocked_domains: Vec<String>,
    pub timeout_ms: u64,
    pub max_bytes: usize,
    pub headers: Vec<(String, String)>,
}

impl Default for SafeFetchOptions {
    fn default() -> Self {
        Self {
            allowed_domains: None,
            allow_subdomains: true,
            blocked_domains: Vec::new(),
            timeout_ms: 10_000,
            max_bytes: 5 * 1024 * 1024,
            headers: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SafeFetchResult {
    pub url: String,
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
}

fn normalize_hostname(hostname: &str) -> String {
    hostname
        .trim()
        .to_ascii_lowercase()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_string()
}

pub fn hostname_matches_domain(hostname: &str, domain: &str) -> bool {
    let host = normalize_hostname(hostname);
    let allowed = normalize_hostname(domain);
    host == allowed || host.ends_with(&format!(".{allowed}"))
}

fn is_private_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (octets[0] == 100 && (octets[1] & 0b1100_0000) == 64) // 100.64.0.0/10 CGNAT
        || (octets[0] == 192 && octets[1] == 0 && octets[2] == 0) // 192.0.0.0/24
        || (octets[0] == 198 && (octets[1] == 18 || octets[1] == 19)) // 198.18.0.0/15
        || octets[0] >= 240 // 240.0.0.0/4 reserved
}

fn is_private_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_private_ipv4(v4);
    }
    let segments = ip.segments();
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (segments[0] & 0xfe00) == 0xfc00 // fc00::/7 unique local
        || (segments[0] & 0xffc0) == 0xfe80 // fe80::/10 link-local
        || (segments[0] == 0x2001 && segments[1] == 0x0db8) // 2001:db8::/32 docs
}

fn assert_public_ip(ip: IpAddr) -> Result<(), String> {
    let private = match ip {
        IpAddr::V4(v4) => is_private_ipv4(v4),
        IpAddr::V6(v6) => is_private_ipv6(v6),
    };
    if private {
        return Err("Private network addresses are not allowed.".to_string());
    }
    Ok(())
}

pub async fn assert_safe_external_url(
    raw_url: &str,
    allowed_domains: Option<&[String]>,
    allow_subdomains: bool,
) -> Result<Url, String> {
    let parsed = Url::parse(raw_url).map_err(|_| "Invalid URL.".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Only HTTP and HTTPS URLs are allowed.".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("URLs containing credentials are not allowed.".to_string());
    }

    let raw_host = parsed
        .host_str()
        .ok_or_else(|| "URL is missing a host.".to_string())?;
    let hostname = normalize_hostname(raw_host);
    if hostname.is_empty()
        || hostname == "localhost"
        || hostname.ends_with(".localhost")
        || hostname.ends_with(".local")
        || hostname.ends_with(".internal")
    {
        return Err("Local and internal hostnames are not allowed.".to_string());
    }

    if let Some(domains) = allowed_domains {
        let allowed = domains.iter().any(|domain| {
            if allow_subdomains {
                hostname_matches_domain(&hostname, domain)
            } else {
                hostname == normalize_hostname(domain)
            }
        });
        if !allowed {
            return Err(format!(
                "Redirect or URL host \"{hostname}\" is outside the allowed request domains."
            ));
        }
    }

    if let Ok(ip) = IpAddr::from_str(&hostname) {
        assert_public_ip(ip)?;
    } else {
        let port = parsed.port_or_known_default().unwrap_or(443);
        let addrs: Vec<_> = lookup_host((hostname.as_str(), port))
            .await
            .map_err(|_| format!("Could not resolve external host \"{hostname}\"."))?
            .collect();
        if addrs.is_empty() {
            return Err(format!("Could not resolve external host \"{hostname}\"."));
        }
        for addr in addrs {
            assert_public_ip(addr.ip())?;
        }
    }

    Ok(parsed)
}

pub async fn safe_fetch(raw_url: &str, options: SafeFetchOptions) -> Result<SafeFetchResult, String> {
    let client = Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_millis(options.timeout_ms))
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {e}"))?;

    let mut header_map = HeaderMap::new();
    for (k, v) in &options.headers {
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            header_map.insert(name, val);
        }
    }

    let mut current_url = raw_url.to_string();
    for redirects in 0..=5 {
        let checked_url = assert_safe_external_url(
            &current_url,
            options.allowed_domains.as_deref(),
            options.allow_subdomains,
        )
        .await?;

        if let Some(host) = checked_url.host_str() {
            if options
                .blocked_domains
                .iter()
                .any(|blocked| hostname_matches_domain(host, blocked))
            {
                return Err(format!("External host \"{host}\" is blocked."));
            }
        }

        let response = client
            .get(checked_url.clone())
            .headers(header_map.clone())
            .send()
            .await
            .map_err(|e| format!("Network request failed: {e}"))?;

        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = response
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| format!("Redirect from {checked_url} has no Location header."))?;
            if redirects == 5 {
                return Err("The external request exceeded the redirect limit.".to_string());
            }
            current_url = checked_url
                .join(location)
                .map_err(|_| format!("Could not resolve redirect URL \"{location}\"."))?
                .to_string();
            continue;
        }

        if let Some(len) = response.content_length() {
            if len as usize > options.max_bytes {
                return Err(format!(
                    "The response exceeds the {} byte size limit.",
                    options.max_bytes
                ));
            }
        }

        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();

        let mut body = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let bytes = chunk.map_err(|e| format!("Failed reading response body: {e}"))?;
            if body.len() + bytes.len() > options.max_bytes {
                return Err(format!(
                    "The response exceeds the {} byte size limit.",
                    options.max_bytes
                ));
            }
            body.extend_from_slice(&bytes);
        }

        return Ok(SafeFetchResult {
            url: checked_url.to_string(),
            status,
            content_type,
            body,
        });
    }

    Err("The external request could not be completed.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn blocks_private_and_local_addresses() {
        let err = assert_safe_external_url("http://127.0.0.1/secret", None, true)
            .await
            .unwrap_err();
        assert!(err.contains("Private network addresses"));

        let err2 = assert_safe_external_url("file:///etc/passwd", None, true)
            .await
            .unwrap_err();
        assert!(err2.contains("Only HTTP and HTTPS"));

        let allowed = vec!["example.com".to_string()];
        let err3 = assert_safe_external_url("https://sub.example.com/path", Some(&allowed), false)
            .await
            .unwrap_err();
        assert!(err3.contains("outside the allowed request domains"));
    }
}
