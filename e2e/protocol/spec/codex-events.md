# Codex event and transport profiles

Source review on 2026-12-18, Codex CLI 0.178.0.
These contracts refine the [Codex capability list](codex.md).

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| cx.interrupt.item | ws | [Interrupt cases][pending] | Distinguish response.output_item.interrupted with an item ID and index from a finished item and a response-level interruption. Retain completed items. |
| cx.events.extensions | sse+ws | [Event dispatch][dispatch] | Preserve extension events and sparse data-only payloads. An ignored event at the SDK level cannot establish live output. |
| cx.events.windows | sse+ws | [Rate limits][limits] · [Limit types][types] | Preserve primary, secondary and named meter headers and separate workspace and membership limit reasons. |
| cx.fallback.http | ws | [Transport selection][client] | Handle a 426 socket upgrade refusal with one HTTP fallback and real output. Treat client recovery after a failed upgrade separately from proxy-side fallback. |

The protocol tests do not infer client-side timers from gateway behavior.
A 426 occurs before a WebSocket request frame. An ambiguous disconnect after sending a frame is a separate case.
Keep the [stream timing scopes][timing] independent of wall-clock measurements made by the test driver.
The [default tier sentinel][tier] suppresses the tier. The built-in Fast setting serializes as priority.

[pending]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/tests/suite/pending_input.rs#L1664-L1718
[dispatch]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs#L415-L598
[limits]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/rate_limits.rs#L39-L223
[types]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/protocol.rs#L2780-L2804
[client]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L2112-L2210
[timing]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/engine_timing.rs
[tier]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/config_types.rs#L546-L566
