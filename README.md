<p align="center">
  <img src="docs/public/monoize-wordmark.svg" alt="Monoize" width="320" />
</p>

<p align="center">
  Use any model in Claude Code, Codex and your other AI tools, through one address and one key.<br />
  An AI API gateway in a single Rust binary, for yourself, your team or your own site.
</p>

<p align="center">
  <a href="https://monoize.dev/en/docs">Docs</a> · <a href="#quick-start">Quick Start</a> · <a href="#supported-protocols">Protocols</a> · <a href="https://github.com/Ikaleio/monoize/releases">Releases</a> · <a href="README.zh-CN.md">简体中文</a>
</p>

<table>
  <tbody>
    <tr>
      <th align="center" width="50%">Dashboard</th>
      <th align="center" width="50%">Request logs</th>
    </tr>
    <tr>
      <td align="center"><a href="docs/public/images/en/dashboard.webp"><img src="docs/public/images/en/dashboard.webp" alt="Monoize Dashboard" /></a></td>
      <td align="center"><a href="docs/public/images/en/request-logs.webp"><img src="docs/public/images/en/request-logs.webp" alt="Monoize Request logs" /></a></td>
    </tr>
    <tr>
      <th align="center">Providers</th>
      <th align="center">API keys</th>
    </tr>
    <tr>
      <td align="center"><a href="docs/public/images/en/providers.webp"><img src="docs/public/images/en/providers.webp" alt="Monoize Providers" /></a></td>
      <td align="center"><a href="docs/public/images/en/api-keys.webp"><img src="docs/public/images/en/api-keys.webp" alt="Monoize API keys" /></a></td>
    </tr>
  </tbody>
</table>

Claude Code wants an Anthropic address, Codex wants an OpenAI one, and each upstream gave you another key. Monoize sits in between. It holds the upstream keys, converts between the formats and moves on to the next upstream when one fails. Your tools only know Monoize.

## What it does

### Any client with any model

Run GPT in Claude Code, or Claude in Codex. Thinking, encrypted reasoning, parallel tool calls, tool results with images, and streaming survive the conversion. So do web search and Codex's compaction and patch tool.

