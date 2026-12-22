//! Shared outbound URL validation and DNS-pinning helpers for SSRF protection.
//!
//! Used by both `/api/proxy` (public-only targets) and `/api/ollama/probe` /
//! `probe_ollama` (local or explicitly configured Ollama targets, with
//! link-local metadata ranges blocked unconditionally).

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};

use thiserror::Error;
pub use url::Url;

/// Validation error for outbound HTTP(S) requests.
#[derive(Debug, Error)]
pub enum OutboundUrlError {
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    #[error("unsupported URL scheme `{0}` (only http and https are allowed)")]
    UnsupportedScheme(String),
    #[error("URL must not contain embedded username or password")]
    UserinfoNotAllowed,
    #[error("URL must include a host")]
    MissingHost,
    #[error("URL must not contain a query string or fragment")]
    QueryOrFragmentNotAllowed,
    #[error("unexpected URL path `{0}` (only root `/` or `/v1` is allowed)")]
    UnexpectedPath(String),
    #[error("could not resolve host `{host}`: {source}")]
    DnsResolutionFailed { host: String, source: io::Error },
    #[error("host `{0}` resolved to no IP addresses")]
    NoAddresses(String),
    #[error("blocked destination IP address `{ip}` ({reason})")]
    BlockedIp { ip: IpAddr, reason: &'static str },
    #[error("host `{0}` is not allowed (only loopback or the configured Ollama host in settings is permitted)")]
    HostNotConfigured(String),
}

/// A validated outbound URL paired with the exact resolved socket addresses
/// that passed policy checks. Pin these addresses via [`PinnedResolver`] to
/// prevent DNS rebinding between validation and connection.
#[derive(Debug, Clone)]
pub struct ValidatedTarget {
    pub url: Url,
    pub addrs: Vec<SocketAddr>,
}

impl ValidatedTarget {
    /// Returns true if every resolved IP address is loopback (`127.0.0.0/8` or `::1`).
    pub fn is_all_loopback(&self) -> bool {
        !self.addrs.is_empty() && self.addrs.iter().all(|addr| is_loopback_ip(addr.ip()))
    }
}

/// A `ureq::Resolver` that always returns a pre-validated list of socket
/// addresses, preventing DNS rebinding while preserving the original hostname
/// for HTTP `Host` headers and TLS SNI.
#[derive(Debug, Clone)]
pub struct PinnedResolver {
    addrs: Vec<SocketAddr>,
}

impl PinnedResolver {
    pub fn new(addrs: Vec<SocketAddr>) -> Self {
        Self { addrs }
    }
}

impl ureq::Resolver for PinnedResolver {
    fn resolve(&self, _netloc: &str) -> io::Result<Vec<SocketAddr>> {
        if self.addrs.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::AddrNotAvailable,
                "no pinned socket addresses available",
            ));
        }
        Ok(self.addrs.clone())
    }
}

/// Unwrap IPv4-mapped IPv6 addresses (`::ffff:a.b.c.d`) into their IPv4 form
/// so all IP range checks apply identically to both representations.
pub fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
    }
}

/// Returns true if `ip` (after unwrapping IPv4-mapped IPv6) is a loopback address.
pub fn is_loopback_ip(ip: IpAddr) -> bool {
    match canonical_ip(ip) {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

/// Returns true if `ip` (after unwrapping IPv4-mapped IPv6) is in a link-local
/// range (`169.254.0.0/16` or `fe80::/10`), including cloud metadata endpoints.
pub fn is_link_local_ip(ip: IpAddr) -> bool {
    match canonical_ip(ip) {
        IpAddr::V4(v4) => v4.is_link_local(),
        IpAddr::V6(v6) => is_ipv6_link_local(v6),
    }
}

fn is_ipv6_link_local(v6: Ipv6Addr) -> bool {
    (v6.segments()[0] & 0xffc0) == 0xfe80
}

fn is_ipv6_unique_local(v6: Ipv6Addr) -> bool {
    (v6.segments()[0] & 0xfe00) == 0xfc00
}

fn is_ipv6_site_local(v6: Ipv6Addr) -> bool {
    (v6.segments()[0] & 0xffc0) == 0xfec0
}

fn is_ipv4_cgnat(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    o[0] == 100 && (o[1] & 0xc0) == 64
}

/// Returns `Some(reason)` if `ip` is not a globally routable public IP address.
pub fn non_public_ip_reason(ip: IpAddr) -> Option<&'static str> {
    match canonical_ip(ip) {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            if v4.is_loopback() {
                Some("loopback")
            } else if v4.is_private() {
                Some("private RFC 1918")
            } else if v4.is_link_local() {
                Some("link-local")
            } else if v4.is_unspecified() || o[0] == 0 {
                Some("unspecified")
            } else if v4.is_multicast() {
                Some("multicast")
            } else if v4.is_broadcast() {
                Some("broadcast")
            } else if is_ipv4_cgnat(v4) {
                Some("shared address space (CGNAT)")
            } else if v4.is_documentation() || o[0] >= 240 {
                Some("reserved")
            } else {
                None
            }
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                Some("loopback")
            } else if v6.is_unspecified() {
                Some("unspecified")
            } else if is_ipv6_link_local(v6) {
                Some("link-local")
            } else if is_ipv6_unique_local(v6) {
                Some("unique-local")
            } else if is_ipv6_site_local(v6) {
                Some("site-local")
            } else if v6.is_multicast() {
                Some("multicast")
            } else if v6.segments()[..6] == [0, 0, 0, 0, 0, 0] {
                // Deprecated IPv4-compatible IPv6 (::/96)
                Some("reserved IPv4-compatible IPv6")
            } else {
                None
            }
        }
    }
}

