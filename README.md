# proxyforge

[![Discord](https://img.shields.io/badge/Discord-join%20the%20community-5865F2?logo=discord&logoColor=white)](https://discord.com/invite/loaders)

A fast, single-binary CLI to **harvest public proxies, verify them with a real egress request, and serve the live ones through a rotating local proxy** — for web scraping, connectivity testing, and privacy research.

Written in Rust on `tokio`: the checker is raw async sockets, so the concurrency ceiling is your network, not the runtime — it validates tens of thousands of candidates per run and ships as one dependency-free executable.

> **Responsible use.** Public proxies are run by unknown third parties: assume the operator can see and tamper with any **unencrypted** traffic, so never send credentials or anything sensitive through one. Scrape and test only sources and targets you're allowed to, respect sites' Terms of Service and `robots.txt`, and follow the law where you are. This is a tool for legitimate scraping, testing, and research — you are responsible for how you use it.

## Features

- **Scraper** — pulls HTTP / SOCKS4 / SOCKS5 candidates from configurable public feeds, de-duplicates, filters bogon addresses. Honest per-source reporting with `--debug`.
- **Checker** — raw-socket async validation through a real request; records latency and exit IP. Uniform across HTTP (absolute-form), SOCKS4/4a, and SOCKS5 (remote DNS).
- **Rotating bridge** — one local HTTP proxy endpoint that forwards each connection through a rotated upstream (`fastest` / `random` / `round_robin`) with failover and automatic quarantine of dead proxies.
- **Config-driven** — sources and tuning live in `config.toml`; works on built-in defaults if absent.
- **Single binary** — no runtime, no interpreter. `cargo build --release` → one `.exe`.

## Build

```bash
git clone https://github.com/nvdlove/proxyforge
cd proxyforge
cargo build --release
# binary at target/release/proxyforge(.exe)
```

Or install onto your PATH:

```bash
cargo install --path .
```

Requires a Rust toolchain (`rustup`, stable).

## Quickstart

```bash
# Scrape sources and verify in one pass, then show the pool
proxyforge run
proxyforge status

# Serve the verified pool as a local rotating proxy on 127.0.0.1:8899
proxyforge serve

# Point any tool at it
curl -x http://127.0.0.1:8899 https://api.ipify.org
```

## Commands

| Command | What it does |
| --- | --- |
| `proxyforge scrape` | Harvest candidates from the configured sources. |
| `proxyforge check` | Verify previously scraped candidates. `--protocols`, `--limit`, `--concurrency`, `--timeout`, `--fresh`. |
| `proxyforge run` | `scrape` then `check` in one pass. |
| `proxyforge serve` | Run the rotating local proxy bridge. `--port`, `--strategy`. |
| `proxyforge status` | Show scraped/verified counts and the fastest nodes. |

Global flags: `--config <path>`, `--output <dir>`, `--debug`.

Crank concurrency for big sweeps:

```bash
proxyforge run --concurrency 5000 --timeout 5
```

## Configuration

Edit [`config.toml`](config.toml): `[settings]` tunes checking, the bridge, and the
output directory; `[sources]` lists feeds per protocol. Duplicates across sources are
removed automatically. The default `check_url` is an HTTPS IP echo, which the checker
fetches *through* each proxy over real TLS; with no config file present, built-in defaults apply.

## How it works

```
sources ──scrape──> candidates ──check (real fetch)──> alive pool ──serve──> rotating local proxy
                                   latency + exit IP                 failover + quarantine
```

Pool files land in the output directory (`proxies/` by default): `scraped_*.txt`
(candidates), `alive.txt` / `alive_*.txt` (verified, fastest first), and `pool.json`.

A proxy counts as **alive** only when it completes a real **HTTPS** request to
`check_url` *through the proxy* — the checker opens the tunnel (HTTP `CONNECT` or a
SOCKS connect), performs a TLS handshake over it, fetches the page, and reads back the
exit IP. Because the TLS certificate is verified, the exit IP cannot be faked, and an
alive proxy is one that genuinely forwards HTTPS — exactly what the rotating bridge
needs.

## Development

```bash
cargo test
cargo clippy
```

## Credits

Built on the public proxy lists maintained by the community — including
[monosans/proxy-list](https://github.com/monosans/proxy-list),
[TheSpeedX/SOCKS-List](https://github.com/TheSpeedX/SOCKS-List),
[hookzof/socks5_list](https://github.com/hookzof/socks5_list) and
[proxifly/free-proxy-list](https://github.com/proxifly/free-proxy-list) — and the
Rust crates [`tokio`](https://tokio.rs), [`reqwest`](https://github.com/seanmonstar/reqwest),
and [`clap`](https://github.com/clap-rs/clap).

## Community

Questions, proxy-source suggestions, or want to help shape proxyforge? Join the Discord:

**https://discord.com/invite/loaders**

## License

[MIT](LICENSE)
