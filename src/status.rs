// src/status.rs — print pool telemetry. Rust 2021
use crate::storage::Storage;

pub fn print_status(storage: &Storage) {
    let line = "=".repeat(56);
    println!("{line}");
    println!("  proxyforge — pool status");
    println!("{line}");
    println!("  output dir   : {}", storage.dir.display());
    println!("\n  [scraped candidates]");
    println!("    http       : {}", storage.count("scraped_http.txt"));
    println!("    socks4     : {}", storage.count("scraped_socks4.txt"));
    println!("    socks5     : {}", storage.count("scraped_socks5.txt"));
    println!("\n  [verified alive]");
    println!("    total      : {}", storage.count("alive.txt"));
    println!("    http       : {}", storage.count("alive_http.txt"));
    println!("    socks4     : {}", storage.count("alive_socks4.txt"));
    println!("    socks5     : {}", storage.count("alive_socks5.txt"));

    if let Ok(text) = std::fs::read_to_string(storage.dir.join("pool.json")) {
        if let Ok(meta) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(arr) = meta.get("fastest").and_then(|v| v.as_array()) {
                if !arr.is_empty() {
                    println!("\n  [fastest verified]");
                    for item in arr.iter().take(8) {
                        let url = item.get("url").and_then(|v| v.as_str()).unwrap_or("");
                        let lat = item.get("latency_ms").and_then(|v| v.as_u64()).unwrap_or(0);
                        println!("    {url:<34} {lat:>6} ms");
                    }
                }
            }
        }
    }
    println!("{line}");
}
