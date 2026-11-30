# Anyflare (Rust Edition)

## Introduction

Anyflare is a self-deployed Cloudflare Worker download proxy written in Rust (`workers-rs` compiled to WebAssembly) to accelerate and resume downloads through Cloudflare's global edge network.

## Preview

![Anyflare Preview Image](docs/assets/preview.png "Anyflare")

## Features

- **Rust + WebAssembly**: Zero-JS backend worker compiled to `wasm32-unknown-unknown` via `worker-build`
- **Resumable Downloads**: Preserves `Range`, `If-Range`, `206 Partial Content`, `Content-Range`, and `Accept-Ranges` headers
- **CORS & CLI Ready**: Exposes download metadata headers for browser probes and generates `curl` commands
- **Hardened Proxy**: Blocks private/loopback/link-local SSRF targets, restricts to `GET`/`HEAD`, strips `Set-Cookie`, and enforces `Content-Disposition: attachment` + `X-Content-Type-Options: nosniff`
- **Optional Access Control**: Supports `AUTH_TOKEN`, `ALLOWED_HOSTS`, and `BLOCKED_HOSTS` Worker configuration

## Prerequisites

- [Rust](https://rustup.rs/) with `wasm32-unknown-unknown` target:
  ```bash
  rustup target add wasm32-unknown-unknown
  cargo install worker-build --version 0.9.0
  ```
- [Node.js](https://nodejs.org/) (for running `npx wrangler`)

## Deployment

### Easily deploy with Cloudflare Worker

[![Deploy to Cloudflare Workers](https://deploy.workers.cloudflare.com/button)](https://deploy.workers.cloudflare.com/?url=https://github.com/ajshovon/anyflare)

### Manual Deploy

```bash
# Clone this repo
git clone https://github.com/ajshovon/anyflare
cd anyflare

# Run tests
cargo test

# Deploy to Cloudflare Workers
npx wrangler deploy
```

## Optional Configuration

Set optional environment variables or secrets in `wrangler.toml` or via `wrangler secret put`:

- `AUTH_TOKEN` (secret recommended): Require `?token=<value>` or `Authorization: Bearer <value>` on `/proxy` requests
- `ALLOWED_HOSTS`: Comma-separated list of allowed domains (e.g. `github.com,releases.ubuntu.com`)
- `BLOCKED_HOSTS`: Comma-separated list of blocked domains

## Usage

- Web UI: Open your deployed Worker URL and paste any `http://` or `https://` download link
- Direct proxy URL:
  ```bash
  curl -L -J -O "https://your-worker.workers.dev/proxy?url=https%3A%2F%2Fexample.com%2Ffile.zip"
  ```
- Legacy path format (also supported):
  ```bash
  curl -L -J -O "https://your-worker.workers.dev/proxy/https://example.com/file.zip"
  ```

## Development

```bash
# Run unit tests
cargo test

# Build WASM bundle
worker-build --release

# Start local Cloudflare Worker dev server
npx wrangler dev
```
