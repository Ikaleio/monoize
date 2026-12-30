<p align="center">
  <img src="docs/public/monoize-wordmark.svg" alt="Monoize" width="320" />
</p>

<p align="center">
  面向个人开发者和小团队的 Rust 单二进制 AI API 网关。<br />
  目标是做一个更好用的 <code>new-api</code>：协议转换扎实、省带宽低延迟、单文件好部署，日常维护也顺手。
</p>

<p align="center">
  <a href="https://monoize.dev/zh/docs">文档</a> · <a href="#快速开始">快速开始</a> · <a href="#协议支持">协议支持</a> · <a href="https://github.com/Ikaleio/monoize/releases">Releases</a> · <a href="README.md">English</a>
</p>

<table>
  <tbody>
    <tr>
      <th align="center" width="50%">仪表盘</th>
      <th align="center" width="50%">请求日志</th>
    </tr>
    <tr>
      <td align="center"><a href="docs/public/images/zh/dashboard.webp"><img src="docs/public/images/zh/dashboard.webp" alt="Monoize 仪表盘" /></a></td>
      <td align="center"><a href="docs/public/images/zh/request-logs.webp"><img src="docs/public/images/zh/request-logs.webp" alt="Monoize 实时请求日志" /></a></td>
    </tr>
    <tr>
      <th align="center">Provider 与 Channel</th>
      <th align="center">API 密钥</th>
    </tr>
    <tr>
      <td align="center"><a href="docs/public/images/zh/providers.webp"><img src="docs/public/images/zh/providers.webp" alt="Monoize Provider 与 Channel" /></a></td>
      <td align="center"><a href="docs/public/images/zh/api-keys.webp"><img src="docs/public/images/zh/api-keys.webp" alt="Monoize API 密钥" /></a></td>
    </tr>
    <tr>
      <th align="center">分组</th>
      <th align="center">用户管理</th>
    </tr>
    <tr>
      <td align="center"><a href="docs/public/images/zh/groups.webp"><img src="docs/public/images/zh/groups.webp" alt="Monoize 分组管理" /></a></td>
      <td align="center"><a href="docs/public/images/zh/users.webp"><img src="docs/public/images/zh/users.webp" alt="Monoize 用户管理" /></a></td>
    </tr>
  </tbody>
</table>

## 扎实、全覆盖的协议转换与兼容处理

- 所有文本协议都先转成统一中间表示（IR）再输出，整套转换有约 **16,000 项测试**覆盖。
- 覆盖日常常用的协议：OpenAI Responses（HTTP 与 WebSocket，含 Codex WS）、Chat Completions（含 OpenAI、DeepSeek、OpenRouter、Vercel 等常见变体）、Anthropic Messages、Google Gemini、Embeddings、多种图像生成与编辑接口（OpenAI Image、OpenRouter Image、Replicate），以及决策模型接口（System One、OpenAI Decisions）。
- 跨协议转换完整保留思考过程、加密推理内容、并行工具调用、多段工具返回和流式输出状态。
- 内置常用的中间件规则，也支持编写自定义 JS 脚本和调整协议解析策略，用来应对各种不按标准返回的客户端或上游。比如有些图片模型上游习惯用 Markdown 嵌入 base64 返回图片，Monoize 会把图片提取出来，按标准格式转给下游的 Responses API 或 OpenAI Image API。Prompt Cache 断点、推理格式转换、清理孤立工具调用、自动重压缩大图（支持读取 HEIC / AVIF / JXL / WebP / PNG / JPEG 并转成更小格式以降低首字延迟）也都配一次就能跨协议生效。

## 增量 WebSocket 续接与双节点多路复用

