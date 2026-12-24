# 从 1.x 升级到 2.0

[English](upgrade-2.0.md)

先备份数据库。2.0 第一次启动时会自动迁移。下面几节都与你无关的话，就没有别的事要做了。

## 升级之前

### 改写自定义 JavaScript 变换

2.0 不再运行旧写法 `function transform(ctx)`，也不会自动转换。请求碰到这样的脚本会报错 `transform_apply_failed`。请在升级前停用脚本，升级后保存新版本，再逐个启用。停用的脚本会被跳过。

新写法只调用一次 `transform()`，每件事对应一个钩子：

```js
// 1.x
function transform(ctx) {
  if (ctx.kind === "request") {
    ctx.data.temperature = 0.5;
    delete ctx.data.top_p;
  }
  if (ctx.kind === "stream" && ctx.data.event === "node_delta") {
    // 修改增量里的文字
  }
}

// 2.0
transform({
  request(req) {
    req.set("temperature", 0.5);
    req.remove("top_p");
  },
  text(chunk, node) {
    if (node.type === "text") return chunk.replaceAll("foo", "bar");
  }
});
```

| 1.x | 2.0 |
| --- | --- |
| 请求里的 `ctx.data.<参数>` | `req.get()`、`req.set()`、`req.remove()`，路径形如 `reasoning.effort` |
| `ctx.data` 里的未知字段 | 用 `native.<名称>` 读取或删除，用 `extra.<名称>` 添加 |
| `ctx.data.input` | `req.nodes` 和 `req.insert()` |
| `ctx.data.tools` | `req.tools`、`req.addTool()`、`req.removeTool()`、`req.renameTool()` |
| 响应或 `node_delta` 里的文字 | `text(chunk, node)`；只替换固定词语时用 `replace` |
| 丢弃响应的某个部分 | 在 `node(node)` 里返回 `DROP` |
| 需要拿到完整内容再处理 | 在 `node(node)` 里返回 `HOLD`，然后在 `whole(node)` 里修改 |
| `Monoize.isLargeText()`、`Monoize.readText()` | 4 MiB 以内直接用 `node.text`，更大的用 `node.size` 和 `node.read()` |
| `ctx.upstream_provider_type` | `ctx.upstream` |
| 全局常量 `configSchema` | `transform({ ... })` 的成员 `configSchema` |
| 文件头里的 `phase` | 删掉，由钩子决定 |

响应钩子对流式和非流式回答的行为相同。脚本不再能读取用量和停止原因。

完整手册在后台的「自定义变换」页面，点「复制编写技能」即可复制。把它和旧脚本一起交给编程助手，就能完成改写。

### 检查会发这些请求的客户端

这些请求以前会悄悄丢掉一部分内容。现在 Monoize 会先换到能处理的渠道，一个都没有时返回 HTTP 400。

| 请求 | 错误码 |
| --- | --- |
| `n` 或 `candidateCount` 大于 1，而可用渠道都是其他协议 | `unsupported_candidates` |
| 向不能输出图片或音频的渠道要图片或音频，例如 Anthropic Messages | `unsupported_output_modality` |
| 一次要多张图，而上游一次只画一张 | `unsupported_image_count` |

Responses 请求只要带 `conversation`，就会返回 HTTP 400，错误码为 `unsupported_conversation`。请改用 `previous_response_id`，或在 `input` 里带上完整历史。

## 升级之后

### 字段白名单变成了转发例外

同协议的上游现在默认会收到未知字段。只有两类不转发：其他厂商定义的字段，以及允许其他模型作答的字段。每个 Provider 用「放行字段」和「拦截字段」设置例外，取代原来的 `extra_fields_whitelist` 和 `strip_cross_protocol_nested_extra`。

升级会自动搬迁白名单，包括全局白名单。请在第一次启动的日志里查找来自 `forwarding_from_whitelist` 的警告，它会列出搬不过去的条目：

- 通配符 `*` 和 `!*`。
- 对 Monoize 认识的字段写的 `!字段`，例如 `!service_tier`。请改为在 Provider 上添加变换「字段：删除」。
- 同一个 Provider 下，不同类型的渠道对同一字段的规定相反。

请求转换到另一种协议时，只会带上 Monoize 认识的字段。这一点没有开关。

### 备用模型默认关闭

Anthropic Messages 的 `fallbacks` 和 OpenRouter 的 `models` 允许其他模型作答。除非在 Provider 上开启「备用模型」，Monoize 现在会移除它们。旧白名单里写了其中之一的，升级时会自动开启。`models` 只发给方言为 OpenRouter、Vercel 或 generic 的渠道。

### 价格分为官方价和自定义价

所有价格现在使用同一种格式，已有价格的收费不变。同步只更新官方价，不再改动自定义价。

- 手动定价或锁定过字段的模型，会整体变成自定义价。1.x 仍会同步其中未锁定的字段。想重新跟随上游，请在编辑框里点「恢复官方价」。
- 不完整的价格不会搬过来。日志会写出模型名，该模型会出现在「未定价模型」里。

### 调用后台接口的脚本

- `GET /api/dashboard/model-prices` 为每个模型返回 `official` 和 `custom` 两份价目。`PUT` 接受 `custom` 和 `enabled`，`"custom": null` 表示恢复官方价。`billing_mode`、`billing_expr`、`locked_fields` 和 `*_usd_per_1m` 字段已移除。
- Provider 用 `forwarding` 取代 `extra_fields_whitelist` 和 `strip_cross_protocol_nested_extra`。同名的系统设置以及 `monoize_billing_sensitive_fields` 已移除。

## 退回 1.24

升级会保留旧的表和列，所以 1.24 的程序可以在升级后的数据库上启动。但它看不到你在 2.0 里改过的价格和转发设置，也不能运行新写法的脚本。要完全退回，请恢复备份。
