# Gemini inference jobs

The [Discovery record][beta] defines each method and the Operation envelope.
The [batch guide][batch] shows REST output fields. The [counting reference][count] describes two conflicting rules.
Preserve a strict invalid-argument result and a compatibility response that ignores contents when a complete request exists.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| gem.jobs | json | [Discovery][beta] · [Batch guide][batch] | List and page operations. Update a content batch with PATCH and updateMask. Preserve the difference between cancellation, expiration, failure and deletion. |
| emb.jobs | json | [Discovery][beta] · [Batch guide][batch] | Update an embedding batch. Keep its distinct resource type and output. |

[beta]: https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
[batch]: https://aistudio.google.com/docs/batch-api
[count]: https://aistudio.google.com/api-reference/tokens/count-tokens
