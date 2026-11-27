// src/scrape.rs — harvest candidate proxies from public source feeds. Rust 2021
use std::collections::HashSet;

use futures::stream::{self, StreamExt};
use reqwest::Client;

use crate::config::Config;
use crate::model::{ip_port_re, Protocol, Proxy};

pub struct SourceStat {
    pub protocol: Protocol,
    pub url: String,
    pub added: usize,
    pub error: Option<String>,
}

pub struct Harvest {
    pub http: Vec<Proxy>,
    pub socks4: Vec<Proxy>,
    pub socks5: Vec<Proxy>,
    pub stats: Vec<SourceStat>,
}

pub async fn scrape(cfg: &Config) -> Harvest {
    let client = Client::builder()
        .user_agent(&cfg.settings.user_agent)
        .timeout(cfg.source_timeout())
        .build()
        .expect("build http client");

    let mut jobs: Vec<(Protocol, String)> = Vec::new();
    for u in &cfg.sources.http {
        jobs.push((Protocol::Http, u.clone()));
    }
    for u in &cfg.sources.socks4 {
        jobs.push((Protocol::Socks4, u.clone()));
    }
    for u in &cfg.sources.socks5 {
        jobs.push((Protocol::Socks5, u.clone()));
    }

    let results: Vec<_> = stream::iter(jobs.into_iter().map(|(proto, url)| {
        let client = client.clone();
        async move { fetch_one(&client, proto, url).await }
    }))
    .buffer_unordered(32)
    .collect()
    .await;

    let mut http = HashSet::new();
    let mut socks4 = HashSet::new();
    let mut socks5 = HashSet::new();
    let mut stats = Vec::new();

    for (proto, url, parsed, error) in results {
        let set = match proto {
            Protocol::Http => &mut http,
            Protocol::Socks4 => &mut socks4,
            Protocol::Socks5 => &mut socks5,
        };
        let before = set.len();
        for p in parsed {
            set.insert(p);
        }
        stats.push(SourceStat { protocol: proto, url, added: set.len() - before, error });
    }

    Harvest {
        http: http.into_iter().collect(),
        socks4: socks4.into_iter().collect(),
        socks5: socks5.into_iter().collect(),
        stats,
    }
}

async fn fetch_one(
    client: &Client,
    proto: Protocol,
    url: String,
) -> (Protocol, String, Vec<Proxy>, Option<String>) {
    match client.get(&url).send().await {
        Ok(resp) => {
            let status = resp.status();
            if !status.is_success() {
                return (proto, url, Vec::new(), Some(format!("HTTP {}", status.as_u16())));
            }
            match resp.text().await {
                Ok(text) => {
                    let mut out = Vec::new();
                    for cap in ip_port_re().captures_iter(&text) {
                        let line = format!("{}:{}", &cap[1], &cap[2]);
                        if let Some(p) = Proxy::parse(&line, proto) {
                            out.push(p);
                        }
                    }
                    (proto, url, out, None)
                }
                Err(e) => (proto, url, Vec::new(), Some(format!("read: {e}"))),
            }
        }
        Err(e) => {
            let msg = if e.is_timeout() {
                "timeout".to_string()
            } else if e.is_connect() {
                "connect error".to_string()
            } else {
                e.to_string()
            };
            (proto, url, Vec::new(), Some(msg))
        }
    }
}
