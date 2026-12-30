<p align="center">
  <img src="docs/public/monoize-wordmark.svg" alt="Monoize" width="320" />
</p>

<p align="center">
  A single-binary Rust AI API gateway for solo developers and small teams.<br />
  Solid protocol translation, lean on bandwidth and latency, single-file deployment, and comfortable to operate day to day.
</p>

<p align="center">
  <a href="https://monoize.dev/en/docs">Docs</a> · <a href="#quick-start">Quick Start</a> · <a href="#supported-protocols">Protocols</a> · <a href="https://github.com/Ikaleio/monoize/releases">Releases</a> · <a href="README.zh-CN.md">简体中文</a>
</p>

<table>
  <tbody>
    <tr>
      <th align="center" width="50%">Dashboard</th>
      <th align="center" width="50%">Request Logs</th>
    </tr>
    <tr>
      <td align="center"><a href="docs/public/images/en/dashboard.webp"><img src="docs/public/images/en/dashboard.webp" alt="Monoize dashboard" /></a></td>
      <td align="center"><a href="docs/public/images/en/request-logs.webp"><img src="docs/public/images/en/request-logs.webp" alt="Monoize live request logs" /></a></td>
    </tr>
    <tr>
      <th align="center">Providers</th>
      <th align="center">API Keys</th>
    </tr>
    <tr>
      <td align="center"><a href="docs/public/images/en/providers.webp"><img src="docs/public/images/en/providers.webp" alt="Monoize providers and channels" /></a></td>
      <td align="center"><a href="docs/public/images/en/api-keys.webp"><img src="docs/public/images/en/api-keys.webp" alt="Monoize API keys" /></a></td>
    </tr>
    <tr>
      <th align="center">Groups</th>
      <th align="center">Users</th>
    </tr>
    <tr>
      <td align="center"><a href="docs/public/images/en/groups.webp"><img src="docs/public/images/en/groups.webp" alt="Monoize groups" /></a></td>
      <td align="center"><a href="docs/public/images/en/users.webp"><img src="docs/public/images/en/users.webp" alt="Monoize users" /></a></td>
    </tr>
  </tbody>
</table>

## Solid, Thorough Protocol Translation

- Every text protocol goes through a shared intermediate representation (IR) before being rendered back out, backed by roughly **16,000 tests** across the translation layer.
- Covers the protocols people use every day: OpenAI Responses (HTTP and WebSocket, including Codex WS), Chat Completions (including common OpenAI, DeepSeek, OpenRouter, and Vercel variants), Anthropic Messages, Google Gemini, Embeddings, several image generation and editing APIs (OpenAI Image, OpenRouter Image, Replicate), and decision-model APIs (System One, OpenAI Decisions).
- Cross-protocol translation preserves thinking blocks, encrypted reasoning content, parallel tool calls, multi-part tool results, and streaming state.
- Ships with built-in middleware rules for common cases, plus custom JavaScript scripts and configurable protocol parsing policies for clients or upstreams that stray from the spec. For example, if an image upstream returns base64 images embedded in Markdown, Monoize extracts them and returns them in the standard format expected by a downstream Responses API or OpenAI Image API client. Prompt cache breakpoints, reasoning format conversion, orphaned tool-call cleanup, and automatic large-image recompression (reading HEIC / AVIF / JXL / WebP / PNG / JPEG and converting down to smaller formats to lower time-to-first-token) can all be configured once and applied across protocols.

## Incremental WebSocket Continuation & Dual-Node Multiplexing

