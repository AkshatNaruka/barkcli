//! Outbound URL validation and DNS-pinning helpers to prevent SSRF.
//!
//! Used by the inbuilt browser proxy (`/api/proxy`) and Ollama probing
//! (`/api/ollama/probe` / `probe_ollama`) to ensure outbound HTTP requests only
//! reach permitted schemes, syntax, and IP ranges, with validated socket
//! addresses pinned onto the `ureq` resolver to defeat DNS rebinding.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};

use thiserror::Error;
pub use url::{Host, Url};

/// Destination IP policy for outbound HTTP requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutboundPolicy {
    /// Only globally routable public IPs are permitted.
    /// Rejects loopback, RFC 1918 private, link-local / cloud metadata,
    /// unspecified, multicast, broadcast, CGNAT, reserved, and IPv6 ULA ranges.
    PublicOnly,
    /// Permits loopback and private/public addresses (e.g. local or LAN Ollama),
    /// while unconditionally blocking link-local / cloud metadata
    /// (`169.254.0.0/16`, `fe80::/10`), unspecified (`0.0.0.0/8`, `::`),
    /// multicast, and broadcast addresses.
    AllowLocalBlockMetadata,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum UrlValidationError {
    #[error("URL is empty")]
    Empty,
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    #[error("unsupported URL scheme '{0}' (only http and https are allowed)")]
    UnsupportedScheme(String),
    #[error("URLs with embedded credentials/userinfo are not allowed")]
    UserinfoNotAllowed,
    #[error("URL is missing a valid host")]
    MissingHost,
    #[error("could not resolve host '{host}': {reason}")]
    DnsResolutionFailed { host: String, reason: String },
    #[error("destination IP {ip} is blocked ({reason})")]
    BlockedIp { ip: IpAddr, reason: &'static str },
}

/// A strictly parsed URL together with its validated, resolved socket addresses.
#[derive(Debug, Clone)]
pub struct ValidatedTarget {
    pub url: Url,
    pub resolved_addrs: Vec<SocketAddr>,
}

impl ValidatedTarget {
    /// Build a `ureq::Resolver` pinned strictly to the validated socket
    /// addresses so `ureq` cannot re-resolve DNS to a different IP.
    pub fn pinned_resolver(&self) -> PinnedResolver {
        let host = self.url.host_str().unwrap_or_default().to_string();
        let port = self.url.port_or_known_default().unwrap_or(80);
        PinnedResolver {
            expected_host: host,
            expected_port: port,
            addrs: self.resolved_addrs.clone(),
        }
    }

    /// Returns true if every resolved IP address is a loopback address
    /// (including IPv4-mapped IPv6 loopback like `::ffff:127.0.0.1`).
    pub fn is_all_loopback(&self) -> bool {
        !self.resolved_addrs.is_empty()
            && self
                .resolved_addrs
                .iter()
                .all(|addr| is_loopback_ip(addr.ip()))
    }
}

/// `ureq::Resolver` that returns only the pre-validated socket addresses for
/// the expected `host:port`.
#[derive(Debug, Clone)]
pub struct PinnedResolver {
    expected_host: String,
    expected_port: u16,
    addrs: Vec<SocketAddr>,
}

impl ureq::Resolver for PinnedResolver {
    fn resolve(&self, netloc: &str) -> std::io::Result<Vec<SocketAddr>> {
        let expected = format!("{}:{}", self.expected_host, self.expected_port);
        let expected_unbracketed = format!(
            "{}:{}",
            self.expected_host
                .trim_start_matches('[')
                .trim_end_matches(']'),
            self.expected_port
        );
        if netloc.eq_ignore_ascii_case(&expected)
            || netloc.eq_ignore_ascii_case(&expected_unbracketed)
        {
            Ok(self.addrs.clone())
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("unexpected outbound host resolution for {netloc}"),
            ))
        }
    }
}

