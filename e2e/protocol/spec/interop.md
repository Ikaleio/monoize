# Cross-protocol obligations

Sources checked on 2026-12-18. These are gateway acceptance rules based on the user's fidelity and streaming requirements.
No single vendor defines both sides of a conversion. A translation below is an explicit suite convention unless a source specifies it.
Do not infer an implementation's obligation from a sample captured from that implementation.

## Comparison

For an exchange, specify all four messages before sending any data.

1. The client sends its request.
2. The mock checks the upstream request against the independent target example.
3. The mock emits the upstream response.
4. The client checks what it actually received against the independent downstream example.

Compare method, path, query, relevant headers, transfer mode and body in both directions.
A native exchange must retain every JSON field, array position, type, null, empty value, omission, opaque ID and extension.
Compare unknown fields even below the first level. Preserve argument strings and signed data exactly.
Treat JSON object order as insignificant unless a provider attaches meaning to it. Preserve part and multipart order.
Keep the selected credentials, model aliases and hop-by-hop transport headers outside the native identity rule.
Raw wrappers, API versions, negotiated beta names, tool metadata, usage and errors are observable.

For translations, keep all representable information. Accept only explicit alternatives for equivalent wire representations.
Use bindings for generated IDs or timestamps. Check every later reference to a bound ID.
Preserve the source ID where both protocols accept it. Do not copy a signed blob to a different signature domain.
Do not invent tool success, text, a user turn, a refusal reason, zero usage, a valid signature or an upstream feature.
If the target cannot meet a required constraint, qualify the case as a loss or expect an explicit rejection.
Authentication credentials, private account bindings and attestation data must never cross a trust boundary.

## Mandatory grid

A *family pair* is one ordered downstream/upstream combination of [Chat][c], [Messages][m], [Responses][r] and [GenerateContent][g].
The grid contains 16 family pairs. Native suites additionally exercise the entire family-specific inventory.
For transport-neutral rows use JSON on both sides, then each compatible upstream and downstream streaming transport independently.
Chat and Messages use SSE. Responses uses SSE and Standard WS. GenerateContent uses SSE and a streamed JSON array.
The Codex WS and SSE profiles have separate native, Standard conversion and HTTP bridging cases.
Use explicit typed fixtures for both directions. A row that exercises just one direction does not close the reverse obligation.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| grid.text | json+sse+array+ws | [Chat][c] · [Messages][m] · [Responses][r] · [Gemini][g] | All pairs. Keep mixed Unicode, leading and trailing whitespace, multiple output fragments, punctuation, model identity and ordinary finish. |
| grid.history | json+sse+array+ws | [Chat][c] · [Messages][m] · [Responses][r] · [Gemini][g] | All pairs. Retain system and developer intent, multiple prior turns, repeated content and latest user request. Preserve order without replaying a loop. |
| grid.control | json+sse+array+ws | [Chat][c] · [Messages][m] · [Responses][r] · [Gemini][g] | All pairs. Preserve shared per-turn bounds and explicit zeros. Check sampling, stop sequences and count only on pairs that can express them. |
| grid.schema | json+sse+array+ws | [Chat][c] · [Messages][m] · [Responses][r] · [Gemini][g] | All pairs. Preserve a nested, ordered JSON Schema and JSON output. Keep field constraints and actual Boolean, number, string and null types. |
| grid.function | json+sse+array+ws | [Chat][c] · [Messages][m] · [Responses][r] · [Gemini][g] | All pairs. Preserve a function schema, input values, distinct tool and item IDs, structured output arguments, incremental fragments and tool completion. |
| grid.parallel | json+sse+array+ws | [Chat][c] · [Messages][m] · [Responses][r] · [Gemini][g] | All pairs. Preserve same-name calls with different IDs. Check each argument, matching tool result and content order across history. |
| grid.results | json+sse+array+ws | [Chat][c] · [Messages][m] · [Responses][r] · [Gemini][g] | All pairs. Construct completed calls, empty output, scalar or object result and later text together. Keep user instructions distinct from tool results. |
| grid.choice | json+sse+array+ws | [Chat][c] · [Messages][m] · [Responses][r] · [Gemini][g] | All pairs. Translate auto, disabled, required and named selection. Keep explicit parallelism when representable. |
| grid.vision | json+sse+array+ws | [Chat][c] · [Messages][m] · [Responses][r] · [Gemini][g] | All pairs. Preserve image bytes, MIME and position between text parts. Do not fetch a public URL to simulate a data URL. |
| grid.finish | json+sse+array+ws | [Chat][c] · [Messages][m] · [Responses][r] · [Gemini][g] | All pairs. Translate length termination, partial answer and usage without changing a truncation to success. |
| grid.usage | json+sse+array+ws | [Chat][c] · [Caching][cache] · [Responses][r] · [Gemini][g] | All pairs. Separate uncached input, cached reads, writes, reasoning and output. Keep cumulative counters distinct from incremental fragments. |
| grid.errors | json+sse+array+ws | [OpenAI][oe] · [Claude][me] · [Google][ge] | All pairs. Map request rejection, overload, retry and exhausted quota. Preserve useful diagnostics without leaking a foreign envelope. |
| grid.reason | json+sse+array+ws | [Reasoning][or] · [Thinking][mr] · [Thinking levels][gr] | On compatible pairs translate effort and visible summaries. Keep encrypted and redacted reasoning out of visible text. Never equate persistent with no reasoning. |
| grid.refusal | json+sse+array+ws | [Chat][c] · [Messages][m] · [Responses][r] · [Gemini][g] | Translate refusal and policy outcomes without fabricating user-visible detail. Distinguish a blocked prompt from an interrupted generation. |
| grid.files | json+sse+array+ws | [Files][files] · [Messages][m] · [Gemini][g] | Preserve PDF bytes and content order on compatible pairs. Reject unusable resource IDs and nonconvertible media instead of silently deleting them. |
| grid.extra | json+sse+array+ws | [Chat][c] · [Messages][m] · [Responses][r] · [Gemini][g] | Isolate source-only extensions while preserving arbitrary nested application keys in JSON Schema, function arguments and results. |
| grid.safetyId | json+sse+array+ws | [Labels][discovery] · [Chat][c] · [Responses][r] | Translate `safety_identifier` to and from `labels.safety_identifier` without changing the application key. |
| grid.count | json | [Count][mc] · [Count][gc] · [Count][rc] | Translate input token count requests and replies between the three counting surfaces. Include media, system, tools and one fully constructed history. |
| grid.batch | json | [Batch][batch] | Cover asynchronous Chat, Responses, Embeddings and Images work submitted as JSONL, stable custom IDs, job status, cancellation and reordered result files. |

