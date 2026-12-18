# Embedding profiles and exact token counts

The [Embeddings guide][guide] selects cl100k_base for third-generation OpenAI embeddings.
The [tokenizer source][tok] separates a digit run into groups of at most three digits.
The [official ranks][ranks] contain the entry MDAw 931. The first field encodes the bytes of 000.
Thus exactly N concatenated copies of the string 000 encode as N tokens. No model call is needed.
The published vocabulary SHA-256 is 223921b76ee99bde995b7ff738513eef100fb51d18c93597a113bcffe865b2a7.

[OpenAI's Node SDK][sdk] usually sends base64 even when a caller omits encoding outside the wire.
Keep API defaults distinct from client defaults. Binary vectors in this suite use little-endian float32.
Signed zero is observable in a Base64 vector. Floating point arrays use numeric equality.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| emb.tokenizer | json | [OpenAI][guide] · [Tokenizer][tok] | Separate 8,192 tokens per text from the row count and the 300,000 token aggregate bound. |
| emb.ollama.native | json | [Reference][ol] · [Ollama REST][olr] | Preserve /api/embed, string and batched text, truncate, dimensions, keep_alive, options and timing fields. Keep the historical /api/embeddings response singular. |
| emb.ollama.media | json | [Multimodal example][olr] | Keep per-entry raw image and audio bytes in a mixed list. Reject video. |
| emb.google.openai | json | [Google][compat] | Exercise the OpenAI-compatible /v1beta/openai/embeddings path on both Google model generations. |
| emb.router.errors | json | [Router][or] | Reject incompatible document grouping, malformed media or limits. Never infer streaming support from the schema placeholder. |
| emb.cross.document | json | [OpenRouter][or] · [Google][gem] | Preserve per-input media groups. Reject incompatible contextual document semantics and unsupported token sequences without flattening. |

[guide]: https://developers.openai.com/api/docs/guides/embeddings
[tok]: https://github.com/openai/tiktoken/blob/main/tiktoken_ext/openai_public.py#L75-L92
[ranks]: https://openaipublic.blob.core.windows.net/encodings/cl100k_base.tiktoken
[sdk]: https://github.com/openai/openai-node/blob/v7.77.0/src/lib/embeddings.ts
[ol]: https://docs.ollama.com/api/embed
[olr]: https://github.com/ollama/ollama/blob/main/docs/api.md#generate-embeddings
[compat]: https://aistudio.google.com/docs/openai#embeddings
[or]: https://openrouter.ai/docs/api/api-reference/embeddings/submit-an-embedding-request
[gem]: https://aistudio.google.com/docs/embeddings