/// Unwrap IPv4-mapped IPv6 addresses (`::ffff:a.b.c.d`) into their inner IPv4
/// address so IPv4 range checks cannot be bypassed via IPv6 notation.
pub fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
    }
}

/// Returns true if `ip` (after IPv4-mapped IPv6 unwrapping) is a loopback address.
pub fn is_loopback_ip(ip: IpAddr) -> bool {
    normalize_ip(ip).is_loopback()
}

/// Check whether `ip` is disallowed under `policy`. Returns `Some(reason)` if blocked.
pub fn blocked_ip_reason(ip: IpAddr, policy: OutboundPolicy) -> Option<&'static str> {
    match normalize_ip(ip) {
        IpAddr::V4(v4) => blocked_ipv4_reason(v4, policy),
        IpAddr::V6(v6) => blocked_ipv6_reason(v6, policy),
    }
}

fn blocked_ipv4_reason(v4: Ipv4Addr, policy: OutboundPolicy) -> Option<&'static str> {
    let octets = v4.octets();
    // Unconditionally blocked under all policies:
    if octets[0] == 0 {
        return Some("unspecified network (0.0.0.0/8)");
    }
    if v4.is_link_local() {
        return Some("link-local / metadata range (169.254.0.0/16)");
    }
    if v4.is_multicast() {
        return Some("multicast range (224.0.0.0/4)");
    }
    if v4.is_broadcast() {
        return Some("broadcast address (255.255.255.255)");
    }

    if policy == OutboundPolicy::AllowLocalBlockMetadata {
        return None;
    }

    // Additional ranges blocked under PublicOnly:
    if v4.is_loopback() {
        return Some("loopback range (127.0.0.0/8)");
    }
    if v4.is_private() {
        return Some("private RFC 1918 range");
    }
    // RFC 6598 Shared Address Space / CGNAT (100.64.0.0/10)
    if octets[0] == 100 && (octets[1] & 0b1100_0000) == 64 {
        return Some("shared CGNAT range (100.64.0.0/10)");
    }
    // Class E reserved (240.0.0.0/4)
    if octets[0] >= 240 {
        return Some("reserved IPv4 range (240.0.0.0/4)");
    }
    None
}

fn blocked_ipv6_reason(v6: Ipv6Addr, policy: OutboundPolicy) -> Option<&'static str> {
    let first_seg = v6.segments()[0];
    // Unconditionally blocked under all policies:
    if v6.is_unspecified() {
        return Some("unspecified IPv6 address (::)");
    }
    if (first_seg & 0xffc0) == 0xfe80 {
        return Some("link-local IPv6 range (fe80::/10)");
    }
    if v6.is_multicast() {
        return Some("multicast IPv6 range (ff00::/8)");
    }

    if policy == OutboundPolicy::AllowLocalBlockMetadata {
        return None;
    }

    // Additional ranges blocked under PublicOnly:
    if v6.is_loopback() {
        return Some("loopback IPv6 address (::1)");
    }
    // Unique Local Addresses (fc00::/7)
    if (first_seg & 0xfe00) == 0xfc00 {
        return Some("unique local IPv6 range (fc00::/7)");
    }
    // Deprecated site-local (fec0::/10)
    if (first_seg & 0xffc0) == 0xfec0 {
        return Some("site-local IPv6 range (fec0::/10)");
    }
    None
}

/// Strictly parse an HTTP/HTTPS URL, rejecting non-HTTP(S) schemes, embedded
/// userinfo (`user:pass@host` or `@host`), and missing hosts.
pub fn parse_http_url(raw: &str) -> Result<Url, UrlValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(UrlValidationError::Empty);
    }
    let url = Url::parse(trimmed).map_err(|e| UrlValidationError::InvalidUrl(e.to_string()))?;

    match url.scheme() {
        "http" | "https" => {}
        other => return Err(UrlValidationError::UnsupportedScheme(other.to_string())),
    }

    let raw_authority = trimmed
        .split_once("://")
        .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(""))
        .unwrap_or("");
    if !url.username().is_empty()
        || url.password().is_some()
        || url.authority().contains('@')
        || raw_authority.contains('@')
    {
        return Err(UrlValidationError::UserinfoNotAllowed);
    }

    if url.host().is_none() || url.host_str().map(str::is_empty).unwrap_or(true) {
        return Err(UrlValidationError::MissingHost);
    }

    Ok(url)
}

