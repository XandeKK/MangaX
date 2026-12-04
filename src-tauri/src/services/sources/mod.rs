pub mod custom;
pub mod mangadex;
pub mod sample;
pub mod types;

use crate::models::{RegisteredSourceInfo, SourceHealthEntry};
use crate::services::safe_http::{safe_fetch, SafeFetchOptions};
use crate::services::sources::types::MangaSource;
use crate::utils::now_millis;
use once_cell::sync::Lazy;
use regex::Regex;
use std::sync::Arc;
use url::Url;

static DOMAIN_LABEL_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$").unwrap());
static MANGADEX_UUID_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").unwrap()
});

pub struct SourceRegistration {
    pub source: Arc<dyn MangaSource>,
    pub domains: Vec<String>,
    pub allow_subdomains: bool,
}

fn normalize_domain(domain: &str) -> Result<String, String> {
    let normalized = domain.trim().to_ascii_lowercase();
    let normalized = normalized.trim_end_matches('.');
    if normalized.is_empty()
        || normalized.contains("://")
        || normalized.contains('/')
        || normalized.contains(':')
        || normalized.starts_with('.')
        || normalized.ends_with('.')
        || normalized
            .split('.')
            .any(|label| !DOMAIN_LABEL_RE.is_match(label))
    {
        return Err(format!("Invalid registered source domain \"{domain}\"."));
    }
    Ok(normalized.to_string())
}

fn registration_matches_domain(reg: &SourceRegistration, hostname: &str) -> bool {
    reg.domains.iter().any(|domain| {
        hostname == domain
            || (reg.allow_subdomains && hostname.ends_with(&format!(".{domain}")))
    })
}

fn registrations_overlap(left: &SourceRegistration, right: &SourceRegistration) -> bool {
    left.domains.iter().any(|l| {
        right.domains.iter().any(|r| {
            l == r
                || (left.allow_subdomains && r.ends_with(&format!(".{l}")))
                || (right.allow_subdomains && l.ends_with(&format!(".{r}")))
        })
    })
}

pub struct SourceRegistry {
    registrations: Vec<SourceRegistration>,
}

impl SourceRegistry {
    pub fn from_sources(sources: Vec<Arc<dyn MangaSource>>) -> Result<Self, String> {
        let mut normalized = Vec::with_capacity(sources.len());
        for source in sources {
            if source.id().is_empty() || source.name().is_empty() {
                return Err("Every registered source must provide an id and name.".to_string());
            }
            let raw_domains = source.domains();
            if raw_domains.is_empty() {
                return Err(format!(
                    "Source \"{}\" must register at least one domain.",
                    source.id()
                ));
            }
            let mut domains = Vec::with_capacity(raw_domains.len());
            for d in raw_domains {
                domains.push(normalize_domain(&d)?);
            }
            let allow_subdomains = source.allow_subdomains();
            normalized.push(SourceRegistration {
                source,
                domains,
                allow_subdomains,
            });
        }

        for i in 0..normalized.len() {
            for j in (i + 1)..normalized.len() {
                if normalized[i].source.id() == normalized[j].source.id() {
                    return Err(format!(
                        "Duplicate source adapter id \"{}\".",
                        normalized[i].source.id()
                    ));
                }
                if registrations_overlap(&normalized[i], &normalized[j]) {
                    return Err(format!(
                        "Source domain registration conflict between \"{}\" and \"{}\".",
                        normalized[i].source.id(),
                        normalized[j].source.id()
                    ));
                }
            }
        }

        Ok(Self {
            registrations: normalized,
        })
    }

    pub fn new_default() -> Result<Self, String> {
        let mut sources: Vec<Arc<dyn MangaSource>> = vec![
            Arc::new(sample::SampleMangaSource),
            Arc::new(mangadex::MangaDexSource),
        ];
        sources.extend(custom::trusted_source_adapters());
        Self::from_sources(sources)
    }

    pub fn get_source_for_url(&self, raw_url: &str) -> Result<Arc<dyn MangaSource>, String> {
        let value = raw_url.trim();
        if MANGADEX_UUID_RE.is_match(value) {
            if let Some(reg) = self
                .registrations
                .iter()
                .find(|r| r.source.id() == "mangadex")
            {
                return Ok(Arc::clone(&reg.source));
            }
        }

        let parsed = Url::parse(value)
            .map_err(|_| "Enter a valid HTTP or HTTPS URL for a supported manga source.".to_string())?;
        if !matches!(parsed.scheme(), "http" | "https")
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err("Only credential-free HTTP and HTTPS source URLs are supported.".to_string());
        }

        let hostname = parsed
            .host_str()
            .unwrap_or("")
            .to_ascii_lowercase();
        let hostname = hostname.trim_end_matches('.');

        let matches: Vec<&SourceRegistration> = self
            .registrations
            .iter()
            .filter(|reg| {
                registration_matches_domain(reg, hostname) && reg.source.can_handle(parsed.as_str())
            })
            .collect();

