# Image transport profiles

Use the [model and provider discovery endpoints][models] separately.
A model lists the union of its endpoints. A parameter can apply only to one of them.
OpenRouter [streaming][stream] can return comments and a final image for current GPT Image upstreams.
The schema defines partial events. A synthetic preview-capable provider exercises their timing without assuming the current GPT Image service emits them.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| img.router.discovery | json | [Models][models] · [Schema][schema] | Compare models with per-provider modality, streaming, endpoint, pricing, passthrough and parameter support. Preserve the distinction between references and edits. |
| img.router.fallback | json | [Streaming][stream] | Preserve the upstream JSON fallback on an unsupported stream request. Report it as non-streaming. |
| img.router.limits | json+sse | [Billing][billing] | Separate in-flight limits, unavailable credits and per-key caps. Preserve error metadata and Retry-After. |
| img.edit.boundaries | json+sse | [Guide][guide] · [Edit][edit] · [SDK][sdk] | Cover 16,777,216 pixels for markup, the separate mask limits, data URL length and incompatible formats. |

[models]: https://openrouter.ai/docs/guides/overview/multimodal/image-generation#via-the-image-models-api
[schema]: https://openrouter.ai/openapi.json
[stream]: https://openrouter.ai/docs/guides/overview/multimodal/image-generation#streaming-image-generation
[billing]: https://openrouter.ai/docs/guides/overview/multimodal/image-generation#handling-402-and-403-billing-errors
[guide]: https://developers.openai.com/api/docs/guides/image-generation#guide-an-edit-with-markup
[edit]: https://developers.openai.com/api/reference/resources/images/methods/edit
[sdk]: https://github.com/openai/openai-node/blob/v7.77.0/src/resources/images.ts#L750-L756
