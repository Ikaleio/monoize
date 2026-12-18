# Additional model and implementation profiles

The [Ollama service][limit] checks a 10-level rubric ceiling before the model encoder.
The [Clef encoder][clef] supports a fallback for omitted instructions.
The [cloud proxy][proxy] can return a base ID for a cloud-suffixed request.
In the concentration table, four decimals refer to a published example. The [decoder][decoder] also emits unrounded values.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| dec.clef.implementation | json | [Ollama request][api] · [Decoder][decoder] · [Proxy][proxy] | Keep runner, cache count, full probability precision, returned base model, ordered maps and rejection of video. |
| dec.jev.context | json | [Models][models] · [Box][box] | Separate per-question and aggregate context rules. Preserve low-confidence boxes even for absent targets. |
| dec.jev.catalog | json | [TypeSafe][schema] | Preserve the hosted model list, description and release date. |
| dec.gemini.sizes | json | [Google][google] | Keep 100 MB aggregate inline data, 50 MB inline PDFs and 15 MB external HTTPS limits separate. |
| dec.vercel.variants | json | [Migration][migration] · [Google profile][vg] · [SDK][sdk] | Separate the migration table's box shape from current model limits. Check Google image inputs and per-attempt cost details. |

[limit]: https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/decision/systemone.go#L35-L54
[api]: https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/api/types.go#L744-L778
[clef]: https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/decision/clef.go#L76-L88
[decoder]: https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/decision/systemone.go#L340-L417
[proxy]: https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/server/cloud_proxy.go#L106-L135
[models]: https://docs.typesafe.ai/models
[box]: https://docs.typesafe.ai/primitives/box
[schema]: https://api.typesafe.ai/openapi.json
[google]: https://aistudio.google.com/docs/decisions-api
[migration]: https://vercel.com/docs/ai-gateway/modalities/decision
[vg]: https://vercel.com/i/what-is-gemini-decision-2
[sdk]: https://github.com/vercel/ai/blob/824f1f5723836014d0774dc78e60d89ec3521067/packages/gateway/src/gateway-provider.test-d.ts#L40-L68
