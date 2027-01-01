<p align="center">
  <img src="docs/public/monoize-wordmark.svg" alt="Monoize" width="320" />
</p>

<p align="center">
  一个地址、一把密钥，让 Claude Code、Codex 和其他 AI 工具用上任何模型。<br />
  Rust 写的单文件 AI API 网关，自己用、团队用、开站都行。目标是做一个更好用的 <code>new-api</code>。
</p>

<p align="center">
  <a href="https://monoize.dev/zh/docs">文档</a> · <a href="#快速开始">快速开始</a> · <a href="#支持的协议">支持的协议</a> · <a href="https://github.com/Ikaleio/monoize/releases">Releases</a> · <a href="README.md">English</a>
</p>

<table>
  <tbody>
    <tr>
      <th align="center" width="50%">仪表盘</th>
      <th align="center" width="50%">请求日志</th>
    </tr>
    <tr>
      <td align="center"><a href="docs/public/images/zh/dashboard.webp"><img src="docs/public/images/zh/dashboard.webp" alt="Monoize 仪表盘" /></a></td>
      <td align="center"><a href="docs/public/images/zh/request-logs.webp"><img src="docs/public/images/zh/request-logs.webp" alt="Monoize 请求日志" /></a></td>
    </tr>
    <tr>
      <th align="center">Provider</th>
      <th align="center">API 密钥</th>
    </tr>
    <tr>
      <td align="center"><a href="docs/public/images/zh/providers.webp"><img src="docs/public/images/zh/providers.webp" alt="Monoize Provider" /></a></td>
      <td align="center"><a href="docs/public/images/zh/api-keys.webp"><img src="docs/public/images/zh/api-keys.webp" alt="Monoize API 密钥" /></a></td>
    </tr>
  </tbody>
</table>

Claude Code 要填 Anthropic 的地址，Codex 要填 OpenAI 的，每家上游又各给了一把 Key。Monoize 放在它们中间：上游的 Key 由它保管，格式由它转换，一家挂了自动换下一家。你的工具只需要认识 Monoize。

## 能做什么

### 什么客户端都能用什么模型

在 Claude Code 里用 GPT，在 Codex 里用 Claude，都可以。思考过程、加密推理、并行工具调用、带图片的工具结果和流式输出，转换之后都还在。联网搜索、Codex 的上下文压缩和补丁工具也照常能用。