Every text protocol goes through one shared representation, backed by more than 11,000 [protocol test cases](e2e/protocol). When an upstream does things its own way, such as pictures hidden in Markdown or reasoning in `<think>` tags, [there is a switch for it](https://monoize.dev/en/docs/quirks). You can also [write a transform in JavaScript](https://monoize.dev/en/docs/custom-transforms).

### See where every request went

The log updates live and shows each upstream that a request tried, the time to the first token, the tokens and the cost. Search it by user, model, channel or conversation. If an answer still looks wrong, capture the request and compare what the client sent with what the upstream received.

### Keep working when an upstream fails

Set priorities and weights. Monoize takes a failing channel out, tests it in the background and puts it back when it recovers. A conversation stays on the same channel, so prompt caches keep working.

### Send less over slow networks

Codex sends the whole conversation again with every tool call. Over a [Responses WebSocket](https://monoize.dev/en/docs/websocket), Monoize sends the upstream only the new part. You can also [link two instances](https://monoize.dev/en/docs/linking-gateways), one near you and one near the upstream. Traffic between them is compressed, and an answer continues after a short connection loss.

### Try a new channel in the Playground

Pick a group, an API key or one specific channel, then chat or draw. A channel can be tested before you enable it. Each answer shows its time and cost, and you can keep editing a picture in the same conversation.

### Share it or run a site

- **Groups:** Decide who can use which upstreams, at what multiplier, and which groups automatic routing may use.
- **Billing:** Model prices stay up to date with [models.dev](https://models.dev). Give users a balance or a subscription plan, and take payments through Stripe, Alipay or EPay.
- **Accounts:** Open registration, invite codes or closed. Redemption codes, email verification, password recovery, passkeys and two-factor sign-in are built in.
- **Automation:** Manage users, balances, channels and codes from a script with an [access token](https://monoize.dev/en/docs/automation).

## Choose an edition

| | For | Settings |
| --- | --- | --- |
| **Server** | A team, a site, or anyone who wants a web dashboard with logs and billing | In the browser. SQLite by default, PostgreSQL if you want it, no Redis |
| **[Desktop app](https://monoize.dev/en/docs/desktop)** | Coding tools on your own Windows, macOS or Linux computer | In the app. It also connects your tools for you |
| **[Lite](https://monoize.dev/en/docs/lite)** | One person or a small machine | One TOML file, no database |

## Quick start

These steps start the server edition. Pick one:

```bash
# With Bun or Node
bunx monoize serve
npx monoize serve

# With Docker
docker run -d --name monoize -p 8080:8080 -v monoize-data:/app/data ghcr.io/ikaleio/monoize:latest

# As a standalone program on Linux or macOS
curl -fsSL https://monoize.dev/install.sh | sh -s -- monoize
monoize serve
```

1. Open `http://localhost:8080` and sign up. The first account becomes the super admin, with an unlimited balance.
2. In **Providers**, add an upstream with its key and pick the models you want.
3. In **API Keys**, create a key.
4. [Enter the address and the key in your client](https://monoize.dev/en/docs/clients).

On a trusted LAN, if you can reach port 8080 directly, open the server's private IPv4 address, for example `http://192.168.1.10:8080`. Password sign-in needs no extra cookie settings. HTTP sends passwords, session cookies and API keys in plain text. Use HTTPS with a reverse proxy, on shared networks and over the internet.

[Your first request](https://monoize.dev/en/docs/first-request) explains each step. For Windows, HTTPS and running as a service, see [Deploy to a server](https://monoize.dev/en/docs/deploy).

<details>
<summary>Docker Compose</summary>

```yaml
services:
  monoize:
    image: ghcr.io/ikaleio/monoize:latest
    container_name: monoize
    ports:
      - "8080:8080"
    volumes:
      - monoize-data:/app/data
    environment:
      MONOIZE_LISTEN: 0.0.0.0:8080
      MONOIZE_DATABASE_DSN: sqlite:///app/data/monoize.db
      # To use PostgreSQL, uncomment this line and replace the one above:
      # MONOIZE_DATABASE_DSN: postgres://user:password@postgres:5432/monoize
    restart: unless-stopped

volumes:
  monoize-data:
```

The container runs as `999:999`. If you mount an existing directory instead of a volume, make that user its owner first.

</details>

<details>
<summary>Build from source</summary>

You need stable Rust and [Bun](https://bun.sh/). The build includes the frontend.

```bash
cargo build --release
./target/release/monoize serve
```

</details>

Two environment variables matter at startup. Everything else is in **System Settings**.

| Variable | Default | |
| --- | --- | --- |
| `MONOIZE_LISTEN` | `0.0.0.0:8080` | Address and port |
| `MONOIZE_DATABASE_DSN` | `sqlite://./data/monoize.db` | SQLite or PostgreSQL. `DATABASE_URL` works too |

## Supported protocols

| | Clients can use | Upstreams can use |
| --- | --- | --- |
| **Chat** | Responses (HTTP and WebSocket), Chat Completions, Anthropic Messages, Gemini | The same, with the variants of Codex, OpenAI, DeepSeek, OpenRouter and Vercel |
| **Images** | OpenAI Images, or any chat protocol | OpenAI Images, OpenRouter Images, Replicate, and chat models that draw |
| **Embeddings** | OpenAI, Gemini | OpenAI, OpenRouter, Gemini |
| **Decisions** | System One, OpenAI, OpenRouter, Gemini | The same |
| **Between instances** | [URP](https://monoize.dev/en/docs/urp) | URP |

All paths are in [API endpoints](https://monoize.dev/en/docs/endpoints).

## Help

- Something doesn't work: check [Common errors](https://monoize.dev/en/docs/errors), then [open an issue](https://github.com/Ikaleio/monoize/issues/new/choose). English and Chinese are both fine.
- You found a vulnerability: [report it privately](SECURITY.md).

## License

[MIT](LICENSE)
