# Decision interoperability policy

Use the [Luna contract][l], [Jev contract][j], [Google guide][g], [Router][r], [Ollama][o] and [Vercel migration guide][v].
Only the wire types are vendor contracts. The conversion choices below belong to this suite.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| dec.cross.routing | json | [Router][r] · [Vercel][v] | Translate a shared string, named questions and complete answers between list and keyed APIs. Keep explicit credential and model boundaries. Preserve keyed provider model identity. |
| dec.cross.fields | json | [Router][r] · [Hosted][h] | Map typed fields to value questions and back. Preserve list item types, assets, reference dates, options, nulls, values and spans. |
| dec.cross.media | json | [Ollama][o] · [Luna][l] | Translate ordered shared image evidence without moving scoped images between questions. Preserve native JPEG and PNG bytes. |
| dec.cross.failure | json | [Jev][j] · [Google][g] | Handle refusals, blocked prompts, missing or malformed answers and provider errors explicitly. Reject unrepresentable requests without contacting the origin. |

Use the provider model on all surfaces unless the request declares a separate alias.
Keep a returned model name where the client schema has that field. A Google result has no model field.
Use a plain predicate prompt when it has no criteria. Keep named true and false descriptions in a structured slot when available.
Use the literal question key for a named question when legal. Reserve all explicit names before allocating q0, q1 and successive unused keys.
An untyped keyed choice cannot distinguish true from its printed text. Reject a collision before submitting a renamed label to the model.
Retain provider confidence where the destination has a slot. Derive a missing binary certainty only from an explicit binary probability and the Google rule.
When a scope cannot express refusal or has incomplete required fields, return a visible error.
The mock origin remains responsible for answering. A translation never makes a second decision.

[l]: https://developers.openai.com/api/reference/resources/decisions/methods/create
[j]: https://api.typesafe.ai/openapi.json
[g]: https://aistudio.google.com/docs/decisions-api
[o]: https://docs.ollama.com/api/systemone
[r]: https://openrouter.ai/docs/guides/features/decisions
[v]: https://vercel.com/docs/ai-gateway/modalities/decision
[h]: https://docs.system-one.dev/en/docs/sdk/clairic