        if matches.len() > 1 {
            return Err(format!(
                "More than one source adapter matches \"{hostname}\". Fix the source registry domain conflict."
            ));
        }
        if matches.is_empty() {
            return Err(format!(
                "No Rust source adapter supports \"{hostname}\" yet."
            ));
        }
        Ok(Arc::clone(&matches[0].source))
    }

    pub fn get_registered_sources(&self) -> Vec<RegisteredSourceInfo> {
        self.registrations
            .iter()
            .map(|reg| RegisteredSourceInfo {
                id: reg.source.id().to_string(),
                name: reg.source.name().to_string(),
                domains: reg.domains.clone(),
                allow_subdomains: reg.allow_subdomains,
            })
            .collect()
    }

    pub async fn test_source_health(&self) -> Vec<SourceHealthEntry> {
        let mut results = Vec::with_capacity(self.registrations.len());
        for reg in &self.registrations {
            let source = &reg.source;
            let start = now_millis();
            if source.id() == "sample-local" {
                results.push(SourceHealthEntry {
                    id: source.id().to_string(),
                    name: source.name().to_string(),
                    status: "ok".to_string(),
                    latency_ms: 0,
                    error: None,
                });
            } else if source.id() == "mangadex" {
                match safe_fetch(
                    "https://api.mangadex.org/ping",
                    SafeFetchOptions {
                        allowed_domains: Some(vec!["api.mangadex.org".to_string()]),
                        allow_subdomains: false,
                        blocked_domains: Vec::new(),
                        timeout_ms: 3_000,
                        max_bytes: 32 * 1024,
                        headers: vec![("User-Agent".into(), "MangaX/1.0 (+desktop)".into())],
                    },
                )
                .await
                {
                    Ok(resp) if resp.status < 400 => {
                        results.push(SourceHealthEntry {
                            id: source.id().to_string(),
                            name: source.name().to_string(),
                            status: "ok".to_string(),
                            latency_ms: now_millis() - start,
                            error: None,
                        });
                    }
                    Ok(resp) => {
                        results.push(SourceHealthEntry {
                            id: source.id().to_string(),
                            name: source.name().to_string(),
                            status: "degraded".to_string(),
                            latency_ms: now_millis() - start,
                            error: Some(format!("MangaDex API returned HTTP {}.", resp.status)),
                        });
                    }
                    Err(e) => {
                        let msg: String = e.chars().take(240).collect();
                        results.push(SourceHealthEntry {
                            id: source.id().to_string(),
                            name: source.name().to_string(),
                            status: "degraded".to_string(),
                            latency_ms: now_millis() - start,
                            error: Some(msg),
                        });
                    }
                }
            } else {
                results.push(SourceHealthEntry {
                    id: source.id().to_string(),
                    name: source.name().to_string(),
                    status: "registered".to_string(),
                    latency_ms: 0,
                    error: None,
                });
            }
        }
        results
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ChapterMetadata, ChapterPagesResult, MangaMetadata};
    use async_trait::async_trait;

    struct DummySource {
        id: &'static str,
        domains: Vec<String>,
        sub: bool,
    }

    #[async_trait]
    impl MangaSource for DummySource {
        fn id(&self) -> &'static str { self.id }
        fn name(&self) -> &'static str { self.id }
        fn base_url(&self) -> &'static str { "https://example.com" }
        fn domains(&self) -> Vec<String> { self.domains.clone() }
        fn allow_subdomains(&self) -> bool { self.sub }
        fn can_handle(&self, _url: &str) -> bool { true }
        async fn extract_manga(&self, _url: &str) -> Result<MangaMetadata, String> { Err("n/a".into()) }
        async fn extract_chapters(&self, _url: &str) -> Result<Vec<ChapterMetadata>, String> { Err("n/a".into()) }
        async fn extract_pages(&self, _url: &str) -> Result<ChapterPagesResult, String> { Err("n/a".into()) }
    }

    #[test]
    fn default_registry_routes_all_five_sources() {
        let reg = SourceRegistry::new_default().unwrap();
        assert_eq!(reg.get_registered_sources().len(), 5);
        assert_eq!(reg.get_source_for_url("https://frank.local/manga/a").unwrap().id(), "sample-local");
        assert_eq!(reg.get_source_for_url("https://mangadex.org/title/32d76d19-8a05-4db0-9fc2-e0b0648fe9d0").unwrap().id(), "mangadex");
        assert_eq!(reg.get_source_for_url("https://demonicscans.org/title/A-Test-Manga").unwrap().id(), "demonic-scans");
        assert_eq!(reg.get_source_for_url("https://asurascans.com/comics/test").unwrap().id(), "asura-scans");
        assert_eq!(reg.get_source_for_url("https://arenascan.com/manga/test/").unwrap().id(), "arena-scans");

        assert!(reg.get_source_for_url("https://www.arenascan.com/manga/test/").is_err());
        assert!(reg.get_source_for_url("https://user:pass@arenascan.com/manga/test/").is_err());
    }

    #[test]
    fn rejects_overlapping_domains() {
        let err = SourceRegistry::from_sources(vec![
            Arc::new(DummySource { id: "a", domains: vec!["example.com".into()], sub: true }),
            Arc::new(DummySource { id: "b", domains: vec!["sub.example.com".into()], sub: false }),
        ])
        .err()
        .unwrap();
        assert!(err.contains("conflict"));
    }
}
