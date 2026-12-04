use crate::models::{BlockedLogEntry, SecurityStats};
use crate::utils::now_millis;
use std::sync::Mutex;
use url::Url;

pub const BLOCKED_AD_DOMAINS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "popcash.net",
    "popads.net",
    "adsterra.com",
    "exoclick.com",
    "propellerads.com",
    "monetag.com",
    "outbrain.com",
    "taboola.com",
    "trafficstars.com",
    "clickadu.com",
    "zeroredirect.com",
    "adtrue.com",
    "yllix.com",
    "juicyads.com",
    "onclickperf.com",
    "onclickmega.com",
    "adnxs.com",
];

#[derive(Debug, Clone)]
pub struct NavigationCheckResult {
    pub allowed: bool,
    pub reason: Option<String>,
}

struct SecurityState {
    total_blocked: u64,
    recent_logs: Vec<BlockedLogEntry>,
}

pub struct SecurityService {
    state: Mutex<SecurityState>,
}

impl Default for SecurityService {
    fn default() -> Self {
        Self::new()
    }
}

impl SecurityService {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(SecurityState {
                total_blocked: 0,
                recent_logs: Vec::new(),
            }),
        }
    }

    pub fn is_url_allowed(&self, raw_url: &str) -> NavigationCheckResult {
        let Ok(parsed) = Url::parse(raw_url) else {
            return NavigationCheckResult {
                allowed: false,
                reason: Some("Invalid URL format".to_string()),
            };
        };

        if !matches!(parsed.scheme(), "http" | "https") {
            let reason = format!("Protocolo não seguro ou bloqueado: {}", parsed.scheme());
            self.record_block(raw_url, &reason);
            return NavigationCheckResult {
                allowed: false,
                reason: Some("Invalid protocol".to_string()),
            };
        }

        let Some(host) = parsed.host_str().map(|h| h.to_ascii_lowercase()) else {
            return NavigationCheckResult {
                allowed: false,
                reason: Some("Missing host".to_string()),
            };
        };

        for ad_domain in BLOCKED_AD_DOMAINS {
            if host == *ad_domain || host.ends_with(&format!(".{ad_domain}")) {
                self.record_block(
                    raw_url,
                    &format!("Domínio de anúncio/redirecionamento bloqueado: {ad_domain}"),
                );
                return NavigationCheckResult {
                    allowed: false,
                    reason: Some(format!("Ad blocker: {ad_domain}")),
                };
            }
        }

        NavigationCheckResult {
            allowed: true,
            reason: None,
        }
    }

    fn record_block(&self, url: &str, reason: &str) {
        if let Ok(mut guard) = self.state.lock() {
            guard.total_blocked += 1;
            guard.recent_logs.insert(
                0,
                BlockedLogEntry {
                    timestamp: now_millis(),
                    url: url.to_string(),
                    reason: reason.to_string(),
                },
            );
            if guard.recent_logs.len() > 50 {
                guard.recent_logs.truncate(50);
            }
        }
    }

    pub fn get_blocked_stats(&self) -> SecurityStats {
        if let Ok(guard) = self.state.lock() {
            SecurityStats {
                total_blocked: guard.total_blocked,
                recent_logs: guard.recent_logs.clone(),
            }
        } else {
            SecurityStats {
                total_blocked: 0,
                recent_logs: Vec::new(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_ad_domains_and_invalid_protocols() {
        let sec = SecurityService::new();
        assert!(!sec.is_url_allowed("https://popcash.net/serve/ad.js").allowed);
        assert!(!sec.is_url_allowed("javascript:alert(1)").allowed);
        assert!(sec.is_url_allowed("https://mangadex.org/title/123").allowed);
        assert_eq!(sec.get_blocked_stats().total_blocked, 2);
    }
}