## Stream acceptance

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| live.gate | sse+array+ws | [SSE][sse] · [WS][ws] · [Generate][g] | Read a complete downstream event or array member with actual output before the upstream may emit a distinct remaining output and terminal event. |
| live.content | sse+array+ws | [Events][evt] · [Messages][ms] · [Generate][g] | Use a known nonempty content value or fragment. Reject empty deltas, initialization, signatures, usage, progress, heartbeat, empty arguments and metadata as evidence. |
| live.batching | sse+array+ws | [SSE][sse] · [WS][ws] | Permit bounded grouping. Split event boundaries, Unicode and CRLF across writes. Do not require a network packet or callback per token. |
| live.interleave | ws | [WS][ws] | Use distinct payloads and independent gates for simultaneous lanes. A sibling's content can never unlock a stalled lane. |
| live.failure | sse+array+ws | [Errors][oe] · [Streaming][ms] | Preserve already delivered output on failure. Do not retry after first visible output or invent a success terminal on disconnect. |

Deliberately withhold output, not just the closing bytes. Timing thresholds only detect stalls.
Do not count an upstream header, a locally created placeholder, a whole final image or a precomputed final answer as live progress.
Use explicit framing-only checks for no-output controls, mandatory error paths and upstream contracts that emit a single terminal item.
A trace with no available incremental content cannot prove timely streaming. Such a trace never satisfies a live-output obligation.

[c]: https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
[m]: https://platform.claude.com/docs/en/api/messages/create
[r]: https://developers.openai.com/api/reference/resources/responses/methods/create
[g]: https://aistudio.google.com/api-reference/generate-content
[cache]: https://platform.claude.com/docs/en/build-with-claude/prompt-caching
[oe]: https://developers.openai.com/api/docs/guides/error-codes
[me]: https://platform.claude.com/docs/en/api/errors
[ge]: https://aistudio.google.com/docs/api-errors?generate-content=true
[or]: https://developers.openai.com/api/docs/guides/reasoning
[mr]: https://platform.claude.com/docs/en/build-with-claude/thinking
[gr]: https://aistudio.google.com/docs/thinking?generate-content=true
[files]: https://developers.openai.com/api/docs/guides/file-inputs
[discovery]: https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
[mc]: https://platform.claude.com/docs/en/api/messages/count_tokens
[gc]: https://aistudio.google.com/api-reference/tokens/count-tokens
[rc]: https://developers.openai.com/api/reference/resources/responses/subresources/input_tokens/methods/count
[batch]: https://developers.openai.com/api/docs/guides/batch
[evt]: https://developers.openai.com/api/reference/resources/responses/streaming-events
[ms]: https://platform.claude.com/docs/en/build-with-claude/streaming
[sse]: https://html.spec.whatwg.org/multipage/server-sent-events.html
[ws]: https://developers.openai.com/api/docs/guides/websocket-mode