/// Parse, resolve, and validate an outbound URL against `policy`.
pub fn validate_outbound_url(
    raw: &str,
    policy: OutboundPolicy,
) -> Result<ValidatedTarget, UrlValidationError> {
    let url = parse_http_url(raw)?;
    validate_parsed_url(url, policy)
}

/// Resolve and validate an already-parsed HTTP(S) `Url` against `policy`.
pub fn validate_parsed_url(
    url: Url,
    policy: OutboundPolicy,
) -> Result<ValidatedTarget, UrlValidationError> {
    match url.scheme() {
        "http" | "https" => {}
        other => return Err(UrlValidationError::UnsupportedScheme(other.to_string())),
    }
    if !url.username().is_empty() || url.password().is_some() || url.authority().contains('@') {
        return Err(UrlValidationError::UserinfoNotAllowed);
    }

    let port = url
        .port_or_known_default()
        .ok_or(UrlValidationError::MissingHost)?;

    let addrs: Vec<SocketAddr> = match url.host() {
        Some(Host::Ipv4(v4)) => vec![SocketAddr::new(IpAddr::V4(v4), port)],
        Some(Host::Ipv6(v6)) => vec![SocketAddr::new(IpAddr::V6(v6), port)],
        Some(Host::Domain(domain)) => {
            if domain.is_empty() {
                return Err(UrlValidationError::MissingHost);
            }
            let resolved: Vec<SocketAddr> = (domain, port)
                .to_socket_addrs()
                .map_err(|e| UrlValidationError::DnsResolutionFailed {
                    host: domain.to_string(),
                    reason: e.to_string(),
                })?
                .collect();
            if resolved.is_empty() {
                return Err(UrlValidationError::DnsResolutionFailed {
                    host: domain.to_string(),
                    reason: "no addresses returned".into(),
                });
            }
            resolved
        }
        None => return Err(UrlValidationError::MissingHost),
    };

    for addr in &addrs {
        if let Some(reason) = blocked_ip_reason(addr.ip(), policy) {
            return Err(UrlValidationError::BlockedIp {
                ip: addr.ip(),
                reason,
            });
        }
    }

    Ok(ValidatedTarget {
        url,
        resolved_addrs: addrs,
    })
}

