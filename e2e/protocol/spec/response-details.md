# Transport-specific Responses details

Checked on 2026-12-18. The following requirements refine the [Responses inventory](responses.md).

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| resp.cache.prepare | sse+ws | [Create][create] · [WebSocket events][ws] | Keep prompt_cache_options.prewarm on a streamed request with no output. It overrides generate on a socket. Follow with real output on the same transport. |
| resp.cache.depth | json+sse+ws | [Cache][cache] · [Create][create] | Retain every marker, including more than four markers and markers earlier than the model lookup horizon. Do not predict which cache entries the server will write. |
| resp.logprobs.events | sse+ws | [Output][create] · [Events][sse] | Preserve token probabilities on events and token bytes in the complete item. The shapes can differ. Keep zero, empty lists and absent optional fields. |
| resp.compression.replay | json+sse+ws | [Compression][cache] | Take the resolved compression setting from a socket response into an HTTP or socket replay. Preserve both images and their order. |

The cache guide describes the first two and latest 50 explicit breakpoints.
The reference describes the latest 80. Both references limit writes to four.
The proxy has no basis for deleting markers. Test preservation through and beyond both documented lookup horizons.
A prewarm response has no content. Use a separate generating turn as evidence of incremental delivery.

[create]: https://developers.openai.com/api/reference/resources/responses/methods/create
[ws]: https://developers.openai.com/api/reference/resources/responses/websocket-events
[sse]: https://developers.openai.com/api/reference/resources/responses/streaming-events
[cache]: https://developers.openai.com/api/docs/guides/prompt-caching