/// Returns true if `ip` is a globally routable public IP address.
pub fn is_public_ip(ip: IpAddr) -> bool {
    non_public_ip_reason(ip).is_none()
}

/// Returns `Some(reason)` if `ip` is unconditionally forbidden even for local
/// or explicitly configured Ollama targets (link-local metadata, unspecified,
/// multicast, broadcast).
pub fn unconditionally_blocked_ip_reason(ip: IpAddr) -> Option<&'static str> {
    match canonical_ip(ip) {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            if v4.is_link_local() {
                Some("link-local")
            } else if v4.is_unspecified() || o[0] == 0 {
                Some("unspecified")
            } else if v4.is_multicast() {
                Some("multicast")
            } else if v4.is_broadcast() {
                Some("broadcast")
            } else {
                None
            }
        }
        IpAddr::V6(v6) => {
            if is_ipv6_link_local(v6) {
                Some("link-local")
            } else if v6.is_unspecified() {
                Some("unspecified")
            } else if v6.is_multicast() {
                Some("multicast")
            } else {
                None
            }
        }
    }
}

/// Parse an HTTP(S) URL strictly, rejecting non-`http`/`https` schemes,
/// missing hosts, and embedded userinfo (`user:pass@host`).
pub fn parse_strict_http_url(raw: &str) -> Result<Url, OutboundUrlError> {
    let trimmed = raw.trim();
    let url = Url::parse(trimmed).map_err(|e| OutboundUrlError::InvalidUrl(e.to_string()))?;
    match url.scheme() {
        "http" | "https" => {}
        other => return Err(OutboundUrlError::UnsupportedScheme(other.to_string())),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(OutboundUrlError::UserinfoNotAllowed);
    }
    if url.host().is_none() {
        return Err(OutboundUrlError::MissingHost);
    }
    Ok(url)
}

/// Resolve the URL's host and port into socket addresses.
pub fn resolve_url_addrs(url: &Url) -> Result<Vec<SocketAddr>, OutboundUrlError> {
    let port = url
        .port_or_known_default()
        .ok_or_else(|| OutboundUrlError::InvalidUrl("could not determine port".into()))?;
    match url.host() {
        Some(url::Host::Ipv4(v4)) => Ok(vec![SocketAddr::new(IpAddr::V4(v4), port)]),
        Some(url::Host::Ipv6(v6)) => Ok(vec![SocketAddr::new(IpAddr::V6(v6), port)]),
        Some(url::Host::Domain(domain)) => {
            if domain.is_empty() {
                return Err(OutboundUrlError::MissingHost);
            }
            let addrs: Vec<SocketAddr> = (domain, port)
                .to_socket_addrs()
                .map_err(|source| OutboundUrlError::DnsResolutionFailed {
                    host: domain.to_string(),
                    source,
                })?
                .collect();
            if addrs.is_empty() {
                return Err(OutboundUrlError::NoAddresses(domain.to_string()));
            }
            Ok(addrs)
        }
        None => Err(OutboundUrlError::MissingHost),
    }
}

/// Validate a URL for public-only outbound fetches (such as `/api/proxy`).
///
/// Rejects non-HTTP(S) schemes, userinfo, and any target that resolves to a
/// non-public IP address (loopback, private RFC 1918, link-local, unspecified,
/// multicast, CGNAT, unique-local, or IPv4-mapped IPv6 equivalents).
pub fn validate_public_url(raw: &str) -> Result<ValidatedTarget, OutboundUrlError> {
    let url = parse_strict_http_url(raw)?;
    let addrs = resolve_url_addrs(&url)?;
    for addr in &addrs {
        if let Some(reason) = non_public_ip_reason(addr.ip()) {
            return Err(OutboundUrlError::BlockedIp {
                ip: addr.ip(),
                reason,
            });
        }
    }
    Ok(ValidatedTarget { url, addrs })
}

