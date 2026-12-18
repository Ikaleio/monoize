# Responses WebSocket

Sources checked on 2026-12-18. Scope includes both directions of HTTP and WebSocket bridging.
A lane belongs to one downstream connection. A response ID refers to context, independent of the lane name.
The [WebSocket event reference][events] explicitly excludes `stream` and `background` from Standard create events despite listing shared HTTP fields.
The Codex request struct explicitly serializes `stream`.

## Standard

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| ws.standard.default | ws | [Connect][connect] · [Events][events] | Upgrade with Bearer authentication. Send a JSON create event without HTTP flags. Omit the lane on every default-lane event. |
| ws.standard.prepare | ws | [Events][events] | Prepare with `generate:false` and no generated output. Reference its response ID with an empty or incremental input and generate only once. |
| ws.standard.latest | ws | [State][ws] | Continue the latest ID while `store:false`. Send only fresh tool outputs and instructions for that turn. Preserve output order and IDs. |
| ws.standard.fresh | ws | [State][ws] | Reuse the same lane without a parent and with explicit null. Start fresh in both cases. |
| ws.standard.stored | ws | [State][ws] | Allow a stored ancestor after its local cache entry disappears. Preserve a miss if the service cannot hydrate it. |
| ws.standard.reconnect | ws | [Recovery][ws] | Close and reconnect. Discard unpersisted lane caches. On a miss, replay all items once with a null or omitted parent. |
| ws.standard.errors | ws | [Errors][ws] · [Events][events] | Preserve status, error type, code, parameter, details, embedded headers, request-scoped lane and unscoped connection errors. |
| ws.standard.lifetime | ws | [Recovery][ws] | Surface `websocket_connection_limit_reached` at the simulated 60-minute limit. Start a fresh connection with explicit recovery. |
| ws.standard.serverCompact | ws | [Compaction][compact] | Use `context_management` or a trigger and consume progress plus the encrypted item. Continue with the new response ID. |
| ws.standard.httpCompact | ws | [Compaction][ws] | POST the current window to `/responses/compact`. Send the returned window plus new items without treating the compact ID as a response ID. |
| ws.standard.toolImages | ws | [Caching][cache] | Carry resolved `image.context_compression` into an HTTP replay that includes tool images. |
| ws.standard.live | ws | [Events][events] | Deliver a nonempty model delta while a later output fragment is withheld. Include the shared event families in the Responses inventory. |
| ws.vercel | ws | [Vercel][vercel] | Exercise a pinned provider/model on one connection, service tiers, store:false continuation, failed-chain eviction, rejected model switch and documented closes. |
| ws.standard.abort | ws | [Events][events] | Disconnect after submission both before the first event and after visible output. Do not replay an ambiguously accepted create or silently complete the request. |

## Multiplexing and forks

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| ws.mux.interleave | ws | [Lanes][ws] | Overlap two names and the default lane on one connection. Interleave payloads and reverse completion order. Route every event and error to its lane. |
| ws.mux.fifo | ws | [Lanes][ws] | Queue two creates on the same lane. Keep the second idle until the first terminates while a different lane progresses. |
| ws.mux.syntax | ws | [Limits][ws] | Exercise 1 and 256 ASCII letters, digits, dots, underscores and hyphens. Reject empty, oversized, non-ASCII and illegal names with `invalid_stream_id`. |
| ws.mux.active | ws | [Limits][ws] | Hold 16 active generations including the default. Queue the next create. Release one generation and observe the queued one start. |
| ws.mux.names | ws | [Limits][ws] | Use 32 distinct names plus the default. Reject name 33 with `websocket_stream_limit_reached`. Existing names remain usable. |
| ws.mux.isolation | ws | [State][ws] | Reuse one lane name across simultaneous downstream connections. Keep local parent IDs and event delivery isolated. |
| ws.fork.parallel | ws | [Fork][ws] | Bind a completed parent to a new name. Wait for child `response.in_progress`, then advance both branches concurrently. Check both continuations. |
| ws.fork.eviction | ws | [Fork][ws] | Return `previous_response_not_found` for an expired, nonstored parent. Exercise a queued fork that misses before binding. Replay the correct branch. |
| ws.fork.preserve | ws | [State][ws] | Fail a cross-lane continuation with 4xx and 5xx. Continue the source lane with the original ID after each failure. |
| ws.fork.same | ws | [State][ws] | Fail a same-lane continuation with 4xx and 5xx. Observe eviction of that parent on the next retry. Keep other lanes usable. |

