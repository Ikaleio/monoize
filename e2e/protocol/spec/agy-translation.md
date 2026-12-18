# Antigravity and public Gemini boundaries

Use the [client descriptors](clients.md) with the [public REST schema][rest].
Only the declared common fields have equivalent public shapes. The aliases and tier mapping are fixture choices.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| agy.separation | json+sse | [Private request](clients.md) · [Public usage][rest] | Preserve priority intent, report the actual service tier after downgrade, and remove internal timing, model route and billing metadata. |
| agy.argumentId | sse | [FunctionCall](clients.md) | Separate partial arguments by call ID and JSON path, including two calls that write the same field. |
| agy.argumentReplay | json+sse | [FunctionResponse](clients.md) | Preserve complete argument objects and signed prior calls in a new request. Distinguish raw thought, public output and model signatures. |

[rest]: https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
