// src/main.rs — proxyforge CLI. Rust 2021
mod check;
mod config;
mod model;
mod proto;
mod rotate;
mod scrape;
mod serve;
mod status;
mod storage;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use clap::{Args, Parser, Subcommand};

use crate::config::Config;
use crate::model::Protocol;
use crate::rotate::{Rotator, Strategy};
use crate::storage::Storage;

#[derive(Parser)]
#[command(name = "proxyforge", version, about = "Harvest, verify, and serve public proxies.")]
struct Cli {
    /// Path to config.toml
    #[arg(long, global = true)]
    config: Option<String>,
    /// Output directory for pool files
    #[arg(long, global = true)]
    output: Option<String>,
    /// Show real source/check errors
    #[arg(long, global = true)]
    debug: bool,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Harvest candidates from the configured sources
    Scrape,
    /// Verify previously scraped candidates
    Check(CheckArgs),
    /// Scrape then check in one pass
    Run(CheckArgs),
    /// Run the rotating local proxy bridge
    Serve(ServeArgs),
    /// Show pool telemetry
    Status,
}

#[derive(Args)]
struct CheckArgs {
    /// Protocols to check (default: all)
    #[arg(long, num_args = 1.., value_name = "PROTO")]
    protocols: Vec<String>,
    /// Concurrent checks
    #[arg(long)]
    concurrency: Option<usize>,
    /// Per-check timeout, seconds
    #[arg(long)]
    timeout: Option<f64>,
    /// URL each proxy must fetch (should echo the exit IP over plain HTTP)
    #[arg(long = "check-url")]
    check_url: Option<String>,
    /// Cap number of candidates checked
    #[arg(long)]
    limit: Option<usize>,
    /// Replace the alive pool instead of merging
    #[arg(long)]
    fresh: bool,
}

#[derive(Args)]
struct ServeArgs {
    /// Listen port
    #[arg(long)]
    port: Option<u16>,
    /// Rotation strategy: fastest | random | round_robin
    #[arg(long)]
    strategy: Option<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut cfg = config::load(cli.config.as_deref());
    if let Some(o) = &cli.output {
        cfg.settings.output_dir = PathBuf::from(o);
    }

    match cli.command {
        Cmd::Scrape => cmd_scrape(&cfg, cli.debug).await,
        Cmd::Check(a) => cmd_check(&mut cfg, a).await,
        Cmd::Run(a) => cmd_run(&mut cfg, a, cli.debug).await,
        Cmd::Serve(a) => cmd_serve(&mut cfg, a).await,
        Cmd::Status => {
            status::print_status(&Storage::new(&cfg.settings.output_dir)?);
            Ok(())
        }
    }
}

fn protocols_from(args: &CheckArgs) -> Vec<Protocol> {
    if args.protocols.is_empty() {
        Protocol::ALL.to_vec()
    } else {
        args.protocols.iter().filter_map(|s| s.parse().ok()).collect()
    }
}

fn apply_overrides(cfg: &mut Config, a: &CheckArgs) {
    if let Some(c) = a.concurrency {
        cfg.settings.concurrency = c;
    }
    if let Some(t) = a.timeout {
        cfg.settings.timeout = t;
    }
    if let Some(u) = &a.check_url {
        cfg.settings.check_url = u.clone();
    }
}

fn progress(done: usize, total: usize, alive: usize) {
    let pct = if total > 0 { done * 100 / total } else { 100 };
    println!("  [{pct:3}%] checked {done}/{total} | alive {alive}");
}

fn print_stats(stats: &[scrape::SourceStat], debug: bool) {
    let mut ok: Vec<&scrape::SourceStat> = stats.iter().filter(|s| s.error.is_none()).collect();
    ok.sort_by_key(|s| std::cmp::Reverse(s.added));
    for s in ok {
        println!("  [+] {:<7} +{} <- {}", s.protocol.as_str(), s.added, s.url);
    }
    for s in stats.iter().filter(|s| s.error.is_some()) {
        let msg = if debug {
            s.error.clone().unwrap_or_default()
        } else {
            "failed (use --debug)".to_string()
        };
        println!("  [-] {:<7} {} <- {}", s.protocol.as_str(), msg, s.url);
    }
}

