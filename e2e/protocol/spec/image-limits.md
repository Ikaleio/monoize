# Scope of image constraints

The [Images guide][guide] gives the preview range of 20 to 2,000 ms per frame.
The [generation reference][gen] and [edit reference][edit] only set a minimum of 20 ms. They cap the encoded delay at 655,350 ms.
Use distinct provider profiles. Never change the submitted delay in either profile.
The edit reference makes svg.reasoning nullable. Only the generate reference also makes its effort nullable.
[GPT-6.3 Astra][astra] accepts low, medium, high, xhigh and max.

The [Codex tool][cx] selects at most five images. The [public API][edit] separately allows up to sixteen.
The client [metadata decoder][metadata] can discard malformed or oversized metadata after receiving it.
A proxy must deliver the original wire values, including those that an older client might ignore.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| img.delay | json | [Generate][gen] · [Guide][guide] | Cover the preview range and the independent encoder cap on official generation and edit profiles. |
| img.codex.metadata | json | [Codex][metadata] · [Endpoint][endpoint] | Retain independent generation IDs, metadata alternatives, depth and byte limits and unknown quality values. |

[guide]: https://developers.openai.com/api/docs/guides/image-generation#generate-animated-gif-output
[gen]: https://developers.openai.com/api/reference/resources/images/methods/generate
[edit]: https://developers.openai.com/api/reference/resources/images/methods/edit
[astra]: https://developers.openai.com/api/docs/guides/reasoning#reasoning-effort
[cx]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/ext/image-generation/src/tool.rs#L71-L72
[metadata]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/images.rs#L96-L139
[endpoint]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/images.rs#L194-L350
