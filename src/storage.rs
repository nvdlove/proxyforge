// src/storage.rs — read/write the on-disk proxy pool. Rust 2021
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;

use crate::model::{Checked, Protocol, Proxy};

pub struct Storage {
    pub dir: PathBuf,
}

impl Storage {
    pub fn new(dir: impl AsRef<Path>) -> io::Result<Self> {
        let dir = dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir)?;
        Ok(Storage { dir })
    }

    pub fn save_scraped(&self, http: &[Proxy], socks4: &[Proxy], socks5: &[Proxy]) -> io::Result<()> {
        self.write_addrs("scraped_http.txt", http)?;
        self.write_addrs("scraped_socks4.txt", socks4)?;
        self.write_addrs("scraped_socks5.txt", socks5)?;
        Ok(())
    }

    fn write_addrs(&self, name: &str, proxies: &[Proxy]) -> io::Result<()> {
        let mut lines: Vec<String> = proxies.iter().map(|p| p.address()).collect();
        lines.sort();
        lines.dedup();
        fs::write(self.dir.join(name), lines.join("\n"))
    }

    pub fn load_candidates(&self, protocols: &[Protocol]) -> Vec<Proxy> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for &proto in protocols {
            let name = format!("scraped_{}.txt", proto.as_str());
            if let Ok(text) = fs::read_to_string(self.dir.join(name)) {
                for line in text.lines() {
                    if let Some(p) = Proxy::parse(line, proto) {
                        if seen.insert(p.clone()) {
                            out.push(p);
                        }
                    }
                }
            }
        }
        out
    }

    pub fn save_alive(&self, alive: &[Checked], merge: bool) -> io::Result<usize> {
        let mut ranked: Vec<&Checked> = alive.iter().collect();
        ranked.sort_by_key(|c| c.latency_ms);

        let mut urls: Vec<String> = ranked.iter().map(|c| c.proxy.url()).collect();
        if merge {
            if let Ok(existing) = fs::read_to_string(self.dir.join("alive.txt")) {
                let have: HashSet<&str> = urls.iter().map(String::as_str).collect();
                let extra: Vec<String> = existing
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty() && !have.contains(l))
                    .map(String::from)
                    .collect();
                urls.extend(extra);
            }
        }
        fs::write(self.dir.join("alive.txt"), urls.join("\n"))?;

        for proto in Protocol::ALL {
            let subset: Vec<String> = ranked
                .iter()
                .filter(|c| c.proxy.protocol == proto)
                .map(|c| c.proxy.address())
                .collect();
            if !subset.is_empty() {
                fs::write(self.dir.join(format!("alive_{}.txt", proto.as_str())), subset.join("\n"))?;
            }
        }

        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let fastest: Vec<_> = ranked
            .iter()
            .take(10)
            .map(|c| json!({ "url": c.proxy.url(), "latency_ms": c.latency_ms, "exit_ip": c.exit_ip }))
            .collect();
        let meta = json!({
            "updated_at": now,
            "total_alive": urls.len(),
            "verified_this_run": ranked.len(),
            "fast_count": ranked.iter().filter(|c| c.latency_ms < 1500).count(),
            "fastest": fastest,
        });
        fs::write(self.dir.join("pool.json"), serde_json::to_string_pretty(&meta).unwrap_or_default())?;
        Ok(urls.len())
    }

    pub fn load_alive(&self) -> Vec<Proxy> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        if let Ok(text) = fs::read_to_string(self.dir.join("alive.txt")) {
            for line in text.lines() {
                if let Some(p) = Proxy::parse(line, Protocol::Http) {
                    if seen.insert(p.clone()) {
                        out.push(p);
                    }
                }
            }
        }
        out
    }

    pub fn count(&self, name: &str) -> usize {
        fs::read_to_string(self.dir.join(name))
            .map(|t| t.lines().filter(|l| !l.trim().is_empty()).count())
            .unwrap_or(0)
    }
}