async fn cmd_scrape(cfg: &Config, debug: bool) -> Result<()> {
    let storage = Storage::new(&cfg.settings.output_dir)?;
    println!("[*] harvesting sources...");
    let h = scrape::scrape(cfg).await;
    print_stats(&h.stats, debug);
    storage.save_scraped(&h.http, &h.socks4, &h.socks5)?;
    let total = h.http.len() + h.socks4.len() + h.socks5.len();
    println!(
        "\n[+] harvested {total} unique candidates (http {}, socks4 {}, socks5 {})",
        h.http.len(),
        h.socks4.len(),
        h.socks5.len()
    );
    println!("[+] saved to {}", storage.dir.display());
    Ok(())
}

async fn cmd_check(cfg: &mut Config, a: CheckArgs) -> Result<()> {
    apply_overrides(cfg, &a);
    let storage = Storage::new(&cfg.settings.output_dir)?;
    let protocols = protocols_from(&a);
    let mut cands = storage.load_candidates(&protocols);
    if let Some(l) = a.limit {
        cands.truncate(l);
    }
    if cands.is_empty() {
        println!("[-] no candidates. run 'proxyforge scrape' first.");
        return Ok(());
    }
    println!(
        "[*] checking {} candidates (concurrency={}, timeout={}s)...",
        cands.len(),
        cfg.settings.concurrency,
        cfg.settings.timeout
    );
    let n = cands.len();
    let alive = check::check_all(cands, cfg, progress).await;
    let total = storage.save_alive(&alive, !a.fresh)?;
    println!(
        "\n[+] {} verified alive this run | {total} total in pool ({:.1}% yield)",
        alive.len(),
        alive.len() as f64 * 100.0 / n as f64
    );
    Ok(())
}

async fn cmd_run(cfg: &mut Config, a: CheckArgs, debug: bool) -> Result<()> {
    apply_overrides(cfg, &a);
    let storage = Storage::new(&cfg.settings.output_dir)?;
    println!("[*] harvesting sources...");
    let h = scrape::scrape(cfg).await;
    print_stats(&h.stats, debug);
    storage.save_scraped(&h.http, &h.socks4, &h.socks5)?;

    let mut cands: Vec<_> = Vec::new();
    for proto in protocols_from(&a) {
        match proto {
            Protocol::Http => cands.extend(h.http.iter().cloned()),
            Protocol::Socks4 => cands.extend(h.socks4.iter().cloned()),
            Protocol::Socks5 => cands.extend(h.socks5.iter().cloned()),
        }
    }
    if let Some(l) = a.limit {
        cands.truncate(l);
    }
    println!("\n[*] checking {} candidates...", cands.len());
    let n = cands.len();
    let alive = check::check_all(cands, cfg, progress).await;
    let total = storage.save_alive(&alive, !a.fresh)?;
    let yield_pct = if n > 0 { alive.len() as f64 * 100.0 / n as f64 } else { 0.0 };
    println!("\n[+] {} verified alive | {total} total in pool ({yield_pct:.1}% yield)", alive.len());
    Ok(())
}

async fn cmd_serve(cfg: &mut Config, a: ServeArgs) -> Result<()> {
    if let Some(p) = a.port {
        cfg.settings.listen_port = p;
    }
    if let Some(s) = &a.strategy {
        cfg.settings.rotation_strategy = s.clone();
    }
    let storage = Storage::new(&cfg.settings.output_dir)?;
    let rotator = Arc::new(Rotator::new(
        storage.load_alive(),
        Strategy::parse(&cfg.settings.rotation_strategy),
        cfg.settings.max_failures,
    ));
    if rotator.is_empty() {
        println!("[-] no verified proxies in pool. run 'proxyforge run' first.");
        return Ok(());
    }
    serve::serve(rotator, cfg).await
}
