# OpenRouter decision and extraction endpoints

Compare the [judgment schema][schema], [adapter registry][media], [value guide][values] and [OpenAPI][api].
The schema guide lists multi_choice. The downloaded OpenAPI discriminators do not name it.
Use a declared synthetic origin for that variant. Do not infer a live provider from a schema.
Use example model aliases for adapter capabilities without a published per-model slug.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| dec.router.evidence | json | [Schema][schema] | Keep plain and block citations, message-relative paths, incomplete native offsets, independent multi_choice probabilities, empty lists and refusal. |
| dec.router.constraints | json | [Schema][schema] | Check per-model key syntax, 64 levels of nesting, 256-character user and session limits, ordered asset references and provider validation errors. |
| dec.router.profiles | json | [Registry][media] | Exercise endpoint families with distinct media limits, inline and URL rules, nested images, special question requirements and asset support. |
| dec.router.media | json | [Media][media] | Check sound, video and file input at the correct level. Separate Clef Omni, HeyGen, ScaleDown and Gemini constraints. |
| dec.router.values | json | [Extractions][values] | Keep model-specific settings and field support, Unicode code point spans, null span positions, optional state, distribution arrays, steps and typed values. |
| dec.router.alpha | json | [Migration][guide] · [OpenAPI][api] | Preserve alpha decisions and alpha extractions. Keep fields, list items and unprefixed response types on the old extraction surface. |
| dec.router.mixed | json | [Mixed requests][guide] | Check one joined result, refusal, whole-request failure, accepted question types, provider options and rejection of inline media in value questions. |

[api]: https://openrouter.ai/openapi.json
[guide]: https://openrouter.ai/docs/guides/features/decisions
[schema]: https://openrouter.ai/docs/guides/features/decisions-schema
[media]: https://openrouter.ai/docs/guides/community/multimodal-decisions
[values]: https://openrouter.ai/docs/guides/community/extractions
