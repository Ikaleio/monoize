# Vercel decision routing

Use the [fallback policy][f] and [TypeSafe response contract][ts].
The service executes both stages behind one incoming request. Exercise only the provider-visible result and request controls.
Do not invent a second client request or require access to the service's private routing process.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| dec.vercel.conditions | json | [Rules][f] | Keep the first conditional entry, trailing failure fallback strings, inclusive bands, confidence, any, all and atLeast. Reject invalid thresholds, model order, question references, nesting and counts. |
| dec.vercel.attempts | json | [Metadata][f] · [TypeSafe][ts] | Preserve both attempts, final model, summed usage, refusal, unavailable confidence and probability triggers. Keep encoded and truncated header lists, aliases, and the absence of conditional headers on ordinary fallback. |
| dec.vercel.inputs | json | [Decisions][d] | Constrain input to user messages and 128 inline images. Keep refusal positions, nonempty JSON arrays, model restrictions, safety identifiers and error parameter objects. |

[f]: https://vercel.com/docs/ai-gateway/models-and-providers/decision-fallbacks
[ts]: https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
[d]: https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-decisions