## Mid-turn control

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| ws.steer.commit | ws | [Steering][steer] | After `response.created`, steer by parent ID without a lane field. Accept, finish the current item, report `steered` and automatically create the successor. |
| ws.steer.race | ws | [Steering][steer] | Keep a normal completion that wins the race. Commit the queued steer on the automatic successor without duplicating the submitted input. |
| ws.steer.parts | ws | [Events][events] | Accept nonempty user input with text, images and files. Match steering IDs and preserve the target lane on acknowledgments. |
| ws.steer.pending | ws | [Steering][steer] | Keep required tool results or approvals pending. Return one explicit create for that parent. Preserve pending IDs and avoid repeating accepted steering. |
| ws.steer.multiple | ws | [Events][events] | Submit multiple steers. Keep submission order and one explicit continuation per parent, even with multiple pending notifications or an early tool result. |
| ws.steer.required | ws | [Events][events] | Preserve function, custom, computer, shell, patch, search and MCP approval stubs. Reject steering with a conversation, auto-compaction or multi-agent. |
| ws.steer.failed | ws | [Steering][steer] | Preserve rejected input and errors before or after acceptance. Cover all seven documented codes plus an unknown extension. Omit an unallocated ID. Keep assigned IDs unchanged. |
| ws.inject.result | ws | [Multi-agent][multi] · [Beta events][beta] | Negotiate the beta. Inject a matching function result during generation. Observe `response.inject.created` and resume the correct agent. Wait for every acknowledgment even after a terminal event. |
| ws.inject.batch | ws | [Beta events][beta] | Match response, call, lane and agent independently. Preserve atomic injection of multiple outputs, including audio. |
| ws.inject.failure | ws | [Beta events][beta] | Preserve `response.inject.failed` and the submitted input, error and response ID. Keep unrelated event streams intact. |
| ws.inject.malformed | ws | [Multi-agent][multi] | Return a generic status 400 error and close on a malformed injection. A valid late injection gets a failed acknowledgment without forced closure. |
| ws.buffer.lifecycle | ws | [Buffers][events] | Create, acknowledge, append independently encoded chunks and wait for refreshed expirations. Consume the reference once in user message content. No explicit commit. |
| ws.buffer.format | ws | [Buffers][events] | Exercise WAV, MPEG, MP4, WebM and Ogg declarations without sample rate. Exercise mono signed little-endian PCM at 8000 and 48000 Hz. |
| ws.buffer.scope | ws | [Buffers][events] | Check connection and lane isolation, explicit deletion, expiry after five idle minutes, single use and unusable references after disconnect. Preserve error details. |
| ws.buffer.limits | ws | [Buffers][events] | Cover 32-character IDs, 16 live buffers, 16 buffered responses, 256 KiB chunks, 512 KiB control JSON, 20-minute clips, 50 MiB data URLs and 64 MiB shared audio. |
| ws.buffer.uncertain | ws | [Buffers][events] | Lose an append acknowledgment. Do not replay the append or leak the temporary buffer into a new connection. |

## Transport conversion

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| ws.bridge.http | ws | [Events][events] · [SSE][sse] | Convert a create to streaming HTTP without WS-only fields. Reattach lane IDs to real incremental output and terminal events. Preserve explicit continuation context. |
| ws.bridge.socket | sse | [Events][events] · [SSE][sse] | Convert an HTTP stream to a socket create. Remove HTTP transport controls and return SSE deltas before the upstream terminal frame. |
| ws.bridge.json | json | [Events][events] · [Create][create] | Collect one complete, nonstreaming HTTP response from an upstream socket. Keep all items, usage, status and errors. |
| ws.bridge.dialects | ws | [Events][events] · [Codex][client] | Translate Standard and Codex envelopes in both directions. Preserve common input and output, strip incompatible transport fields and correlate named downstream lanes. |
| ws.auto.delta | ws | [Codex reuse][client] | With automatic increments enabled, match the full prior input plus returned items. Send only the new suffix and the most recent parent. |
| ws.auto.invalidate | ws | [Codex reuse][client] | Replay a full request after history edits, truncation, incompatible request controls or missing state. Exclude failed turns from the reusable prefix. |
| ws.auto.isolation | ws | [State][ws] · [Codex reuse][client] | Isolate independent cache keys, client identities, models and branches. Prevent duplicate input and double execution on fallback. |

[vercel]: https://vercel.com/docs/ai-gateway/sdks-and-apis/responses/websockets
[connect]: https://developers.openai.com/api/reference/resources/responses/methods/connect
[events]: https://developers.openai.com/api/reference/resources/responses/websocket-events
[beta]: https://developers.openai.com/api/reference/resources/beta/subresources/responses/websocket-events
[ws]: https://developers.openai.com/api/docs/guides/websocket-mode
[create]: https://developers.openai.com/api/reference/resources/responses/methods/create
[sse]: https://developers.openai.com/api/reference/resources/responses/streaming-events
[compact]: https://developers.openai.com/api/docs/guides/compaction
[cache]: https://developers.openai.com/api/docs/guides/prompt-caching#switching-between-websocket-and-http-with-tool-images
[steer]: https://developers.openai.com/api/docs/guides/steering
[multi]: https://developers.openai.com/api/docs/guides/responses-multi-agent
[client]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
