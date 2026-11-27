// src/proto.rs — proxy handshake helpers (HTTP CONNECT, SOCKS4/4a, SOCKS5). Rust 2021
use std::io;
use std::net::Ipv4Addr;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

fn err(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Other, msg)
}

/// Ask an HTTP proxy to open a tunnel to host:port (used for HTTPS/CONNECT).
pub async fn http_connect(s: &mut TcpStream, host: &str, port: u16) -> io::Result<()> {
    let req = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n\r\n");
    s.write_all(req.as_bytes()).await?;
    let mut buf = [0u8; 384];
    let n = s.read(&mut buf).await?;
    if n == 0 {
        return Err(err("http connect: empty reply"));
    }
    let head = &buf[..n];
    if head.windows(5).any(|w| w == b" 200 ") || head.windows(23).any(|w| w == b"200 Connection establi") {
        Ok(())
    } else {
        Err(err("http connect: non-200"))
    }
}

/// SOCKS5 no-auth CONNECT to host:port (host sent as a domain for remote DNS).
pub async fn socks5_connect(s: &mut TcpStream, host: &str, port: u16) -> io::Result<()> {
    s.write_all(&[0x05, 0x01, 0x00]).await?;
    let mut greet = [0u8; 2];
    s.read_exact(&mut greet).await?;
    if greet != [0x05, 0x00] {
        return Err(err("socks5: no-auth rejected"));
    }

    let hb = host.as_bytes();
    if hb.len() > 255 {
        return Err(err("socks5: host too long"));
    }
    let mut req = Vec::with_capacity(7 + hb.len());
    req.extend_from_slice(&[0x05, 0x01, 0x00, 0x03, hb.len() as u8]);
    req.extend_from_slice(hb);
    req.extend_from_slice(&port.to_be_bytes());
    s.write_all(&req).await?;

    let mut head = [0u8; 4];
    s.read_exact(&mut head).await?;
    if head[0] != 0x05 || head[1] != 0x00 {
        return Err(err("socks5: connect failed"));
    }
    // Consume BND.ADDR + BND.PORT so the stream sits at the start of tunneled data.
    let addr_len = match head[3] {
        0x01 => 4,
        0x04 => 16,
        0x03 => {
            let mut l = [0u8; 1];
            s.read_exact(&mut l).await?;
            l[0] as usize
        }
        _ => return Err(err("socks5: bad atyp")),
    };
    let mut skip = vec![0u8; addr_len + 2];
    s.read_exact(&mut skip).await?;
    Ok(())
}

/// SOCKS4 CONNECT, upgrading to SOCKS4a (remote DNS) when host is not a bare IPv4.
pub async fn socks4_connect(s: &mut TcpStream, host: &str, port: u16) -> io::Result<()> {
    let mut req = vec![0x04u8, 0x01];
    req.extend_from_slice(&port.to_be_bytes());
    if let Ok(ip) = host.parse::<Ipv4Addr>() {
        req.extend_from_slice(&ip.octets());
        req.push(0x00); // empty user id
    } else {
        req.extend_from_slice(&[0, 0, 0, 1]); // 0.0.0.x => SOCKS4a remote resolve
        req.push(0x00); // empty user id
        req.extend_from_slice(host.as_bytes());
        req.push(0x00);
    }
    s.write_all(&req).await?;
    let mut reply = [0u8; 8];
    s.read_exact(&mut reply).await?;
    if reply[1] == 0x5A {
        Ok(())
    } else {
        Err(err("socks4: request rejected"))
    }
}
