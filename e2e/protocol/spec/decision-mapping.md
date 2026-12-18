# Decision translation details

Apply these specific rules before the general [translation policy](decision-bridges.md) and [confidence notes](decision-confidence.md).
Preserve native confidence exactly. A translation into a surface with a specified formula must obey that formula.
Use the [Jev formulas][j] for TypeSafe and [Google's binary and choice formulas][g] for Google.
Use the reported confidence for Google Decision 2 scores when the source supplies it. This is a suite policy.
Do not claim to reproduce Google's unpublished calculation.
Preserve optional source confidence on the Router surface.

Reject an extra unbound answer, missing required distribution or unexpected type in a translated response.
Allocate ref-1, ref-2 and later asset references in order. Skip a reference if it occurs inside a user-supplied value.
The [image guide][i] defines substring replacement. The deterministic naming scheme belongs to these tests.
Preserve JSON evidence at a structured destination. Compare serialized JSON by value only when the gateway must create the string.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| dec.cross.details | json | [Router][r] · [Luna][l] | Check mixed refusal, cached and output usage and sparse distributions in both answer representations. |
| dec.cross.naming | json | [Jev][i] · [Gemini][g] | Preserve function-call evidence and avoid accidental image reference substitution in other questions. |

[j]: https://docs.typesafe.ai/confidence#how-confidence-is-calculated
[g]: https://aistudio.google.com/docs/decisions-api
[i]: https://docs.typesafe.ai/images
[l]: https://developers.openai.com/api/reference/resources/decisions/methods/create
[r]: https://openrouter.ai/docs/guides/features/decisions-schema
