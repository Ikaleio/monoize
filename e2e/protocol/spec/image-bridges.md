# Hosted image generation and translation

[OpenRouter][router] supports its own server tool on three APIs. The [schema][schema] defines the tool and the response item.
Use the exact OpenRouter item on Responses. Preserve Chat and Messages carrier fields separately.
When a model returns only text, the tool declaration must survive, even without a call.

The user requires maximal semantic agreement. A vendor does not define the other side of a translation.
The following examples define deterministic interoperability profiles for the compatible subsets.
Select the same provider model on each side unless the transcript declares an alias.
Use separate negative controls when the provider cannot represent a requested capability.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| img.router.tool | json+sse | [Tool][router] · [Guide][rt] · [Schema][schema] | Preserve openrouter:image_generation on Chat, Messages and Responses. Keep defaults, explicit settings, item status, result, imageB64, imageUrl, prompt, revisedPrompt and tool errors. Test a disabled tool. |
| img.cross.raster | json+sse | [OpenAI][oai] · [OpenRouter][or] | Translate direct generation and editing requests in both directions. Preserve intent, bytes, MIME, count, size, quality and separate preview and completion framing. |
| img.cross.mixed | json+sse+array | [Content][gg] · [Chat][chat] | Translate ordered embedded images and text in both directions. Use two different image deltas for direct evidence on both streaming methods. |
| img.cross.hosted | json+sse+ws | [Tool][tool] · [Images][oai] | Translate a forced single image tool in both directions. Preserve preview bytes, call identity and action, and keep the outer response lifecycle distinct. |
| img.cross.mask | json | [Google hard mask][mask] · [Images mask][edit] | Convert polarity between zero alpha and white for the same region. Verify each pixel in the converted PNG and preserve source bytes. |
| img.cross.poll | json | [Predictions][rep] · [Grok][xai] | Retrieve asynchronous URL results. Use network calls only to local fixtures. Distinguish missing files, failed predictions and ordered arrays. |

The timing test for a Responses image tool uses a partial image or real text before a withheld result.
A progress event and a complete isolated raster never establish timing.
Unordered provider metadata, model-specific reasoning, external identifiers and hosted files require separate handling.
Do not put a tool signature from a private trust domain on an unsigned destination.

[router]: https://openrouter.ai/tool/image-generation/
[rt]: https://openrouter.ai/docs/guides/features/server-tools/image-generation
[schema]: https://openrouter.ai/openapi.json
[oai]: https://developers.openai.com/api/reference/resources/images/methods/generate
[or]: https://openrouter.ai/docs/guides/overview/multimodal/image-generation
[gg]: https://aistudio.google.com/docs/image-generation?generate-content=true
[chat]: https://vercel.com/docs/ai-gateway/modalities/image-generation/openai
[tool]: https://developers.openai.com/api/docs/guides/tools-image-generation
[mask]: https://aistudio.google.com/docs/image-generation?generate-content=true#hard-mask-editing
[edit]: https://developers.openai.com/api/docs/guides/image-generation#mask-requirements
[rep]: https://replicate.com/docs/topics/predictions/create-a-prediction
[xai]: https://docs.grok.com/developers/rest-api-reference/inference/images
