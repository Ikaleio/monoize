# Upgrading from 1.x to 2.0

[简体中文](upgrade-2.0.zh-CN.md)

Back up the database first. Monoize migrates it on the first start of 2.0. If none of the sections below applies to you, there is nothing else to do.

## Before you upgrade

### Rewrite custom JavaScript transforms

2.0 does not run scripts in the old form `function transform(ctx)`, and it does not convert them. A request that reaches such a script fails with `transform_apply_failed`. Disable your scripts before the upgrade, then save the new version of each one and enable it again. A disabled script is skipped.

The new form is one call with a hook for each job:

```js
// 1.x
function transform(ctx) {
  if (ctx.kind === "request") {
    ctx.data.temperature = 0.5;
    delete ctx.data.top_p;
  }
  if (ctx.kind === "stream" && ctx.data.event === "node_delta") {
    // change the text of a delta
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
| `ctx.data.<control>` in a request | `req.get()`, `req.set()` and `req.remove()` with a path such as `reasoning.effort` |
| An unknown field in `ctx.data` | Read or remove it with `native.<name>`, add one with `extra.<name>` |
| `ctx.data.input` | `req.nodes` and `req.insert()` |
| `ctx.data.tools` | `req.tools`, `req.addTool()`, `req.removeTool()` and `req.renameTool()` |
| Text in a response or a `node_delta` | `text(chunk, node)`, or `replace` for fixed words |
| Dropping parts of a response | Return `DROP` from `node(node)` |
| Work that needs a complete part | Return `HOLD` from `node(node)`, then change it in `whole(node)` |
| `Monoize.isLargeText()` and `Monoize.readText()` | `node.text` up to 4 MiB, `node.size` and `node.read()` for larger texts |
| `ctx.upstream_provider_type` | `ctx.upstream` |
| The constant `configSchema` | The member `configSchema` of `transform({ ... })` |
| The key `phase` in the frontmatter | Remove it. The hooks decide. |

Response hooks work the same for streams and for complete responses. Usage and the stop reason are no longer available to scripts.

For the full reference, open **Custom Transforms** and choose **Copy Authoring Skill**. A coding agent can convert your script with it.

### Check clients that send these requests

Each of these used to lose something without a word. Monoize now tries another channel that can serve the request, and returns HTTP 400 if there is none.

| Request | Error code |
| --- | --- |
| `n` or `candidateCount` above 1, when only channels of another protocol are available | `unsupported_candidates` |
| Image or audio output from a channel that has none, such as Anthropic Messages | `unsupported_output_modality` |
| Several images in one request to an upstream that makes one | `unsupported_image_count` |

A Responses request with `conversation` always gets HTTP 400 with `unsupported_conversation`. Use `previous_response_id`, or send the whole history in `input`.

## After you upgrade

### Field whitelists became forwarding exceptions

Unknown fields now reach an upstream of the same protocol by default. Two kinds stay behind: fields that belong to another vendor, and fields that let another model answer. Each provider has lists of **Allowed fields** and **Blocked fields** for exceptions, which replace `extra_fields_whitelist` and `strip_cross_protocol_nested_extra`.

The upgrade carries your whitelists over, including the global ones. Look for warnings from `forwarding_from_whitelist` in the log of the first start. They name each entry that has no counterpart:

- The wildcards `*` and `!*`.
- `!field` for a field that Monoize knows, such as `!service_tier`. Add the transform **Field: remove** to the provider instead.
- An entry that channels of different types in one provider disagree about.

When a request changes its protocol, only the fields that Monoize knows go along. No setting changes that.

### Fallback models are off by default

`fallbacks` in Anthropic Messages and `models` in OpenRouter let another model answer. Monoize now removes them unless you turn on **Fallback models** for the provider. A whitelist that named one of them turns it on during the upgrade. `models` only goes to channels with the OpenRouter, Vercel or generic dialect.

### Prices have an official and a custom value

All prices now have one format, and the charges for existing prices stay the same. The sync updates only the official price. It no longer touches a custom one.

- A model with a manual price or a locked field becomes custom as a whole. In 1.x, the sync still updated its unlocked fields. Choose **Restore official price** in the editor to follow the source again.
- A price that was incomplete is not carried over. The log names it, and the model shows up under **Unpriced models**.

### Scripts that call the dashboard API

- `GET /api/dashboard/model-prices` returns an `official` and a `custom` price sheet for each model. `PUT` takes `custom` and `enabled`, and `"custom": null` restores the official price. The fields `billing_mode`, `billing_expr`, `locked_fields` and `*_usd_per_1m` are gone.
- Providers have `forwarding` in place of `extra_fields_whitelist` and `strip_cross_protocol_nested_extra`. The settings with the same names are gone, and so is `monoize_billing_sensitive_fields`.

## Going back to 1.24

The upgrade keeps the old tables and columns, so the 1.24 binary starts on an upgraded database. It does not see prices and forwarding policies that you changed in 2.0, and it cannot run scripts in the new form. To go back completely, restore the backup.