- **Automatic incremental continuation (AutoAppend)**: When an upstream uses Responses API over WebSocket (Codex), Monoize trims the conversation history already sent and forwards only the new turn, cutting uplink bandwidth and lowering time-to-first-token. It also supports continuing from responses stored on the upstream; if the upstream loses context, Monoize automatically resends the full payload within the same request.
- **Dual-node WebSocket multiplexing**: Almost no third-party providers implement standard Responses WS multiplexing yet, so here it is mainly meant for linking **two Monoize instances** (for example, a local or edge entry node talking to a remote upstream node). Multiple incremental requests share one multiplexed connection concurrently, cutting down on repeated handshakes and cross-region overhead.
- Responses, Messages, Gemini, and Chat Completions preserve upstream response IDs across protocol conversions. Treat IDs as opaque values. A Chat client can receive a `resp_…` ID from a Responses upstream. Tool results reference the original call ID, which is distinct from the Responses function item ID.
- For a trusted Monoize peer, set the channel’s static extra header `x-monoize-ttfb: v1`. Each WebSocket turn reports `upstream_ms` and `buffered_ms` on the existing `response.created` event after the first output check. The entry node subtracts only the buffering delay from logged TTFB. TTFT and failover remain unchanged. Missing or invalid reports use local timing.
- Gemini channels forward `minimal`, `low`, `medium`, `high`, `xhigh` and `max` without rounding to a model-specific level. Monoize accepts `minimum` as an alias for `minimal`. The upstream decides which levels a model accepts.

- On final dispatch, incompatible history item IDs get deterministic `mz` aliases derived from the original ID with XXH3. A channel explicitly configured with `x-monoize-ttfb: v1` defers this to its peer. Responses reasoning IDs are never hashed. If the ID conflicts with the reasoning envelope or has an incompatible prefix, Monoize omits the ID and retains the eligible ciphertext.
## Single Binary, Straightforward Routing

- **Light and easy to deploy**: Written in pure Rust with the frontend embedded directly in a single executable. Uses SQLite by default out of the box, switches to PostgreSQL when you need to scale, and does not require Redis. Streaming responses are processed incrementally chunk by chunk, keeping CPU and memory usage low.
- **Dependable routing**: Supports priority-based fallback, weighted load balancing, automatic circuit breaking and recovery probing, session stickiness, and fine-grained retry controls. When an upstream fails, Monoize fails over to backup channels automatically without interrupting the caller.

## Built for Day-to-Day Operations