/// Resolve a `Location` redirect header (which may be relative) against the
/// previous hop URL, returning the resolved URL string.
pub fn resolve_redirect_url(base: &Url, location: &str) -> Result<Url, UrlValidationError> {
    let trimmed = location.trim();
    if trimmed.is_empty() {
        return Err(UrlValidationError::InvalidUrl(
            "empty redirect Location header".into(),
        ));
    }
    base.join(trimmed)
        .map_err(|e| UrlValidationError::InvalidUrl(format!("invalid redirect Location: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_only_blocks_loopback_private_link_local_unspecified_and_multicast() {
        let blocked = [
            "127.0.0.1",
            "127.255.255.254",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.1",
            "169.254.169.254",
            "0.0.0.0",
            "0.1.2.3",
            "224.0.0.1",
            "255.255.255.255",
            "100.64.0.1",
            "240.0.0.1",
            "::1",
            "::",
            "fe80::1",
            "fc00::1",
            "fd12:3456::1",
            "ff02::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "::ffff:10.0.0.1",
            "::ffff:192.168.1.5",
        ];
        for raw in blocked {
            let ip: IpAddr = raw.parse().unwrap();
            assert!(
                blocked_ip_reason(ip, OutboundPolicy::PublicOnly).is_some(),
                "expected {raw} to be blocked under PublicOnly"
            );
        }
    }

    #[test]
    fn public_only_allows_public_ips() {
        let allowed = [
            "1.1.1.1",
            "8.8.8.8",
            "93.184.216.34",
            "2606:2800:220:1:248:1893:25c8:1946",
            "::ffff:93.184.216.34",
        ];
        for raw in allowed {
            let ip: IpAddr = raw.parse().unwrap();
            assert_eq!(
                blocked_ip_reason(ip, OutboundPolicy::PublicOnly),
                None,
                "expected {raw} to be allowed under PublicOnly"
            );
        }
    }

    #[test]
    fn allow_local_block_metadata_allows_loopback_and_private_but_blocks_metadata() {
        for raw in ["127.0.0.1", "::1", "::ffff:127.0.0.1", "192.168.1.10", "10.0.0.5"] {
            let ip: IpAddr = raw.parse().unwrap();
            assert_eq!(
                blocked_ip_reason(ip, OutboundPolicy::AllowLocalBlockMetadata),
                None,
                "expected {raw} to be allowed under AllowLocalBlockMetadata"
            );
        }
        for raw in [
            "169.254.169.254",
            "::ffff:169.254.169.254",
            "fe80::1",
            "0.0.0.0",
            "::",
            "224.0.0.1",
            "ff02::1",
        ] {
            let ip: IpAddr = raw.parse().unwrap();
            assert!(
                blocked_ip_reason(ip, OutboundPolicy::AllowLocalBlockMetadata).is_some(),
                "expected {raw} to be blocked under AllowLocalBlockMetadata"
            );
        }
    }

    #[test]
    fn parse_http_url_rejects_bad_schemes_and_userinfo() {
        assert!(matches!(
            parse_http_url("file:///etc/passwd"),
            Err(UrlValidationError::UnsupportedScheme(_))
        ));
        assert!(matches!(
            parse_http_url("ftp://example.com/a"),
            Err(UrlValidationError::UnsupportedScheme(_))
        ));
        assert!(matches!(
            parse_http_url("javascript:alert(1)"),
            Err(UrlValidationError::UnsupportedScheme(_))
        ));
        assert!(matches!(
            parse_http_url("http://user:pass@example.com/"),
            Err(UrlValidationError::UserinfoNotAllowed)
        ));
        assert!(matches!(
            parse_http_url("http://user@example.com/"),
            Err(UrlValidationError::UserinfoNotAllowed)
        ));
        assert!(matches!(
            parse_http_url("http://@example.com/"),
            Err(UrlValidationError::UserinfoNotAllowed)
        ));
        assert!(parse_http_url("https://example.com/path?x=1").is_ok());
    }

    #[test]
    fn resolve_redirect_url_handles_relative_and_absolute_locations() {
        let base = Url::parse("https://example.com/dir/page").unwrap();
        assert_eq!(
            resolve_redirect_url(&base, "/next").unwrap().as_str(),
            "https://example.com/next"
        );
        assert_eq!(
            resolve_redirect_url(&base, "../other?a=1").unwrap().as_str(),
            "https://example.com/other?a=1"
        );
        assert_eq!(
            resolve_redirect_url(&base, "http://127.0.0.1:8080/secret")
                .unwrap()
                .as_str(),
            "http://127.0.0.1:8080/secret"
        );
    }

    #[test]
    fn validate_outbound_url_unwraps_ipv4_mapped_ipv6_literals() {
        let err = validate_outbound_url(
            "http://[::ffff:127.0.0.1]:8080/secret",
            OutboundPolicy::PublicOnly,
        )
        .unwrap_err();
        assert!(matches!(err, UrlValidationError::BlockedIp { .. }));

        let err = validate_outbound_url(
            "http://[::ffff:169.254.169.254]/latest/meta-data/",
            OutboundPolicy::AllowLocalBlockMetadata,
        )
        .unwrap_err();
        assert!(matches!(err, UrlValidationError::BlockedIp { .. }));
    }
}
