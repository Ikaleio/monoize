# Responses transport and continuation profiles

Source review 2026-12-18. Read the [WebSocket inventory](websocket.md) first.
These profiles specify gateway behavior where independent interfaces meet.
No vendor defines a translation between these wire formats.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| bridge.codex.http | sse+ws | [Codex HTTP and socket structs][wire] · [Standard][ws] | Bridge Codex SSE and Codex WebSocket in both directions. Keep stream true, all common private fields and the full response. Move the socket-only beta header. |
| bridge.codex.standard | sse+ws | [Codex][wire] · [Create][create] · [WebSocket][events] | Cross Standard and Codex at equal and different streaming transports. Preserve common items. Restrict session metadata and response extensions to the matching dialect. |
| bridge.stored | sse+ws | [State][ws] | Preserve a stored parent across a transport change. Rebuild full input for an unstored socket chain that continues over a new HTTP request. Keep instructions per request. |
| bridge.incremental | json+sse+ws | [Prefix][delta] · [Equality][compare] | With automatic prefix reuse selected, send full downstream history. Require a minimal upstream suffix after a verified complete turn on the same live socket. |
| bridge.reset | json+sse+ws | [Equality][compare] · [Recover][ws] | Invalidate automatic reuse on a changed prefix, incompatible configuration, dropped connection, terminal failure or different owner. Preserve the entire new input. |
| bridge.retry | json+sse+ws | [Reconnect][ws] · [Acceptance][events] | Recover from an explicit previous_response_not_found on a gateway-selected parent with one full replay. Never blindly repeat ambiguous or partly visible work. |
| bridge.unsupported | sse+ws | [Persistent][persistent] · [Codex mode][effort] | Keep incompatible persistent configurations out of a fixed-effort fallback. Return a clear diagnostic if faithful translation is unavailable. |

## Acceptance choices

Use the same credential owner and a stable cache key when testing HTTP clients across calls.
For an automatic continuation, the client did not send a parent ID. Hide any private parent inserted by the gateway.
A stored parent supplied by the client remains visible.
The upstream response snapshot can contain a provider-selected tier and reasoning configuration.
Check those values independently of the request.

A native WebSocket peer can queue incoming requests. The HTTP bridge must schedule its own requests.
Check the first incoming HTTP headers against the preceding terminal release.
A named Standard stream maps to a dedicated Codex socket when the remote server does not support stream IDs.
Keep lane IDs on the client leg. Do not send Standard stream IDs to Codex.

The public hosted clock and the CLI clock tool use different ownership and deadline semantics.
A private disabled effort value by itself does not specify the remaining public window.
An explicit rejection in this profile is a suite choice for an unrepresentable deadline.
The tests for preserving the full public and private expressions remain separate.
A provider error before acceptance can permit recovery. An unexplained disconnect cannot establish rejection.

[wire]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs#L407-L510
[ws]: https://developers.openai.com/api/docs/guides/websocket-mode
[events]: https://developers.openai.com/api/reference/resources/responses/websocket-events
[create]: https://developers.openai.com/api/reference/resources/responses/methods/create
[delta]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
[compare]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
[persistent]: https://developers.openai.com/api/docs/guides/persistent-reasoning
[effort]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs
