// src/check.rs — verify proxies with a real HTTPS request tunneled through them. Rust 2021
use std::sync::Arc;
use std::time::{Duration, Instant};
use std::{io, net::Ipv4Addr};

use futures::stream::{self, StreamExt};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};
use tokio_rustls::TlsConnector;

use crate::config::{parse_check_url, Config};
use crate::model::{Checked, Protocol, Proxy};
use crate::proto::{http_connect, socks4_connect, socks5_connect};

/// Validate candidates concurrently; return only the live ones (latency + exit IP).
/// Each check opens a raw tunnel through the proxy, does a real TLS request to the
/// check URL, and reads the exit IP — so "alive" means "forwards HTTPS", not merely
/// "port open". Rust keeps thousands of these tunnels in flight cheaply.
pub async fn check_all<F>(cands: Vec<Proxy>, cfg: &Config, progress: F) -> Vec<Checked>
where
    F: Fn(usize, usize, usize),
{
    let total = cands.len();
    if total == 0 {
        return Vec::new();
    }

    let (host, port, path) = parse_check_url(&cfg.settings.check_url);
    let server_name = match ServerName::try_from(host.clone()) {
        Ok(n) => n,
        Err(_) => {
            eprintln!("[!] invalid check_url host: {host}");
            return Vec::new();
        }
    };

    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let tls_config = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .expect("tls protocol versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connector = TlsConnector::from(Arc::new(tls_config));

    let host: Arc<str> = Arc::from(host.as_str());
    let path: Arc<str> = Arc::from(path.as_str());
    let ua: Arc<str> = Arc::from(cfg.settings.user_agent.as_str());
    let connect_to = Duration::from_secs_f64(cfg.settings.connect_timeout);
    let total_to = Duration::from_secs_f64(cfg.settings.timeout);
    let concurrency = cfg.settings.concurrency.max(1);

    let futs = cands.into_iter().map(|proxy| {
        let (host, path, ua) = (host.clone(), path.clone(), ua.clone());
        let connector = connector.clone();
        let name = server_name.clone();
        async move { check_one(proxy, &host, port, &path, &ua, connector, name, connect_to, total_to).await }
    });

    let mut stream = stream::iter(futs).buffer_unordered(concurrency);
    let mut alive = Vec::new();
    let mut done = 0usize;
    while let Some(res) = stream.next().await {
        done += 1;
        if let Some(c) = res {
            alive.push(c);
        }
        if done % 2000 == 0 {
            progress(done, total, alive.len());
        }
    }
    progress(done, total, alive.len());
    alive
}

#[allow(clippy::too_many_arguments)]
async fn check_one(
    proxy: Proxy,
    check_host: &str,
    check_port: u16,
    path: &str,
    ua: &str,
    connector: TlsConnector,
    server_name: ServerName<'static>,
    connect_to: Duration,
    total_to: Duration,
) -> Option<Checked> {
    let start = Instant::now();
    let work = async {
        let mut s = timeout(connect_to, TcpStream::connect((proxy.host.as_str(), proxy.port)))
            .await
            .ok()?
            .ok()?;
        // Open a tunnel to check_host:check_port through the proxy...
        match proxy.protocol {
            Protocol::Http => http_connect(&mut s, check_host, check_port).await.ok()?,
            Protocol::Socks5 => socks5_connect(&mut s, check_host, check_port).await.ok()?,
            Protocol::Socks4 => socks4_connect(&mut s, check_host, check_port).await.ok()?,
        }
        // ...then do a genuine TLS request over it and read the exit IP.
        let mut tls = connector.connect(server_name, s).await.ok()?;
        write_origin_get(&mut tls, check_host, path, ua).await.ok()?;
        read_response(&mut tls).await.ok()
    };

    let body = timeout(total_to, work).await.ok()??;
    let ok = body.starts_with("HTTP/") && (body.contains(" 200 ") || body.contains("200 OK"));
    if !ok {
        return None;
    }
    let exit_ip = body
        .split_once("\r\n\r\n")
        .and_then(|(_, b)| b.split_whitespace().next())
        .filter(|t| t.parse::<Ipv4Addr>().is_ok())
        .map(|t| t.to_string());
    Some(Checked {
        proxy,
        latency_ms: start.elapsed().as_millis() as u64,
        exit_ip,
    })
}

async fn write_origin_get<S: AsyncWrite + Unpin>(s: &mut S, host: &str, path: &str, ua: &str) -> io::Result<()> {
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: {ua}\r\nAccept: */*\r\nConnection: close\r\n\r\n"
    );
    s.write_all(req.as_bytes()).await
}

async fn read_response<S: AsyncRead + Unpin>(s: &mut S) -> io::Result<String> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 2048];
    loop {
        let n = s.read(&mut chunk).await?;
        if n == 0 || buf.len() > 8192 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}
