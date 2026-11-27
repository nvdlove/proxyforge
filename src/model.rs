// src/model.rs — proxy data model + parsing. Rust 2021
use std::fmt;
use std::net::Ipv4Addr;
use std::str::FromStr;
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Http,
    Socks4,
    Socks5,
}

impl Protocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Protocol::Http => "http",
            Protocol::Socks4 => "socks4",
            Protocol::Socks5 => "socks5",
        }
    }
    pub const ALL: [Protocol; 3] = [Protocol::Http, Protocol::Socks4, Protocol::Socks5];
}

impl fmt::Display for Protocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Protocol {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "http" | "https" => Ok(Protocol::Http),
            "socks4" => Ok(Protocol::Socks4),
            "socks5" | "socks5h" => Ok(Protocol::Socks5),
            other => Err(format!("unknown protocol: {other}")),
        }
    }
}

/// A single proxy endpoint. Identity is (host, port, protocol).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Proxy {
    pub host: String,
    pub port: u16,
    pub protocol: Protocol,
}

impl Proxy {
    pub fn new(host: impl Into<String>, port: u16, protocol: Protocol) -> Self {
        Self { host: host.into(), port, protocol }
    }

    pub fn address(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    pub fn url(&self) -> String {
        format!("{}://{}:{}", self.protocol, self.host, self.port)
    }

    /// Parse one line into a proxy, or None if it is not a valid public IPv4 proxy.
    pub fn parse(raw: &str, default: Protocol) -> Option<Proxy> {
        let caps = proxy_re().captures(raw.trim())?;
        let host = caps.name("host")?.as_str();
        if !valid_ipv4(host) || is_bogon(host) {
            return None;
        }
        let port: u16 = caps.name("port")?.as_str().parse().ok()?;
        if port == 0 {
            return None;
        }
        let protocol = match caps.name("scheme") {
            Some(m) => Protocol::from_str(m.as_str()).unwrap_or(default),
            None => default,
        };
        Some(Proxy::new(host, port, protocol))
    }
}

/// A verified proxy with its measured latency and observed exit IP.
#[derive(Debug, Clone)]
pub struct Checked {
    pub proxy: Proxy,
    pub latency_ms: u64,
    pub exit_ip: Option<String>,
}

fn proxy_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?x)
            ^
            (?:(?P<scheme>https?|socks[45]h?)://)?   # optional scheme
            (?:[^@/\s]+@)?                           # optional user:pass@ (ignored)
            (?P<host>\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3})
            :(?P<port>\d{2,5})
            $",
        )
        .unwrap()
    })
}

/// Matches bare ip:port pairs inside arbitrary text (HTML / JSON / plain lists).
pub fn ip_port_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b(\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3}):(\d{2,5})\b").unwrap())
}

pub fn valid_ipv4(host: &str) -> bool {
    host.parse::<Ipv4Addr>().is_ok()
}

pub fn is_bogon(host: &str) -> bool {
    const PREFIXES: [&str; 8] = ["0.", "10.", "127.", "169.254.", "192.168.", "224.", "240.", "255."];
    if PREFIXES.iter().any(|p| host.starts_with(p)) {
        return true;
    }
    if let Some(rest) = host.strip_prefix("172.") {
        if let Some(octet) = rest.split('.').next() {
            if let Ok(n) = octet.parse::<u8>() {
                return (16..=31).contains(&n);
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_plain() {
        let p = Proxy::parse("1.2.3.4:8080", Protocol::Http).unwrap();
        assert_eq!(p.host, "1.2.3.4");
        assert_eq!(p.port, 8080);
        assert_eq!(p.protocol, Protocol::Http);
        assert_eq!(p.url(), "http://1.2.3.4:8080");
    }

    #[test]
    fn parse_scheme_normalizes() {
        assert_eq!(Proxy::parse("socks5h://1.2.3.4:1080", Protocol::Http).unwrap().protocol, Protocol::Socks5);
        assert_eq!(Proxy::parse("https://1.2.3.4:8080", Protocol::Http).unwrap().protocol, Protocol::Http);
    }

    #[test]
    fn parse_strips_credentials() {
        assert_eq!(Proxy::parse("user:pass@1.2.3.4:3128", Protocol::Http).unwrap().address(), "1.2.3.4:3128");
    }

    #[test]
    fn parse_default_protocol() {
        assert_eq!(Proxy::parse("1.2.3.4:1080", Protocol::Socks5).unwrap().protocol, Protocol::Socks5);
    }

    #[test]
    fn rejects_bogon_and_garbage() {
        for bad in ["127.0.0.1:8080", "10.0.0.1:8080", "192.168.1.1:8080", "172.16.0.1:8080", "notanip:8080", "1.2.3.4:999999", "1.2.3.4", "999.1.1.1:8080"] {
            assert!(Proxy::parse(bad, Protocol::Http).is_none(), "should reject {bad}");
        }
    }

    #[test]
    fn bogon_helper() {
        assert!(is_bogon("10.1.1.1") && is_bogon("172.31.255.255"));
        assert!(!is_bogon("8.8.8.8") && !is_bogon("172.32.0.1"));
    }

    #[test]
    fn dedup_by_identity() {
        use std::collections::HashSet;
        let a = Proxy::new("1.2.3.4", 8080, Protocol::Http);
        let b = Proxy::new("1.2.3.4", 8080, Protocol::Http);
        let c = Proxy::new("1.2.3.4", 8080, Protocol::Socks5);
        let set: HashSet<_> = [a, b, c].into_iter().collect();
        assert_eq!(set.len(), 2);
    }
}
