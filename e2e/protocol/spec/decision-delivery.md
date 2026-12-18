# System One delivery profiles

Use [Ollama's endpoint reference][ol] and its [Clef model page][clef] for model-specific limits.
The [hosted reference][host] and the [recovery contract][key] define a separate service at the same resource path.
Keep synthetic model IDs for configurations that depend on an account catalog.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| dec.clef.budgets | json | [Ollama][ol] · [Clef][clef] | Check text and body budgets, image count, per-image and aggregate bytes, question counts and options. Keep local errors and direct cloud errors distinct. |
| dec.hosted.identity | json | [Recovery][key] | Compare exact numerical values, equivalent spelling, key order, omitted and null fields, rubric order and image representation. Preserve operation and retry state. |
| dec.hosted.errors | json | [Errors][err] · [Reference][host] | Preserve platform codes, provider errors, tracking and rate headers. Reject duplicate keys after escape decoding. Check size, depth and model rules. |

[ol]: https://docs.ollama.com/api/systemone
[clef]: https://ollama.com/library/clef
[host]: https://docs.system-one.dev/en/docs/api
[key]: https://docs.system-one.dev/en/docs/api/idempotency
[err]: https://docs.system-one.dev/en/docs/api/errors
