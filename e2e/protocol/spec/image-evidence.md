# Image conversion details

The [Router guide][r] reports both intermediate previews and deployments with only comments before the final image.
The [Images interface][i] uses different labels for edit previews.
The [server tool guide][s] defines counters across three interfaces.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| img.cross.controls | json+sse | [Images][i] · [Router][r] | Preserve count, transparency, format, compression, native size, markup and response shape. Never derive the edit input-token split from a total alone. |
| img.cross.errors | sse | [Router][r] · [Images][i] | Cover an error after visible previews and a terminal-only profile with heartbeats. Require a second independent image or a distinct final image for timing. |
| img.router.usage | json+sse | [Server tools][s] | Keep requested and executed counters independent. Preserve null on the Messages surface when no tool ran. |

[r]: https://openrouter.ai/docs/guides/overview/multimodal/image-generation
[i]: https://developers.openai.com/api/reference/resources/images/methods/generate
[s]: https://openrouter.ai/docs/guides/features/server-tools/overview
