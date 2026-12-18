# Codex serialization details

Use the [0.178.0 tag][tag] with the [Codex inventory](codex.md).
These observations cover the outbound JSON and the corresponding inbound parser.
They do not assert that a public Responses server accepts the private fields.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| cx.number | sse+ws | [Effort serializer][wire] · [Enum][enum] | Preserve custom u64 effort as a number, including 18446744073709551615. Keep a decimal string in a replayed configuration update. An out-of-range custom effort remains a string. |
| cx.clock | sse+ws | [Time][clock] · [Wait][sleep] · [Budget][budget] | Distinguish the client clock namespace from the hosted clock. Preserve the time output content array, sleep result string, reminder and unavailable markers. |
| cx.provenance | sse+ws | [Provenance][part] · [Wire][items] | Keep part source tags aligned to content. Keep incoming content_token_count in the reply but omit that producer-only field from the client replay sample. |
| cx.redirect | sse | [HTTP][http] | On a 307 or 308 carrying a Location, keep the first response separate from a client retry without the attached result bodies. Do not send private results to the redirect target. |

The [Ultra preset tests][ultra] cover override, max, highest remaining level and the medium fallback.
The selected wire level depends on the advertised model profile.
The [client][client] collapses adjacent configuration updates before transmission.
The [request projection][meta] limits direct metadata headers. The body can contain a larger tool inventory.
The [initialization enum][init] keeps warm and cold fork provenance separate.
All examples use synthetic IDs and neutral data.

[tag]: https://github.com/openai/codex/tree/rust-v0.178.0/codex-rs
[wire]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs#L275-L303
[enum]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models.rs#L140-L147
[clock]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/tools/handlers/current_time.rs
[sleep]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/tools/handlers/sleep.rs
[budget]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/context/world_state/persistent_mode.rs
[part]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/item_metadata.rs
[items]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs#L1080-L1130
[ultra]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort_tests.rs
[client]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1326-L1347
[meta]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/responses_metadata.rs#L425-L550
[init]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/history/src/initialization.rs
[http]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses.rs#L111-L148
