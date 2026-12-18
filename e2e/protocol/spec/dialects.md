# Additional provider contracts

Source check 2026-12-18. Use vendor-documented wire dialects and versioned limitations in these profiles.
These obligations extend the independent inventory. They apply only to their specified providers.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| chat.deepseek.marker | json+sse | [Metadata][marker] | Preserve the latest_reminder position in Chat and Messages. Include a prior marker, a location with commas and empty location. Reject misplaced, unparseable and malformed values. Reject the role in Responses. |
| chat.deepseek.safety | json+sse | [Safety][safety] | Preserve low and high, invalid levels and incompatible choices. Keep distinct Chat, Responses and Messages refusal endings, output removal, explanations and safety_tokens. |
| chat.deepseek.vision | json+sse | [Vision][vision] | Preserve remote, inline, flat file_data or file_id, detail and system, tool and user images. Reject competing sources and assistant images. |
| chat.cerebras.binary | json+sse | [Cerebras][c] | Send application/vnd.msgpack with and without gzip. Keep native messages and proper streaming behavior. |
| chat.azure.data | json+sse | [Historical Azure API][az] | Keep the single data_sources entry. Retain assistant context, citations, intent and retrieved documents without conflating them with URL annotations. |
| gem.reroute | json+sse+array | [Deprecations][dep] | Preserve the requested model name and the actual successor in modelVersion. Cover the automatic 2.5 Flash and 2.5 Pro endpoint switches. |

[marker]: https://api-docs.deepseek.com/guides/latest_reminder/
[safety]: https://api-docs.deepseek.com/guides/safety/
[vision]: https://api-docs.deepseek.com/guides/vision/
[c]: https://inference-docs.cerebras.ai/api-reference/chat-completions
[az]: https://learn.microsoft.com/en-us/azure/ai-foundry/openai/references/on-your-data
[dep]: https://aistudio.google.com/docs/deprecations
