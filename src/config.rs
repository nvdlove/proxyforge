// src/config.rs — settings + source list (TOML, with built-in defaults). Rust 2021
use std::path::PathBuf;

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub check_url: String,
    pub user_agent: String,
    pub concurrency: usize,
    pub timeout: f64,         // seconds per proxy check
    pub connect_timeout: f64, // seconds to connect
    pub source_timeout: f64,  // seconds to fetch one source feed
    pub fast_threshold_ms: u64,
    pub listen_host: String,
    pub listen_port: u16,
    pub rotation_strategy: String,
    pub max_failures: u32,
    pub output_dir: PathBuf,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            // HTTPS endpoint whose body is just the caller's IP. The checker tunnels
            // to it through the proxy and does a real TLS request, so "alive" means the
            // proxy genuinely forwards HTTPS — and the exit IP it echoes can't be faked.
            check_url: "https://api.ipify.org/".to_string(),
            user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                         (KHTML, like Gecko) Chrome/125.0.0.0 Safari/537.36"
                .to_string(),
            concurrency: 1000,
            timeout: 6.0,
            connect_timeout: 4.0,
            source_timeout: 15.0,
            fast_threshold_ms: 1500,
            listen_host: "127.0.0.1".to_string(),
            listen_port: 8899,
            rotation_strategy: "fastest".to_string(),
            max_failures: 3,
            output_dir: PathBuf::from("proxies"),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Sources {
    pub http: Vec<String>,
    pub socks4: Vec<String>,
    pub socks5: Vec<String>,
}

impl Default for Sources {
    fn default() -> Self {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect();
        Self {
            http: s(&[
                "https://api.proxyscrape.com/v2/?request=displayproxies&protocol=http&timeout=5000",
                "https://raw.githubusercontent.com/monosans/proxy-list/main/proxies/http.txt",
                "https://raw.githubusercontent.com/TheSpeedX/SOCKS-List/master/http.txt",
                "https://raw.githubusercontent.com/proxifly/free-proxy-list/main/proxies/protocols/http/data.txt",
                "https://raw.githubusercontent.com/zloi-user/hideip.me/main/http.txt",
            ]),
            socks4: s(&[
                "https://api.proxyscrape.com/v2/?request=displayproxies&protocol=socks4&timeout=5000",
                "https://raw.githubusercontent.com/TheSpeedX/SOCKS-List/master/socks4.txt",
                "https://raw.githubusercontent.com/monosans/proxy-list/main/proxies/socks4.txt",
            ]),
            socks5: s(&[
                "https://api.proxyscrape.com/v2/?request=displayproxies&protocol=socks5&timeout=5000",
                "https://raw.githubusercontent.com/monosans/proxy-list/main/proxies/socks5.txt",
                "https://raw.githubusercontent.com/TheSpeedX/SOCKS-List/master/socks5.txt",
                "https://raw.githubusercontent.com/hookzof/socks5_list/master/proxy.txt",
            ]),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    pub settings: Settings,
    pub sources: Sources,
}

impl Config {
    pub fn connect_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs_f64(self.settings.connect_timeout)
    }
    pub fn source_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs_f64(self.settings.source_timeout)
    }
}

fn find_config(explicit: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        let pb = PathBuf::from(p);
        return pb.exists().then_some(pb);
    }
    let mut cands = vec![PathBuf::from("config.toml")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            cands.push(dir.join("config.toml"));
        }
    }
    cands.into_iter().find(|p| p.exists())
}

/// Load configuration, falling back to built-in defaults when no file is found.
/// A malformed file is reported and defaults are used rather than aborting.
pub fn load(explicit: Option<&str>) -> Config {
    let Some(path) = find_config(explicit) else {
        return Config::default();
    };
    match std::fs::read_to_string(&path).map(|t| toml::from_str::<Config>(&t)) {
        Ok(Ok(cfg)) => cfg,
        Ok(Err(e)) => {
            eprintln!("[!] {}: {e}; using defaults", path.display());
            Config::default()
        }
        Err(e) => {
            eprintln!("[!] cannot read {}: {e}; using defaults", path.display());
            Config::default()
        }
    }
}

pub fn parse_check_url(url: &str) -> (String, u16, String) {
    // Returns (host, port, path). The checker tunnels to host:port and does TLS,
    // so https:// (port 443) is the meaningful default.
    let (default_port, rest) = if let Some(r) = url.strip_prefix("https://") {
        (443u16, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (80u16, r)
    } else {
        (443u16, url)
    };
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse().unwrap_or(default_port)),
        None => (hostport.to_string(), default_port),
    };
    (host, port, if path.is_empty() { "/".to_string() } else { path.to_string() })
}