- **自动增量续接（AutoAppend）**：上游走 Responses API over WebSocket（Codex）时，Monoize 会自动裁掉前面已经发过的历史对话，每轮只传新增内容，减少上行带宽消耗并降低首字延迟。它同时支持基于上游已存响应做续接，遇到上游丢失上下文时会在同一次请求里自动补发完整内容。
- **双节点 WebSocket 多路复用**：标准的 Responses WS 多路复用目前基本没有第三方服务商实现，在这里主要用于连接**两个 Monoize 实例**（例如本地或国内入口连接海外节点），通过一条复用连接并发跑多路增量请求，减少反复建连和跨境传输开销。
- Responses、Messages、Gemini 和 Chat Completions 互转时保留上游响应 ID。请把 ID 当作完整字符串使用。例如，Chat 客户端连接 Responses 上游时可能收到 `resp_…`。返回工具结果时应引用原始调用 ID，它与 Responses 的函数调用条目 ID 是两个不同字段。
- 连接可信的 Monoize 节点时，可在渠道的额外请求头里设置固定值 `x-monoize-ttfb: v1`。每轮 WS 请求通过首个输出检查后，出口在原有的 `response.created` 事件上回传上游首帧耗时 `upstream_ms` 和暂存时间 `buffered_ms`。入口记录 TTFB 时只扣掉暂存时间，TTFT 和故障转移规则不变。缺少计时信息或数值异常时沿用本地计时。
- Gemini 渠道直接转发 `minimal`、`low`、`medium`、`high`、`xhigh` 和 `max`，不按模型调整档位。`minimum` 是 `minimal` 的兼容别名。具体模型是否接受由上游决定。

- 最后一跳会按原始 ID 用 XXH3 为格式不兼容的历史项生成带 `mz` 标记的稳定 ID。固定配置了 `x-monoize-ttfb: v1` 的桥接渠道把这一步留给对端。Responses 推理 ID 不参与哈希。若 ID 与推理封装冲突或前缀不兼容，只省略 ID，保留符合回放条件的密文。
## 轻量单文件，路由清晰省心

- **轻量好部署**：纯 Rust 编写，前端直接打进单个可执行文件。默认使用 SQLite 开箱即用，需要扩容再切换 PostgreSQL，不依赖 Redis。流式转发默认按块增量处理，CPU 和内存占用都很低。
- **路由稳妥**：支持按优先级回退、按权重分流、故障自动熔断与探测恢复、会话粘性和精细的重试控制，出问题时自动无感切换到备用线路。

## 顺手的日常运维后台