/// Resolve a redirect `Location` header relative to `base` and return the
/// resolved URL string.
pub fn resolve_redirect_url(base: &Url, location: &str) -> Result<String, OutboundUrlError> {
    let joined = base
        .join(location.trim())
        .map_err(|e| OutboundUrlError::InvalidUrl(e.to_string()))?;
    Ok(joined.to_string())
}

/// Validate an Ollama endpoint URL.
///
/// Enforces:
/// - `http` or `https` scheme, no userinfo
/// - no query string (`?`) and no fragment (`#`)
/// - path must be root (`""` / `"/"`) or `"/v1"` / `"/v1/"`
/// - unconditionally blocks link-local metadata (`169.254.0.0/16`, `fe80::/10`,
///   and IPv4-mapped IPv6 equivalents), unspecified, multicast, and broadcast IPs
/// - if `configured_endpoint` is `Some(...)`, loopback targets are always
///   allowed, while non-loopback targets are restricted to the host explicitly
///   configured in stored settings.
pub fn validate_ollama_url(
    raw: &str,
    configured_endpoint: Option<&str>,
) -> Result<ValidatedTarget, OutboundUrlError> {
    let url = parse_strict_http_url(raw)?;

    if url.query().is_some() || url.fragment().is_some() {
        return Err(OutboundUrlError::QueryOrFragmentNotAllowed);
    }

    match url.path() {
        "" | "/" | "/v1" | "/v1/" => {}
        other => return Err(OutboundUrlError::UnexpectedPath(other.to_string())),
    }

    let addrs = resolve_url_addrs(&url)?;
    for addr in &addrs {
        if let Some(reason) = unconditionally_blocked_ip_reason(addr.ip()) {
            return Err(OutboundUrlError::BlockedIp {
                ip: addr.ip(),
                reason,
            });
        }
    }

    let target = ValidatedTarget { url, addrs };

    if let Some(configured_raw) = configured_endpoint {
        if !target.is_all_loopback() {
            let configured_host = parse_strict_http_url(configured_raw)
                .ok()
                .and_then(|u| normalized_host(&u));
            let requested_host = normalized_host(&target.url);
            if requested_host.is_none() || requested_host != configured_host {
                let host_display = target
                    .url
                    .host_str()
                    .unwrap_or("<unknown>")
                    .to_string();
                return Err(OutboundUrlError::HostNotConfigured(host_display));
            }
        }
    }

    Ok(target)
}

