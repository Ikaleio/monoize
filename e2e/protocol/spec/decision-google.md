# Google Decision media and calibration

The [Decision guide][guide] narrows the shared [reference][reference] in several places.
Use separate provider responses for documented model limits and broader schema shapes.
An accepting synthetic origin for a reference-only shape does not establish service availability.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| dec.gemini.annotations | json | [Reference][reference] | Retain text file, place, speech, URL and word annotations. Preserve image metadata and citations. |
| dec.gemini.formats | json | [Guide][guide] · [Reference][reference] | Cover named MIME families, static, auto and agentic video processing, page and spreadsheet options. Distinguish the PDF-only guide from shared schema document formats. |
| dec.gemini.usage | json | [Reference][reference] | Keep missing usage distinct from optional zero counters. Preserve the input breakdown and zero generated tokens. |
| dec.gemini.restrictions | json | [Guide][guide] | Keep HTTP safety codes distinct from empty answers. Reject unsupported history, tools, thought, caching, traffic tiers, empty input and excess nesting. |

[guide]: https://aistudio.google.com/docs/decisions-api
[reference]: https://aistudio.google.com/api-reference/decisions/create-decision