- **服务商与线路分开管**：把优先级、分组、改写规则和重试策略放在外层（服务商），每把 Key 或备用线路只管自己的地址、凭证、权重和个别模型的例外配置。在同一家上游增删 Key、停用单条线路，或在列表里直接测活，都不会动到外层规则。
- **分组与权限一步配好**：在独立分组页面里，一个弹窗就能定好倍率、是否允许用户自选以及授权给哪些成员。
- **几乎不用手动加模型**：模型信息与价格会定时从 [models.dev](https://models.dev)、[OpenRouter](https://openrouter.ai) 和 `new-api` 自动同步合并，也支持按需手动覆盖或设别名。常见模型在各家之间五花八门的命名会自动规整，新模型上线通常不用手填模型表。
- **异常请求一搜就到**：日志通过 SSE 实时刷出，请求刚发出卡在路上也能立刻看到进了哪条线路，不用等超时报错。搜索框支持按用户、模型、渠道、单次对话（Session）、时间区间、状态和 Token 分布组合过滤，点开就能看完整重试路径；遇到疑难问题再临时开启抓包查看往返报文。

另外也内置了单线路单模型倍率覆写、高精度账本、团队账号与子账号、套餐额度，以及 Passkey 和密码 + 2FA 登录。

## 快速开始

> 默认安装命令、npm 上的 `monoize-lite` 和更新检查从 **2.0.4** 开始可用。发布前请到 [GitHub Releases](https://github.com/Ikaleio/monoize/releases) 下载预发布版，标准版也可以用 Docker 或 npm 上的 `monoize`。

只需要本地网关，不用数据库和网页后台？Linux 或 macOS 用 `curl -fsSL https://monoize.dev/install.sh | sh` 安装 [Lite](https://monoize.dev/zh/docs/lite)，已有标准版则直接运行 `monoize lite`。

### Bun / npm

```bash
bunx monoize serve
# 或者
npx monoize serve
```

也可以全局安装后直接启动：

```bash
bun add -g monoize && monoize serve
```

预编译包支持 Linux（x64 / arm64 musl）、macOS（arm64）和 Windows（x64），nightly 构建发布在 [GitHub Releases](https://github.com/Ikaleio/monoize/releases)。

### 单独安装标准版

运行 `curl -fsSL https://monoize.dev/install.sh | sh -s -- monoize`，再执行 `monoize serve`。Windows PowerShell 命令和服务配置见[正式部署](https://monoize.dev/zh/docs/deploy)。

### Docker

镜像为 `ghcr.io/ikaleio/monoize:latest`（nightly 为 `:nightly`），监听端口 `8080`，数据目录为 `/app/data`。

容器入口以 `999:999` 运行，仅在 `/app/data` 为空时自动修正目录属主。如果挂载已有目录，请提前把属主设为 `999:999`。

```bash
docker run -d \
  --name monoize \
  -p 8080:8080 \
  -v ./data:/app/data \
  ghcr.io/ikaleio/monoize:latest
```

使用 Docker Compose：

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
      # 切换到 PostgreSQL 时取消注释并替换连接串：
      # MONOIZE_DATABASE_DSN: postgres://user:password@postgres:5432/monoize
    restart: unless-stopped
```

### 从源码构建

需要 stable Rust 和 [Bun](https://bun.sh/)：

```bash
cargo build --release
```

构建过程会自动构建前端并嵌入到 `./target/release/monoize`。

### 首次使用

1. 启动后打开 `http://localhost:8080`，第一个注册的账号自动成为 `super_admin`。
2. 添加上游服务商和 API Key。
3. 按需调整模型映射（模型信息与价格会自动同步）。
4. 创建供客户端使用的 API Key。
5. 将 Codex、Claude Code、OpenCode 或其他 SDK 的接口地址指向 Monoize。

### 启动环境变量

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `MONOIZE_LISTEN` | `0.0.0.0:8080` | 监听地址与端口 |
| `MONOIZE_DATABASE_DSN` | `sqlite://./data/monoize.db` | 数据库连接串（支持 SQLite 和 PostgreSQL，也接受 `DATABASE_URL`） |

其他运行时配置可在后台「系统设置」的「服务器」部分修改。

### 内存与线程

标准版在 **系统设置 → 服务器 → 内存、线程与缓存** 中按节点设置。首次启动也可以用 `MONOIZE_MEMORY_LIMIT_BYTES`、`MONOIZE_STORAGE`、`MONOIZE_WORKER_THREADS`、`MONOIZE_MAX_BLOCKING_THREADS` 等环境变量初始化。已保存的节点配置优先。Lite 使用相同的资源管理器，在 TOML 顶层填写参数。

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

- 省略内存上限时，默认使用可探测内存的 75%，Linux 会考虑 cgroup 限额。读不到内存时回退到 512 MiB，CPU 探测失败按 2 核估算。线程数和图片并发填 0 自动计算。修改 Tokio 线程数时，标准版等待请求排空并重建线程池，Lite 需要重启。
- 常态水位默认是估算上限的 75%，恢复水位默认是常态的 87.5%。`auto` 在单个外挂资源超过阈值或出现内存压力时转存至临时文件。共享存储中的其他资源可能一起转存。持续低于恢复水位后，新资源可以再次使用内存。旧文件不会主动回迁。
- `responses_ws_prefix_index_max_bytes` 设为 `0` 时，WS 前缀索引上限自动取常态水位的 1/32，范围为 64 MiB 至 2 GiB，且不会超过常态水位。索引按需使用共享缓存额度。旧版标准版会把默认值一并写入数据库，升级时会将旧的 64 MiB 一次性迁为自动，保留其他固定值。旧配置无法区分手填的 64 MiB 和默认值，若要固定为 64 MiB，升级后再设一次。
- `image_transform_max_concurrency` 填 `0` 时，自动按可用 CPU 数的 80% 向下取整，再按内存和阻塞线程数限制为 1 至 16 个并发。多图请求每批最多处理 3 张未命中的图片，缓存命中无需排编解码队。
- 标准版和 Lite 的图片转换缓存默认都保留 24 小时。`image_transform_cache_ttl_seconds` 可设为 1 至 31,536,000 秒。要沿用 Lite 原先的 1 小时，填 `3600`。容量不足时仍会提前淘汰。
- `memory` 只用内存存放临时正文和图片转换缓存。额度不足会失败。`tempdir` 直接使用临时文件。存储方式不改变数据库和持久化日志设置。内存上限是进程估算值，图片编解码、网络缓冲和分配器仍可能令实际峰值超过预算。
- 推理 HTTP 请求默认最大 1 GiB，WebSocket 单条消息默认 128 MiB。单图转换默认最多 64 MiB 编码数据、6400 万像素和 256 MiB 解码输出。可调整 `http_body_max_bytes`、`responses_ws_message_max_bytes`、`image_transform_max_encoded_bytes`、`image_transform_max_pixels` 和 `image_transform_max_decoded_bytes`。超过图片转换限制会跳过压缩，其他协议和请求限制仍然生效。

## 协议支持

### 下游入口

所有转发路径都接受 `/api` 前缀别名（例如 `/api/v1/responses`）。

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/v1/models`, `/v1/models/{*model}` | 模型列表与详情 |
| `POST` | `/v1/models/{*model}` | Gemini 格式模型调用 |
| `GET` / `POST` | `/v1beta/models`, `/v1beta/models/{*model}` | Gemini 原生模型列表与调用 |
| `GET` / `POST` | `/v1/urp` | [原生 URP](https://monoize.dev/zh/docs/urp)，支持 HTTP JSON、SSE 和 WebSocket 多路复用 |
| `GET` / `POST` | `/v1/responses` | OpenAI Responses（HTTP 与 WebSocket） |
| `GET` / `POST` | `/v1/codex/responses` | Codex Responses（HTTP 与 WebSocket） |
| `POST` | `/v1/chat/completions` | OpenAI Chat Completions |
| `POST` | `/v1/messages` | Anthropic Messages |
| `POST` | `/v1/messages/count_tokens` | Anthropic Token 计数 |
| `POST` | `/v1/embeddings` | OpenAI Embeddings，也接受 token ID，以及 OpenRouter 的多模态与分段文档输入 |
| `POST` | `/v1beta/models/{model}:embedContent`、`:batchEmbedContents` | Gemini Embeddings，可与 OpenAI 格式互转 |
| `POST` | `/v1/images/generations` | 图像生成 |
| `POST` | `/v1/images/edits` | 图像编辑 |
| `POST` | `/v1/systemone` | System One 决策协议 |
| `POST` | `/v1/decisions` | OpenAI Decisions 与 OpenRouter Decisions 决策协议，按 `questions` 的形状区分 |
| `POST` | `/v1beta/decisions` | Gemini Decisions 决策协议 |

### 上游协议与方言

同一条上游线路也支持按模型通配符单独覆写协议类型、方言与能力配置。

| 上游类型 | 说明与支持的方言 |
| --- | --- |
| `urp` | Monoize 与 Lite 之间的原生转发，支持 WebSocket 自动增量续接和 HTTP 回退 |
| `responses` | OpenAI Responses：支持 `standard`、`codex` 方言，支持 HTTP SSE 与 WebSocket 传输（含自动增量续接、多路复用与连接预热） |
| `chat_completion` | OpenAI Chat Completions：内置 `openai`、`deepseek`、`openrouter`、`vercel`、`generic` 5 种方言 |
| `messages` | Anthropic Messages 原生接口 |
| `gemini` | Google Gemini 原生接口，含 Embeddings 与决策 |
| `openai_image` | OpenAI 图像生成与编辑接口 |
| `openrouter_image` | OpenRouter 图像生成接口 |
| `replicate` | Replicate Predictions 接口 |
| `system_one` | System One 决策模型接口 |
| `openai_decisions` | OpenAI Decisions 决策模型接口 |
| `openrouter_decisions` | OpenRouter Decisions 决策接口 |

## 许可证

本项目基于 [MIT 许可证](LICENSE) 开源。
