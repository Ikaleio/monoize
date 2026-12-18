# Source review additions

These requirements extend the initial inventory. They are keyed separately to retain the original baseline.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| cc.thread.v2 | json+sse | [Claude Code 2.1.352][cc] | Keep the December thread ID in the continuation path. Move previous_message_id to the top level and omit the public thread wrapper. Preserve returned thread metadata. |
| img.grok.tool | json+sse | [Grok][grok] | Preserve image tool action, generated or edited IDs and prompt. Check progress-only notifications and the final item without treating progress as a preview. |
| img.vercel.fallback | json | [Vercel][vercel] | Keep a provider's documented final JSON edit response distinct from streaming previews, even if the client requested streaming. |
| img.router.layers | json | [Router][router] | Preserve layer_decomposition, its maximum image count, ordered layer metadata, bounds and optional transparency. Cover job polling at GET /images/jobs/{jobId}. |
| gem.interaction.resume | sse | [Interactions][google] | Resume using last_event_id. Preserve requires_continuation and completed metadata without synthesizing a steps array in the terminal event. |

Claude Code version 2.1.352 for Linux x64 contains the private continuation branch.
The request builders in functions 43327–43328 use the thread lookup before serializing a continuation.
Function 141895 maps the beta to `message-threads-2026-12-01`. Function 43329 reads the returned thread.
Keep this separate from the August public beta in [Messages](messages.md).
The [earlier evidence](clients.md) identifies how the URL was discovered.

[cc]: https://registry.npmjs.org/@anthropic-ai/claude-code-linux-x64/2.1.352
[grok]: https://docs.grok.com/developers/tools/image-generation
[vercel]: https://vercel.com/docs/ai-gateway/modalities/image-generation/openai
[router]: https://openrouter.ai/openapi.json
[google]: https://aistudio.google.com/api-reference/interactions-api/get-interaction-by-id
