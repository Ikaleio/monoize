# DeepSeek compatibility profiles

Checked on 2026-12-18. These official endpoints add Messages and Responses profiles to [Chat](chat.md).
Use the [model-specific compatibility tables][r] and the [separate Messages guide][m].
DeepSeek's Responses service documents HTTP and SSE. It has no WebSocket requirement here.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| ds.messages | json+sse | [Messages][m] | Test both auth styles, omitted HTTP max_tokens, user_id, adaptive or enabled thinking, effort, 16 stops of up to 512 bytes, unsupported choices and cumulative usage. |
| ds.wait | sse | [Messages][m] | Preserve an unnamed pre-generation timeout error without a fabricated message_stop. |
| ds.responses | json+sse | [Responses][r] | Replay plain reasoning text, function and apply_patch history. Preserve accepted but ignored request controls. Retain false storage, null parent and enabled parallelism. Reject an unrecognized custom tool. |
| ds.deferred | json+sse | [Deferred tools][t] | Load client tools via tool_reference or tool_addition in Messages and tool_search_call plus tool_search_output in Responses. Separate flash and v4-pro. Reject server search and incompatible web tools. |
| ds.documents | json+sse | [Parsing][d] | Exercise all three file ID shapes, repeated document references, 20 and 21 entries, and errors for incompatible content. |
| ds.web | json+sse | [Web tools][w] | Cover signed link reads and prior server steps across all three protocols. Preserve server usage, citations and kind. Distinguish built-in web_search on v4-pro. |
| ds.title | json+sse | [Title][title] | Preserve title.enabled, each protocol's own terminal title field, an omitted title and a follow-up without a title request. |

[r]: https://api-docs.deepseek.com/guides/responses_api/
[m]: https://api-docs.deepseek.com/guides/anthropic_api/
[t]: https://api-docs.deepseek.com/guides/tool_calls/#deferred-tool-loading
[d]: https://api-docs.deepseek.com/guides/document_parsing/
[w]: https://api-docs.deepseek.com/guides/web_tools/
[title]: https://api-docs.deepseek.com/guides/conversation_title/
