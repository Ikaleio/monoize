# Codex OAuth Responses

Source snapshot 2026-12-18. [Codex CLI 0.178.0][tag] is the published reference.
The local 0.177.4 release also [maps persistent to disabled][prior].
Use the [ChatGPT base URL][url] contract with a synthetic local authority and fake routing credentials.
Codex requests streaming inference over HTTP SSE or WebSocket. It does not offer a nonstreaming OAuth generation mode.
The OpenAI API contract covers nonstreaming Responses separately.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| cx.http.wire | sse | [Client][client] · [Endpoint][http] | POST `/backend-api/codex/responses` with `stream:true` and `store:false`. Exercise plain and Zstandard JSON, including Unicode input. Return actual SSE. |
| cx.ws.wire | ws | [Client][client] · [Wire][wire] | Negotiate `OpenAI-Beta: responses_websockets=2026-02-06` and keep `stream:true` on `response.create`. Keep the socket open across turns. |
| cx.headers.session | sse+ws | [Headers][headers] · [Client][client] | Check originator, client request ID, `session-id`, `thread-id`, installation, window, turn, routing and parent/subagent metadata. Keep auth owned by the target. |
| cx.headers.exclude | sse+ws | [Client][client] | Preserve `x-codex-beta-features`, `x-codex-exclude` and `x-codex-exclude-stream-fields`. Accept deltas without sequence numbers and delayed ciphertext. |
| cx.headers.reply | sse+ws | [SSE reader][sse] · [Socket][ws] | Preserve request IDs, server model, model ETag, reasoning flag, rate windows, turn state and negotiated socket message size. Keep turn state scoped. |
| cx.metadata | sse+ws | [Metadata][meta] | Preserve flattened string fields and encoded turn JSON, child and fork identities, request kind, history, window, workspace, tool and compaction metadata. |
| cx.metadata.ws | ws | [Wire][wire] · [Client][client] | Preserve per-create timing and virtual headers for traceparent, tracestate, Responses Lite and client session. Do not apply the first turn's metadata to later turns. |
| cx.effort.persistent | sse+ws | [Effort][effort] · [World state][budget] | Keep `reasoning.effort="disabled"` and developer budget/deadline messages. Retain the new deadline or removal in later context. Do not substitute the public persistent object. |
| cx.effort.pinned | sse+ws | [Session][session] | Preserve the top-level pinned effort when a later configuration update enters or leaves persistent mode. Use disabled only where the client sends it. |
| cx.effort.update | sse+ws | [Configuration][update] · [Client][client] | Keep the `configuration_update` item and model-defined effort. Cover the resolved Ultra preset, summary omission, numeric serialization and sequential cutoff delivery. |
| cx.request.controls | sse+ws | [Wire][wire] | Keep tier, cache key, TTL, include list, structured text, verbosity, tool choice, parallel flag, access programs and omitted/null/explicit request country. |
| cx.lite | sse+ws | [Client][client] · [Tools][tools] | Place grouped tools in a developer `additional_tools` item and base instructions in input. Preserve `all_turns` context, absent top-level tools and disabled parallel calls. |
| cx.history.messages | sse+ws | [Items][items] | Keep developer, user and assistant item IDs, content kinds, partial answer, commentary and final answer, timestamps, annotations and logprobs. |
| cx.history.encrypted | sse+ws | [Items][items] | Preserve encrypted message, reasoning, function arguments, encrypted tool output, summaries, raw reasoning and encrypted agent messages independently. |
| cx.history.tools | sse+ws | [Tools][tools] · [Items][items] | Exercise function, namespace, freeform grammar, deferred search, web search and local shell. Preserve IDs, execution, name, namespace and matching outputs. |
| cx.history.media | sse+ws | [Items][items] | Preserve image and audio data URLs and file references in messages and tool output. Retain image detail and image generation results. |
| cx.history.private | sse+ws | [Enrichment][wire] · [Recorded calls][observed] | Carry per-item passthrough metadata, code cells, call inventory, completeness, nested result IDs, sources, result metadata and attached results for the same trusted protocol. |
| cx.compaction | sse+ws | [Compaction][compact] · [Items][items] | Keep `compaction_trigger`, compaction ciphertext and context compaction. Preserve historical `compaction_summary` shape when supplied. |
| cx.events.meta | sse+ws | [Event reader][sse] | Keep `response.metadata`, moderation and verification metadata, safety buffering and release events, top-level headers and embedded response headers. |
| cx.events.ws | ws | [Socket][ws] · [Rate limits][rate] | Preserve `codex.response.metadata`, `codex.rate_limits` and `responsesapi.websocket_timing`, including response IDs and primary/secondary windows. |
| cx.events.terminal | sse+ws | [Event reader][sse] | Check output item lifecycle, reasoning deltas, custom tool input and terminal usage, budget units, attribution, `end_turn` and input transformations. |
| cx.events.failure | sse+ws | [Event reader][sse] | Keep partial items and usage on interruption, content filtering, other incomplete reasons and failed responses. Do not synthesize success after EOF. |
| cx.warmup | ws | [Reuse][reuse] | Complete `generate:false` without model output. Continue from its ID with an empty or nonempty delta on the same connection. |
| cx.delta | ws | [Reuse][reuse] | Continue from returned items with a minimal suffix, including tool output. Reuse a context when only delivery or client metadata changes. |
| cx.delta.metadata | ws | [Properties][compare] · [Client][client] | Send current per-request country, access, stream options and client metadata on a retained prefix. Keep socket turn state inside client metadata. |
| cx.delta.private | ws | [Client][client] | Resend full input after late tool result metadata changes or guardian replay. Keep response guardian assessment bound to the matching response and item. |
| cx.reset | ws | [Properties][compare] | Send full input on changed tools, model, reasoning, cache, tier, text, history or absent parent. Reconnect after a lost local parent. |
| cx.interrupt | ws | [Interrupt][interrupt] | Send `response.interrupt` with the current ID and `discard_partial_items` after visible output. Keep the accepted acknowledgment and interrupted terminal in either order. |
| cx.interrupt.error | ws | [Interrupt][interrupt] | Preserve refusal and response identity on `response.interrupt.failed`. Never associate an acknowledgment with the following turn. |
| cx.failure | ws | [Socket][ws] | Distinguish connection expiry, missing previous response, HTTP status wrappers and retry headers. Do not retry a visibly started turn automatically. |
| cx.failure.close | ws | [Socket][ws] | Retain status_code and retry header precedence. Distinguish close code 1009 before and after output and expiry errors without status. |
| cx.fragment | ws | [Socket][ws] | Accept one logical JSON message split into protocol fragments. Preserve a large input, ping/pong and an incremental response. |

[tag]: https://github.com/openai/codex/tree/rust-v0.178.0/codex-rs
[session]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/session/reasoning_effort.rs
[prior]: https://github.com/openai/codex/blob/rust-v0.177.4/codex-rs/protocol/src/openai_models/reasoning_effort.rs#L36-L37
[url]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/model-provider-info/src/lib.rs#L89
[client]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
[reuse]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
[compare]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
[http]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses.rs
[ws]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs
[interrupt]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs#L1127-L1225
[sse]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
[headers]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/requests/headers.rs
[meta]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/responses_metadata.rs#L425-L551
[effort]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs
[budget]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/context/world_state/persistent_mode.rs#L124-L216
[update]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/configuration_update.rs
[tools]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/tools/src/tool_spec.rs
[items]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
[compact]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/compact_remote_v2_attempt.rs
[rate]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/rate_limits.rs
[wire]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
[observed]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/executed_tool_calls.rs
