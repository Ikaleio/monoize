# Embeddings

Source snapshot 2026-12-18. None of these inference methods defines a token stream.
The asynchronous batch method returns a job. Keep it separate from an immediate vector batch.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| emb.openai.text | json | [Embeddings][oa] | Preserve scalar text, one-element arrays, Unicode batches, repeats and order. Distinguish omitted defaults from explicit float and user. |
| emb.openai.tokens | json | [Embeddings][oa] | Preserve a flat token sequence and ragged batches of token sequences. Keep token zero and repeated tokens. |
| emb.openai.vector | json | [Embeddings][oa] | Exercise dimensions on embedding-3 and legacy ada without dimensions. Preserve signed floats, zero, small magnitudes, indices, object tags, model and both usage counts. |
| emb.openai.base64 | json | [SDK][sdk] | Preserve Base64 vectors without a text or decimal conversion. Cover scalar and batched inputs with explicit encoding. |
| emb.openai.limits | json | [Embeddings][oa] | Cover empty inputs, invalid dimensions, mixed shapes, 2048 and 2049 rows, 8192 and 8193 tokens and the 300000-token aggregate limit. |
| emb.ollama.format | json | [Ollama][ol] | Preserve full-length `dimensions:0` and little-endian float32 Base64. Reject token ID arrays in this dialect. |
| emb.vercel | json | [Vercel][vc] | Preserve a provider-qualified model, dimensions and array input on the OpenAI-compatible route. |
| emb.router.context | json | [Router][or] | Keep nested string chunks grouped by document. Check flat result order, document indices, input type, provider, user, trace and session controls. |
| emb.router.media | json | [Router][or] | Keep ordered text, image, audio, video and file parts per input. Preserve ID, modality counts, cost and BYOK fields. |
| emb.google.legacy | json | [Discovery][d] | Cover deprecated `embedText` and `batchEmbedText`. Keep `texts` or `requests` exclusive, enforce the 100-text limit and preserve singular `value` on each embedding. |
| emb.google.single | json | [Google][g] · [Discovery][d] | Exercise v1 and v1beta, model path, model field, content parts, optional shape, values and modality usage. |
| emb.google.task | json | [Guide][guide] | Exercise retrieval query/document, similarity, classification, clustering, question answering, fact verification and code retrieval. Keep document title and dimensionality. |
| emb.google.config | json | [Google][g] | Preserve `embedContentConfig`, auto truncation, audio track extraction, task, title and dimensions. Cover the mandatory Developer API document OCR setting. |
| emb.google.media | json | [Guide][guide] | Exercise Embedding 2 text instructions and interleaved image, audio, video and PDF. Keep one vector for aggregated content. Reject incompatible task fields. |
| emb.google.limits | json | [001][g1] · [Embedding 2][g2] | Cover 128–3072 vector dimensions and the model-specific token and media limits. Keep the returned float values without renormalizing. |
| emb.google.batch | json | [Batch][gb] | Keep a request per independent item, matching model, ordered embeddings and batch usage. Cover mismatched model errors. |
| emb.google.async | json | [Async][ga] | Carry inline entries and file-based input, display name, metadata keys, operation name and state. Keep per-entry failures distinct. |
| emb.cross.text | json | [Embeddings][oa] · [Batch][gb] | Translate scalar and batched text in both directions. Retain dimensions, row boundaries, vector values, numeric indices and usage. |
| emb.cross.encoding | json | [SDK][sdk] · [Google][g] | Encode a returned float vector as requested Base64. Do not interpret token IDs as text or silently flatten multimodal content. |

[vc]: https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/embeddings
[ol]: https://docs.ollama.com/api/openai-embeddings
[g1]: https://aistudio.google.com/docs/models/gemini-embedding-001
[g2]: https://aistudio.google.com/docs/models/gemini-embedding-2
[oa]: https://developers.openai.com/api/reference/resources/embeddings/methods/create
[sdk]: https://github.com/openai/openai-node/blob/v7.77.0/src/resources/embeddings.ts
[or]: https://openrouter.ai/openapi.json
[g]: https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
[gb]: https://aistudio.google.com/api-reference/embeddings/batch-embed-contents?api-version=v1
[ga]: https://aistudio.google.com/api-reference/embeddings/async-batch-embed-content?api-version=v1
[guide]: https://aistudio.google.com/docs/embeddings
[d]: https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
