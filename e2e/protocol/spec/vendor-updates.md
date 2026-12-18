# Vendor references with additional model constraints

Checked on 2026-12-18. Keep these rules separate from the common protocol.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| chat.kimi.dynamic | json+sse | [Kimi schema][k] | Preserve a K3 dynamic tool message with only role and tools. It must have system role. An explicit content field is invalid. |
| chat.vercel.search | json+sse | [Server tools][v] | Exercise the six documented search types, both fetch types and Tako Contents. Preserve static config, server completion, count metadata and the free Parallel exception. Reject name collisions and forced client function selection. |
| chat.xai.policy | json+sse | [Guidelines][x] | Send each documented decline policy independently of the tool set. Reject incompatible model or stop settings. |
| chat.xai.total | json+sse | [Chat reference][a] | Preserve provider totals even if visible completion tokens exclude reasoning as in the official example. Keep integer USD ticks and server usage fields. |
| ds.generation | json+sse | [Web tools][ds] | Exercise HTTP 200 generation failures with usage under each API. End Chat without a success marker, end Messages on error and end Responses on failed. |
| ds.effort | json+sse | [Messages][dm] | Preserve aliases including ultra, standard tier, thinking token details and named-tool constraints. Distinguish the compatibility guide's rule for any from the method reference. |

[k]: https://platform.kimi.ai/docs/api/chat
[v]: https://vercel.com/docs/ai-gateway/models-and-providers/web-search#using-ai-gateway-search-tools-with-chat-completions
[x]: https://docs.grok.com/developers/advanced-api-usage/custom-moderation-controls
[a]: https://docs.grok.com/developers/rest-api-reference/inference/chat-completions
[ds]: https://api-docs.deepseek.com/guides/web_tools/#generation-failures
[dm]: https://api-docs.deepseek.com/api/create-message/