fn normalized_host(url: &Url) -> Option<String> {
    match url.host()? {
        url::Host::Domain(d) => Some(d.to_ascii_lowercase()),
        url::Host::Ipv4(v4) => Some(IpAddr::V4(v4).to_string()),
        url::Host::Ipv6(v6) => Some(canonical_ip(IpAddr::V6(v6)).to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_ip_classification_blocks_internal_ranges_and_mapped_ipv6() {
        let blocked = [
            "127.0.0.1",
            "127.255.255.254",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.1",
            "169.254.169.254",
            "169.254.0.1",
            "0.0.0.0",
            "0.1.2.3",
            "224.0.0.1",
            "255.255.255.255",
            "100.64.0.1",
            "::1",
            "::",
            "fe80::1",
            "fc00::1",
            "fd12:3456:789a::1",
            "ff02::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "::ffff:10.0.0.1",
            "::ffff:192.168.1.10",
            "::ffff:0.0.0.0",
        ];
        for s in blocked {
            let ip: IpAddr = s.parse().unwrap();
            assert!(!is_public_ip(ip), "expected {s} to be blocked");
        }

        let allowed = [
            "93.184.216.34",
            "1.1.1.1",
            "8.8.8.8",
            "2606:2800:220:1:248:1893:25c8:1946",
            "::ffff:93.184.216.34",
        ];
        for s in allowed {
            let ip: IpAddr = s.parse().unwrap();
            assert!(is_public_ip(ip), "expected {s} to be public");
        }
    }

    #[test]
    fn public_url_validator_rejects_bad_schemes_userinfo_and_internal_ips() {
        assert!(matches!(
            validate_public_url("file:///etc/passwd"),
            Err(OutboundUrlError::UnsupportedScheme(_))
        ));
        assert!(matches!(
            validate_public_url("ftp://93.184.216.34/file"),
            Err(OutboundUrlError::UnsupportedScheme(_))
        ));
        assert!(matches!(
            validate_public_url("http://user:pass@93.184.216.34/"),
            Err(OutboundUrlError::UserinfoNotAllowed)
        ));
        assert!(matches!(
            validate_public_url("http://user@93.184.216.34/"),
            Err(OutboundUrlError::UserinfoNotAllowed)
        ));
        assert!(matches!(
            validate_public_url("http://127.0.0.1:8080/canary"),
            Err(OutboundUrlError::BlockedIp { .. })
        ));
        assert!(matches!(
            validate_public_url("http://[::1]:8080/"),
            Err(OutboundUrlError::BlockedIp { .. })
        ));
        assert!(matches!(
            validate_public_url("http://[::ffff:127.0.0.1]:8080/"),
            Err(OutboundUrlError::BlockedIp { .. })
        ));
        assert!(matches!(
            validate_public_url("http://169.254.169.254/latest/meta-data/"),
            Err(OutboundUrlError::BlockedIp { .. })
        ));
        assert!(matches!(
            validate_public_url("http://[::ffff:169.254.169.254]/latest/meta-data/"),
            Err(OutboundUrlError::BlockedIp { .. })
        ));
        assert!(matches!(
            validate_public_url("http://10.0.0.1/"),
            Err(OutboundUrlError::BlockedIp { .. })
        ));
        assert!(matches!(
            validate_public_url("http://192.168.1.1/"),
            Err(OutboundUrlError::BlockedIp { .. })
        ));

        let ok = validate_public_url("https://93.184.216.34/docs").unwrap();
        assert_eq!(ok.addrs.len(), 1);
        assert_eq!(ok.addrs[0].port(), 443);
    }

    #[test]
    fn ollama_validator_enforces_syntax_link_local_and_configured_host() {
        // Loopback root and /v1 are allowed even with default settings
        assert!(validate_ollama_url("http://127.0.0.1:11434", Some("http://127.0.0.1:11434")).is_ok());
        assert!(validate_ollama_url("http://127.0.0.1:11434/", Some("http://127.0.0.1:11434")).is_ok());
        assert!(validate_ollama_url("http://127.0.0.1:11434/v1", Some("http://127.0.0.1:11434")).is_ok());
        assert!(validate_ollama_url("http://127.0.0.1:11434/v1/", Some("http://127.0.0.1:11434")).is_ok());
        assert!(validate_ollama_url("http://[::1]:11434", Some("http://127.0.0.1:11434")).is_ok());

        // Reject query, fragment, userinfo, and unexpected paths
        assert!(matches!(
            validate_ollama_url("http://127.0.0.1:11434/custom#", None),
            Err(OutboundUrlError::QueryOrFragmentNotAllowed)
        ));
        assert!(matches!(
            validate_ollama_url("http://127.0.0.1:11434/#frag", None),
            Err(OutboundUrlError::QueryOrFragmentNotAllowed)
        ));
        assert!(matches!(
            validate_ollama_url("http://127.0.0.1:11434/?a=1", None),
            Err(OutboundUrlError::QueryOrFragmentNotAllowed)
        ));
        assert!(matches!(
            validate_ollama_url("http://127.0.0.1:11434/custom", None),
            Err(OutboundUrlError::UnexpectedPath(_))
        ));
        assert!(matches!(
            validate_ollama_url("http://user:pass@127.0.0.1:11434", None),
            Err(OutboundUrlError::UserinfoNotAllowed)
        ));

        // Link-local metadata is blocked unconditionally, even if configured!
        assert!(matches!(
            validate_ollama_url("http://169.254.169.254", Some("http://169.254.169.254")),
            Err(OutboundUrlError::BlockedIp { .. })
        ));
        assert!(matches!(
            validate_ollama_url("http://[::ffff:169.254.169.254]", Some("http://[::ffff:169.254.169.254]")),
            Err(OutboundUrlError::BlockedIp { .. })
        ));
        assert!(matches!(
            validate_ollama_url("http://[fe80::1]:11434", Some("http://[fe80::1]:11434")),
            Err(OutboundUrlError::BlockedIp { .. })
        ));

        // Non-loopback host rejected unless explicitly configured in settings
        assert!(matches!(
            validate_ollama_url("http://192.168.1.9:11434", Some("http://127.0.0.1:11434")),
            Err(OutboundUrlError::HostNotConfigured(_))
        ));
        assert!(
            validate_ollama_url("http://192.168.1.9:11434/v1", Some("http://192.168.1.9:11434")).is_ok()
        );
    }

    #[test]
    fn resolve_redirect_handles_relative_and_absolute_locations() {
        let base = Url::parse("https://93.184.216.34/dir/page").unwrap();
        assert_eq!(
            resolve_redirect_url(&base, "/next").unwrap(),
            "https://93.184.216.34/next"
        );
        assert_eq!(
            resolve_redirect_url(&base, "../other").unwrap(),
            "https://93.184.216.34/other"
        );
        assert_eq!(
            resolve_redirect_url(&base, "http://127.0.0.1:9999/canary").unwrap(),
            "http://127.0.0.1:9999/canary"
        );
    }
}
