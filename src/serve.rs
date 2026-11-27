// src/serve.rs — rotating local forward-proxy bridge. Rust 2021
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use tokio::io::{copy_bidirectional, AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

use crate::config::Config;
use crate::model::{Protocol, Proxy};
use crate::proto::{http_connect, socks4_connect, socks5_connect};
use crate::rotate::Rotator;

pub async fn serve(rotator: Arc<Rotator>, cfg: &Config) -> Result<()> {
    let addr = format!("{}:{}", cfg.settings.listen_host, cfg.settings.listen_port);
    let listener = TcpListener::bind(&addr).await?;
    println!(
        "[*] proxyforge bridge on http://{addr} | {} proxies | strategy={:?}",
        rotator.len(),
        rotator.strategy()
    );
    println!("[*] point your tool at  http_proxy=http://{addr}");

    let connect_to = cfg.connect_timeout();
    let listen_port = cfg.settings.listen_port;
    loop {
        let (client, _) = listener.accept().await?;
        let rot = rotator.clone();
        tokio::spawn(async move {
            let _ = handle(client, rot, connect_to, listen_port).await;
        });
    }
}

async fn handle(mut client: TcpStream, rotator: Arc<Rotator>, connect_to: Duration, listen_port: u16) -> Result<()> {
    let raw = read_headers(&mut client).await?;
    if raw.is_empty() {
        return Ok(());
    }
    let (host, tport, is_connect) = parse_request(&raw);
    if host.is_empty() {
        let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
        return Ok(());
    }
    if (host == "127.0.0.1" || host == "localhost") && tport == listen_port {
        let _ = client
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"status\":\"ok\"}")
            .await;
        return Ok(());
    }

    let mut upstream: Option<TcpStream> = None;
    for _ in 0..4u8 {
        let Some(proxy) = rotator.get() else { break };
        match connect_upstream(&host, tport, &proxy, connect_to).await {
            Ok(s) => {
                rotator.report_success(&proxy);
                println!("[+] {host}:{tport} via {}", proxy.url());
                upstream = Some(s);
                break;
            }
            Err(_) => rotator.report_failure(&proxy),
        }
    }

    let Some(mut up) = upstream else {
        let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n").await;
        return Ok(());
    };

    if is_connect {
        client
            .write_all(b"HTTP/1.1 200 Connection Established\r\nProxy-Agent: proxyforge\r\n\r\n")
            .await?;
    } else {
        up.write_all(raw.as_bytes()).await?;
    }
    let _ = copy_bidirectional(&mut client, &mut up).await;
    Ok(())
}

async fn connect_upstream(host: &str, port: u16, proxy: &Proxy, to: Duration) -> Result<TcpStream> {
    let mut s = timeout(to, TcpStream::connect((proxy.host.as_str(), proxy.port))).await??;
    match proxy.protocol {
        Protocol::Http => http_connect(&mut s, host, port).await?,
        Protocol::Socks5 => socks5_connect(&mut s, host, port).await?,
        Protocol::Socks4 => socks4_connect(&mut s, host, port).await?,
    }
    Ok(s)
}

async fn read_headers(client: &mut TcpStream) -> Result<String> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 2048];
    loop {
        let n = client.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 65536 {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn parse_request(raw: &str) -> (String, u16, bool) {
    let mut lines = raw.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_ascii_uppercase();
    let uri = parts.next().unwrap_or("");

    if method == "CONNECT" {
        let (h, p) = uri.rsplit_once(':').unwrap_or((uri, "443"));
        return (h.to_string(), p.parse().unwrap_or(443), true);
    }
    if let Some(rest) = uri.strip_prefix("http://") {
        let hostport = rest.split('/').next().unwrap_or(rest);
        let (h, p) = match hostport.rsplit_once(':') {
            Some((h, p)) => (h, p.parse().unwrap_or(80)),
            None => (hostport, 80),
        };
        return (h.to_string(), p, false);
    }
    for line in lines {
        let lower = line.to_ascii_lowercase();
        if let Some(v) = lower.strip_prefix("host:") {
            let hostport = v.trim();
            let (h, p) = match hostport.rsplit_once(':') {
                Some((h, p)) => (h.to_string(), p.parse().unwrap_or(80)),
                None => (hostport.to_string(), 80),
            };
            return (h, p, false);
        }
    }
    (String::new(), 0, false)
}
