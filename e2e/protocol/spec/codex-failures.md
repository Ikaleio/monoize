# Additional Codex error shapes

Sources checked on 2026-12-18.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| cx.provider.errors | sse+ws | [Provider errors][errors] · [Stream errors][sse] | Preserve quota, spend scope, access, moderation, audio, budget, model and overload errors. Keep HTTP status separate from a statusless error notification. |
| cx.frame.kind | ws | [Reader][reader] | Treat a binary packet as distinct from a text event containing identical JSON bytes. It cannot count as model output. Distinguish a 1009 before any text from a 1009 after a creation event. |
| cx.metadata.bounds | sse+ws | [Header projection][meta] | Preserve an ASCII metadata projection of 8096 bytes and a reduced one that omits a whole repository URL. Do not clip an address or re-escape the encoded string. |

This profile uses a transparent transport for invalid binary payloads.
The CLI rejects binary data. It must never become a successful text response.

[errors]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/error.rs#L144-L246
[sse]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses_error.rs#L25-L119
[reader]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs#L1178-L1326
[meta]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/responses_metadata.rs#L636-L707