- **Separate providers from channels**: Keep priorities, groups, rewrite rules, and retry policies at the outer provider level, while each API key or backup channel manages only its own endpoint, credentials, weight, and per-model exceptions. Adding or removing keys, disabling a single route, or running a live health check right from the list never touches the outer rules.
- **Groups and permissions in one place**: On the dedicated groups page, a single dialog lets you set multipliers, decide whether users can self-select a group, and assign members.
- **Hardly ever add models by hand**: Model metadata and pricing sync and merge automatically on a schedule from [models.dev](https://models.dev) and [OpenRouter](https://openrouter.ai) (as well as compatible upstream catalog endpoints), with manual overrides and aliases when you need them. Inconsistent model names across providers are normalized automatically, so new models usually show up without editing a model table.
- **Find failing requests fast**: Logs stream in live over SSE, so even a stuck request shows which route it hit right away instead of leaving you waiting for a timeout. Filter by any combination of user, model, channel, conversation session, time range, status, and token breakdown, and click an entry to inspect its full retry path. When you hit a tricky bug, turn on temporary payload capture to inspect the round-trip traffic.

It also includes per-channel, per-model multiplier overrides, a high-precision billing ledger, team and sub-accounts, plan quotas, and Passkey as well as password + 2FA sign-in.

## Quick Start

> The default installer, the `monoize-lite` npm package and update checks start with **2.0.4**. Until then, download a [prerelease](https://github.com/Ikaleio/monoize/releases), or use Docker or npm's `monoize` for the full server.

For a local gateway without a database or dashboard, install [Lite](https://monoize.dev/en/docs/lite) with `curl -fsSL https://monoize.dev/install.sh | sh` on Linux or macOS, or run `monoize lite` if you already have Monoize.

### Bun / npm

```bash
bunx monoize serve
# or
npx monoize serve
```

Or install it globally and run it directly:

```bash
bun add -g monoize && monoize serve
```

Prebuilt packages cover Linux (x64 / arm64 musl), macOS (arm64), and Windows (x64). Nightly builds are published on [GitHub Releases](https://github.com/Ikaleio/monoize/releases).

### Standalone server

Run `curl -fsSL https://monoize.dev/install.sh | sh -s -- monoize`, then `monoize serve`. See [deployment](https://monoize.dev/en/docs/deploy) for Windows PowerShell and service setup.

### Docker

The image is `ghcr.io/ikaleio/monoize:latest` (`:nightly` for nightly builds), listening on port `8080` with data stored under `/app/data`.

The container entrypoint runs as `999:999` and only adjusts directory ownership when `/app/data` is empty. If you mount an existing directory, set its owner to `999:999` beforehand.

```bash
docker run -d \
  --name monoize \
  -p 8080:8080 \
  -v ./data:/app/data \
  ghcr.io/ikaleio/monoize:latest
```

With Docker Compose:

```yaml
services:
  monoize:
    image: ghcr.io/ikaleio/monoize:latest
    container_name: monoize
    ports:
      - "8080:8080"
    volumes:
      - ./data:/app/data
    environment:
      MONOIZE_LISTEN: 0.0.0.0:8080
      MONOIZE_DATABASE_DSN: sqlite:///app/data/monoize.db
      # Uncomment and replace the DSN to switch to PostgreSQL:
      # MONOIZE_DATABASE_DSN: postgres://user:password@postgres:5432/monoize
    restart: unless-stopped
```

### Build from Source

Requires stable Rust and [Bun](https://bun.sh/):

```bash
cargo build --release
```

The build automatically compiles the frontend and embeds it into `./target/release/monoize`.

### First Run

1. Open `http://localhost:8080` after startup. The first registered account automatically becomes `super_admin`.
2. Add an upstream provider and API key.
3. Adjust model mappings if needed (model metadata and pricing sync automatically).
4. Create an API key for your clients.
5. Point Codex, Claude Code, OpenCode, or any other SDK at your Monoize instance.

### Startup Environment Variables

| Variable | Default | Description |
| --- | --- | --- |
| `MONOIZE_LISTEN` | `0.0.0.0:8080` | Listen address and port |
| `MONOIZE_DATABASE_DSN` | `sqlite://./data/monoize.db` | Database connection string (SQLite or PostgreSQL; also accepts `DATABASE_URL`) |

Other runtime settings can be changed in the dashboard, in the `Server` section of `System Settings`.

### Memory and workers

Use **System Settings → Server → Memory, workers and caches** for each server node. Environment variables such as `MONOIZE_MEMORY_LIMIT_BYTES`, `MONOIZE_STORAGE`, `MONOIZE_WORKER_THREADS` and `MONOIZE_MAX_BLOCKING_THREADS` seed a new node. Saved settings take precedence. Lite uses the same resource manager and reads top-level TOML values.

```toml
storage = "auto"
memory_limit = "2GiB"
memory_target = "auto"
memory_low = "auto"
memory_recovery_secs = 3
payload_memory_threshold = "1MiB"
worker_threads = 0
max_blocking_threads = 0
image_transform_max_concurrency = 0
image_transform_threads = 0
image_transform_cache_ttl_seconds = 86400
```

- Without a limit, Monoize budgets 75% of detected memory, accounting for Linux cgroup limits. Fallbacks are a 512 MiB budget and 2 CPUs. Zero enables automatic thread counts and image concurrency. Changing Tokio threads drains and rebuilds the server runtime. Restart Lite to apply thread changes.
- The default target is 75% of the estimated limit. The low watermark is 87.5% of the target. In `auto`, a large resource or memory pressure triggers temporary file storage. Resources sharing a spool can move together. Once usage stays below the low watermark for the recovery interval, new spools can use memory again. Existing files stay on disk.
- Set `responses_ws_prefix_index_max_bytes` to `0` for automatic sizing. The WS prefix index can use 1/32 of the memory target, bounded to 64 MiB–2 GiB and never above the target. It draws from the shared cache on demand. On upgrade, existing standard profiles with the old 64 MiB default switch to automatic sizing once. Older profiles cannot distinguish a manual 64 MiB limit from the default. Other values stay fixed. To pin 64 MiB, set it again after upgrading.
- With `image_transform_max_concurrency` set to `0`, the default is 80% of the available CPU count rounded down, further bounded by memory and blocking threads, with 1–16 active codecs. A request processes up to three cache misses per batch. Cache hits bypass the codec queue.
- Both editions use a 24-hour image transform cache by default. Set `image_transform_cache_ttl_seconds` to 1–31,536,000 seconds. To keep Lite's previous one-hour lifetime, set it to `3600`. Entries may be evicted earlier to stay within the cache limits.
- `memory` keeps payload spools and the image transform cache in memory and can fail when the budget runs out. `tempdir` uses files for payload spools. Database and durable log settings are independent. Actual memory usage can exceed the estimate due to codecs, network buffers and allocator overhead.
- HTTP inference defaults to 1 GiB per request. WebSocket messages default to 128 MiB. Image compression skips inputs over 64 MiB encoded, 64 million pixels or 256 MiB decoded. Adjust `http_body_max_bytes`, `responses_ws_message_max_bytes`, `image_transform_max_encoded_bytes`, `image_transform_max_pixels` and `image_transform_max_decoded_bytes` as needed.

## Supported Protocols

### Downstream Endpoints

All proxy endpoints also accept an `/api` prefix alias (for example, `/api/v1/responses`).

| Method | Path | Description |
| --- | --- | --- |
| `GET` | `/v1/models`, `/v1/models/{*model}` | List models and fetch model details |
| `POST` | `/v1/models/{*model}` | Gemini-format model invocation |
| `GET` / `POST` | `/v1beta/models`, `/v1beta/models/{*model}` | Native Gemini model listing and invocation |
| `GET` / `POST` | `/v1/urp` | [Native URP](https://monoize.dev/en/docs/urp) over HTTP JSON, SSE or multiplexed WebSocket |
| `GET` / `POST` | `/v1/responses` | OpenAI Responses (HTTP and WebSocket) |
| `GET` / `POST` | `/v1/codex/responses` | Codex Responses (HTTP and WebSocket) |
| `POST` | `/v1/chat/completions` | OpenAI Chat Completions |
| `POST` | `/v1/messages` | Anthropic Messages |
| `POST` | `/v1/messages/count_tokens` | Anthropic token counting |
| `POST` | `/v1/embeddings` | OpenAI Embeddings, including token IDs and the media and document inputs of OpenRouter |
| `POST` | `/v1beta/models/{model}:embedContent`, `:batchEmbedContents` | Gemini Embeddings, converted to and from the OpenAI format |
| `POST` | `/v1/images/generations` | Image generation |
| `POST` | `/v1/images/edits` | Image editing |
| `POST` | `/v1/systemone` | System One decision protocol |
| `POST` | `/v1/decisions` | OpenAI Decisions and OpenRouter Decisions, told apart by the shape of `questions` |
| `POST` | `/v1beta/decisions` | Gemini Decisions protocol |

### Upstream Protocols & Dialects

A single upstream channel can also override the protocol type, dialect, and capabilities per model wildcard.

| Upstream type | Notes and supported dialects |
| --- | --- |
| `urp` | Monoize and Lite relay with automatic WebSocket prefix reuse and HTTP fallback |
| `responses` | OpenAI Responses: `standard` and `codex` dialects, HTTP SSE and WebSocket transports (with automatic incremental continuation, multiplexing, and connection warming) |
| `chat_completion` | OpenAI Chat Completions: 5 built-in dialects (`openai`, `deepseek`, `openrouter`, `vercel`, `generic`) |
| `messages` | Native Anthropic Messages API |
| `gemini` | Native Google Gemini API, including its embeddings and decisions |
| `openai_image` | OpenAI image generation and editing API |
| `openrouter_image` | OpenRouter image generation API |
| `replicate` | Replicate Predictions API |
| `system_one` | System One decision-model API |
| `openai_decisions` | OpenAI Decisions model API |
| `openrouter_decisions` | OpenRouter Decisions API |

## License

Released under the [MIT License](LICENSE).