所有文本协议都先转成同一种中间格式再输出，背后有 11,000 多条[协议测试用例](e2e/protocol)。有的上游喜欢自成一派，比如把图片塞进 Markdown，或者把思考写在 `<think>` 标签里，这些[都有开关能调](https://monoize.dev/zh/docs/quirks)。还不够的话，可以[用 JavaScript 自己写变换](https://monoize.dev/zh/docs/custom-transforms)。

### 每个请求去了哪，一眼看清

日志实时刷新，写着这个请求依次试了哪些上游、首字等了多久、用了多少词元、花了多少钱。可以按用户、模型、渠道或某一次对话来搜。回答还是不对劲，就打开抓包，对比客户端发了什么、上游收到了什么。

### 上游挂了，活不用停

给上游排好优先级和权重。哪个渠道出故障，Monoize 会先把它摘掉，在后台试探，恢复了再放回来。同一段对话会尽量留在同一个渠道，提示词缓存不会白费。

### 网络慢，就少传一点

Codex 每调用一次工具，都要把整段对话重发一遍。走 [Responses WebSocket](https://monoize.dev/zh/docs/websocket) 时，Monoize 只把新增的部分发给上游。也可以[把两台 Monoize 连起来](https://monoize.dev/zh/docs/linking-gateways)，一台离你近，一台离上游近，中间的流量会压缩，短暂断线后回答能接着往下出。

### 新渠道先在 Playground 里试

选一个分组、一把密钥，或者直接指定某个渠道，然后聊天或画图。还没启用的渠道也能试。每条回答都标着用时和花费，画出来的图可以在同一段对话里接着改。

### 分给别人用，或者开个站

- **分组**：谁能用哪些上游、按多少倍率计费、自动路由可以用哪些分组，都由你定。
- **计费**：模型价格跟着 [models.dev](https://models.dev) 自动更新，也能从 `new-api` 导入。用户可以用余额，也可以买套餐，收款支持 Stripe、支付宝和易支付。
- **账号**：注册可以开放、仅限邀请或关闭。兑换码、邮箱验证、找回密码、通行密钥和两步验证都是现成的。
- **自动化**：拿一个[访问令牌](https://monoize.dev/zh/docs/automation)，就能用脚本管用户、余额、渠道和兑换码。

## 选哪个版本

| | 适合 | 怎么配置 |
| --- | --- | --- |
| **标准版** | 团队、站长，或者想要网页后台、日志和计费的人 | 在浏览器里改。默认用 SQLite，也可以换 PostgreSQL，不需要 Redis |
| **[桌面版](https://monoize.dev/zh/docs/desktop)** | 在自己的 Windows、macOS 或 Linux 电脑上用编程工具 | 在应用里改，还会帮你把工具接好 |
| **[Lite](https://monoize.dev/zh/docs/lite)** | 一个人用，或者机器很小 | 一个 TOML 文件，没有数据库 |

## 快速开始

下面启动的是标准版，任选一种：

```bash
# 有 Bun 或 Node
bunx monoize serve
npx monoize serve

# 有 Docker
docker run -d --name monoize -p 8080:8080 -v monoize-data:/app/data ghcr.io/ikaleio/monoize:latest

# Linux 或 macOS 上单独安装
curl -fsSL https://monoize.dev/install.sh | sh -s -- monoize
monoize serve
```

1. 打开 `http://localhost:8080` 注册。第一个账号是超级管理员，余额无限。
2. 在「Provider」里添加上游，填好 Key，勾选要用的模型。
3. 在「API 密钥」里创建一把密钥。
4. [把地址和密钥填进客户端](https://monoize.dev/zh/docs/clients)。

在可信局域网里，如果能直连服务器的 8080 端口，打开它的私有 IPv4 地址（如 `http://192.168.1.10:8080`）就能用密码登录，无需额外配置 Cookie。HTTP 会明文传输密码、会话 Cookie 和 API 密钥。通过反向代理、共享网络或公网访问时请用 HTTPS。

每一步的细节见[跑通第一个请求](https://monoize.dev/zh/docs/first-request)。Windows 安装、HTTPS 和开机自启见[正式部署](https://monoize.dev/zh/docs/deploy)。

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
      # 要用 PostgreSQL，取消下一行的注释，替换掉上面那行：
      # MONOIZE_DATABASE_DSN: postgres://user:password@postgres:5432/monoize
    restart: unless-stopped

volumes:
  monoize-data:
```

容器以 `999:999` 运行。如果不用数据卷，而是挂载已有的目录，先把目录的属主改成它。

</details>

<details>
<summary>从源码构建</summary>

需要 stable Rust 和 [Bun](https://bun.sh/)，前端会一起编译进去。

```bash
cargo build --release
./target/release/monoize serve
```

</details>

启动时常用的环境变量只有两个，其他设置都在「系统设置」里。

| 变量 | 默认值 | |
| --- | --- | --- |
| `MONOIZE_LISTEN` | `0.0.0.0:8080` | 监听的地址和端口 |
| `MONOIZE_DATABASE_DSN` | `sqlite://./data/monoize.db` | SQLite 或 PostgreSQL，也可以写成 `DATABASE_URL` |

## 支持的协议

| | 客户端可以用 | 上游可以是 |
| --- | --- | --- |
| **聊天** | Responses（HTTP 和 WebSocket）、Chat Completions、Anthropic Messages、Gemini | 同左，并适配 Codex、OpenAI、DeepSeek、OpenRouter 和 Vercel 各自的写法 |
| **画图** | OpenAI Images，或者任意聊天协议 | OpenAI Images、OpenRouter Images、Replicate，以及会画图的聊天模型 |
| **向量** | OpenAI、Gemini | OpenAI、OpenRouter、Gemini |
| **决策** | System One、OpenAI、OpenRouter、Gemini | 同左 |
| **两台互联** | [URP](https://monoize.dev/zh/docs/urp) | URP |

完整路径见[接口列表](https://monoize.dev/zh/docs/endpoints)。

## 遇到问题

- 用不了：先查[常见报错](https://monoize.dev/zh/docs/errors)，再[提 issue](https://github.com/Ikaleio/monoize/issues/new/choose)，中文英文都行。
- 发现安全漏洞：[私下报告](SECURITY.md)。

## 许可证

[MIT](LICENSE)
