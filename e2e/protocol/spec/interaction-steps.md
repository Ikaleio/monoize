# Interactions on HTTP

The stable [v1][v1] and [v1beta][ix] methods use snake_case and typed steps.
Use the [streaming guide][stream] for generated deltas. Use the [resource guide][concept] for the difference between create and get.
These obligations cover model inference. They exclude provisioning of independent agent environments and agents.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| gem.interaction.content | json+sse | [Content][content] | Cover text annotations, raw and referenced media, page and workbook options, clipping, image metadata, audio transcription and speech format. |
| gem.interaction.hosted | json+sse | [Step][step] · [Events][delta] | Preserve separate search, maps, URL, code, file, media processing, MCP and deferred tool discovery steps. Bind calls and results. |
| gem.interaction.state | json | [Get][get] · [Cancel][cancel] · [Delete][del] | Retrieve stored history, cancel an active background interaction and delete an interaction. Keep independent handles. |
| gem.interaction.continue | json+sse | [Interaction][ix] | Treat requires_continuation separately from requires_action. Put continuation_token on the next request. |
| gem.interaction.errors | sse | [Events][delta] | Handle a stream error before or after content. Preserve unknown event and delta variants without treating them as progress. |

[v1]: https://aistudio.google.com/api-reference/interactions-api/create-interaction?api-version=v1
[ix]: https://aistudio.google.com/api-reference/interactions-api/create-interaction
[stream]: https://aistudio.google.com/docs/streaming
[concept]: https://aistudio.google.com/docs/interactions-overview
[content]: https://aistudio.google.com/api-reference/interactions-api/create-interaction#Resource:Content
[step]: https://aistudio.google.com/api-reference/interactions-api/create-interaction#Resource:Step
[delta]: https://aistudio.google.com/api-reference/interactions-api/create-interaction#Resource:InteractionSseEvent
[get]: https://aistudio.google.com/api-reference/interactions-api/get-interaction-by-id
[cancel]: https://aistudio.google.com/api-reference/interactions-api/cancel-interaction-by-id
[del]: https://aistudio.google.com/api-reference/interactions-api/delete-interaction
