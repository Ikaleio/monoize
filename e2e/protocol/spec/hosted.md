# Hosted Chat extensions

Checked on 2026-12-18 against the providers' method tables and separate feature guides.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| chat.router.audio | sse | [Audio][a] | Request audio output on the streaming interface. Retain Base64 deltas, transcripts, token counts and expiry. |
| chat.router.catalog | json+sse | [Router][r] | Preserve hosted tool types and plugin configurations. Distinguish account policy, server-side stop conditions, grammar and Python formats. |
| chat.router.update | json+sse | [GPT-6][g] | Preserve system and developer configuration updates. Reject unsupported roles, adjacent updates and incompatible Pro settings. |
| chat.router.debug | sse | [Debugging][d] | Preserve the leading diagnostic chunk. Do not treat an echo as an output. |
| chat.vercel.affinity | json+sse | [Affinity][v] | Keep the session settings and the native HTTP metadata. Preserve the actual provider and attempts on fallback. |
| chat.kimi.cache | json+sse | [Cache][k] | Honor separate 5m and 1h cache-write response headers without double counting the JSON total. |
| chat.kimi.required | json+sse | [Models][km] | Accept required tools on K3 and preserve the rejection on K2.6 and K2.7 Code. |
| chat.glm.errors | json+sse | [Errors][z] | Preserve business-code strings inside nested errors. Keep invalid values separate from conflicts. |

[a]: https://openrouter.ai/docs/guides/overview/multimodal/audio
[r]: https://openrouter.ai/openapi.json
[g]: https://openrouter.ai/docs/cookbook/evaluate-and-optimize/model-migrations/gpt-6
[d]: https://openrouter.ai/docs/api_reference/debugging
[v]: https://vercel.com/docs/ai-gateway/models-and-providers/session-affinity
[k]: https://platform.kimi.ai/docs/guide/context-caching
[km]: https://platform.kimi.ai/docs/api/models-overview
[z]: https://docs.z.ai/api-reference/api-code
