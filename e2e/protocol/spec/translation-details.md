# Additional translation requirements

These are interoperability choices based on the named contracts.
Require the native source contract on one side and the independently specified destination contract on the other side.
For each directed streaming pair, hold back real generated data while the client observes a matching earlier increment.
A JSON client can collect a stream-only source. This exception never applies to a streaming client.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| grid.interleaved | sse+ws | [Chat][c] · [Response events][e] | Interleave same-name calls with separate indices and IDs. Start both before either completes. Finish the second first. Bind the early witness to the intended index. |
| grid.argument | json+sse+array+ws | [Chat][c] · [Messages][m] · [Functions][g] | Preserve string-to-string argument spelling. Compare parsed arguments after conversion from an object. Reject malformed calls without inventing completed JSON. |
| grid.custom | json+sse+ws | [Chat][c] · [Responses][r] | Preserve named custom tools, free text, grammar, allowed subsets, result IDs and non-JSON increments across OpenAI interfaces. |
| grid.nested | json+sse+array+ws | [Messages][m] · [Responses][r] · [Functions][g] | Keep image, document, audio and error evidence under the right tool. Preserve the later user turn. Reject a text-only tool result surface when it cannot carry the evidence. |
| grid.signed | json+sse+array+ws | [Google][s] · [Claude][a] · [Responses][r] | Keep signatures local to their domain. Retain successive tool steps, parallel order, missing IDs and per-call result binding. |
| grid.vendorReason | json+sse+array+ws | [Router][or] · [Vercel][v] · [DeepSeek][d] · [Summary][sum] | Keep exposed reasoning separate from final text. Deduplicate public detail and summary representations. Do not invent foreign signatures or reinterpret raw thought as a signed summary. |
| grid.deadline | json+sse+ws | [Astra][astra] · [Codex][codex] | Reject a persistent clock where no equivalent exists. Never silently use disabled or fixed effort on another protocol. |
| grid.committed | sse+ws | [Errors][err] · [Claude][ae] · [Responses][e] | Preserve real content, an interrupted argument, and the error after commit. Forbid a retry or successful tool completion. |
| grid.loss | json+sse+array+ws | [Google][g] · [Messages][m] · [Chat][c] · [Responses][r] | Reject unsupported number of candidates, asynchronous state and nonportable instruction position. Keep finish and safety per candidate when representable. |
| grid.citations | json+sse+ws | [Chat][c] · [Responses][r] | Preserve URL, title, range and order across supported citation shapes without inventing encrypted provenance. |

## Matrix requirements

Require the following rows for each compatible native and translated family pair in the [main table](interop.md).

- Include `auto`, `none`, `required` and a named function.
- Include a completed history, parallel calls and a scalar tool result.
- Distinguish success, policy refusal, pre-generation rejection and interruption.
- Exercise visible incremental arguments in addition to any terminal-only shape.
- Preserve synthetic time and ID bindings in every later event.

[c]: https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
[e]: https://developers.openai.com/api/reference/resources/responses/streaming-events
[r]: https://developers.openai.com/api/reference/resources/responses/methods/create
[m]: https://platform.claude.com/docs/en/api/messages/create
[ae]: https://platform.claude.com/docs/en/api/messages-streaming
[a]: https://platform.claude.com/docs/en/build-with-claude/thinking
[g]: https://aistudio.google.com/docs/function-calling?generate-content=true
[s]: https://aistudio.google.com/docs/thought-signatures?generate-content=true
[or]: https://openrouter.ai/docs/guides/best-practices/reasoning-tokens
[v]: https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/reasoning
[d]: https://api-docs.deepseek.com/guides/responses_api/
[sum]: https://developers.openai.com/api/docs/guides/reasoning
[err]: https://openrouter.ai/docs/api/reference/streaming
[astra]: https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
[codex]: https://github.com/openai/codex/tree/rust-v0.178.0/codex-rs
