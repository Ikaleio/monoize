# Source inventory

Snapshot date 2026-12-18 in Asia/Taipei. These requirements precede the examples and runner.
The boundary is inference on the listed wire protocols, including extensions, count operations, model-specific controls and dependent state.
Use mock origins for all services. No provider account is required.

| Inventory | Scope |
| --- | --- |
| [Chat](chat.md) | OpenAI and the named Chat-compatible dialects |
| [Messages](messages.md) | Claude Messages, server tools, betas and state |
| [Responses](responses.md) | HTTP, hosted tools, reasoning, shared stream events and compaction |
| [WebSocket](websocket.md) | Standard WS, control events, lanes, forks, reconnect and transport conversion |
| [Codex](codex.md) | OpenAI OAuth client wire format, including persistent reasoning |
| [Gemini](gemini.md) | GenerateContent, v1 and v1beta, long decode and related inference interfaces |
| [Other OAuth clients](clients.md) | Claude Code and Antigravity CLI release evidence |
| [Embeddings](embeddings.md) | Vector requests, encodings and batch shapes |
| [Images](images.md) | Generation, edits, masks, variation, prediction and media tools |
| [Decisions](decisions.md) | TypeSafe, OpenAI, Google and provider-specific representations |
| [Interoperability](interop.md) | Ordered pairs, comparison rules and causal streaming requirements |
| [Field and event index](surface.json) | Source hashes, top-level fields, discriminator literals, event shapes and selected Discovery records |

A capability ID is stable. Its transport column gives the required request modes.
`json` means a nonstreaming exchange, even when it has a multipart input, a job receipt or a JSONL result file.
`sse` and `array` mean streamed HTTP responses. `ws` means a socket dialogue.
A rejected streaming request can return a JSON error before the first event.
Successful streaming coverage requires a separate positive exchange with incremental output.
The cross-protocol table uses the union of applicable modes across its pairs.

## Evidence and limits

* OpenAI and Claude method references supply top-level field names and nested `type` literals. Streaming references supply event names and fields.
* The union of type literals includes nested operators, media formats and replayable items. It is not a list of independent response block types.
* Anthropic beta names are an open SDK enumeration shared with other resources. Use only feature combinations that apply to Messages.
* Google Discovery supplies field sets, enums and method bindings. Follow the guide for the selected model when schemas share a field across endpoints.
* The official clients supply private wire extensions. Release-specific observations, declared schema, historical contracts and inferred probes have different evidentiary strength.
* A retired interface can have a historical fidelity example and a current rejection example. Only the latter describes present service availability.
* A mock server establishes a reproducible translation target. Its behavior cannot demonstrate a model's generation quality, a vendor's current availability or a provider's private validation logic.

The snapshot excludes account management, login, payment, training, telemetry and administration.
It does not treat every third-party service that labels itself compatible as part of the same dialect.
Provider-specific names are listed explicitly. Additional Google inference profiles and dependent batch and storage methods have separate identifiers.
A model name in a synthetic input selects a protocol profile. It never authorizes an external call.

The source digests are SHA-256 hashes of the retrieved documents or embedded descriptors.
`baseline.sha256` pins the files that define coverage before case design.
Add an independently sourced obligation before adding examples for a newly discovered capability.
Keep coverage, execution and successful conformance separate.
