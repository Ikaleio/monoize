# Google Gemini

Source snapshot 2026-12-18. The primary contract is GenerateContent, including model-specific features.
The [v1][v1] and [v1beta][beta] Discovery records both identify revision 20261217.
[surface.json](surface.json) records their reachable fields and enums. Some shared fields apply only to a specific model or method.
[Antigravity](clients.md) wraps the Google Cloud internal prediction service. [Images](images.md) and [embeddings](embeddings.md) have separate inventories.

## GenerateContent

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| gem.wire | json+sse+array | [Generate][gen] · [Stream][str] | Cover v1 and v1beta model paths, API key header and query, body model, labels, logging preference and separate service tiers. |
| gem.proto | json+sse+array | [ProtoJSON][proto] · [Discovery][beta] | Accept documented lowerCamelCase and proto field names. Preserve explicit false, zero, absent values, JSON keys inside Struct, Base64 and string int64 fields. |
| gem.roles | json+sse+array | [Generate][gen] | Preserve systemInstruction, user and model history, omitted roles, adjacent text, multiple ordered parts, part metadata and Unicode. |
| gem.sampling | json+sse+array | [Generate][gen] | Preserve stop sequences, token cap, seed, temperature, topP, topK, penalties, candidate count and supported civic controls. Keep per-model omissions. |
| gem.format | json+sse+array | [Output][format] · [Discovery][beta] | Cover text, JSON, enum MIME, OpenAPI schema, JSON Schema, property ordering and modality-specific responseFormat. Keep the mutually exclusive schema variants distinct. |
| gem.schema | json+sse+array | [Discovery][beta] | Preserve object, array, string, number, integer, Boolean, null, required, enum, format, nullable, pattern, title, default, example, bounds, anyOf and nested property order. |
| gem.candidates | json+sse+array | [Generate][gen] | Preserve multiple indexed candidates, independent content and finish reasons, empty choices, finish messages, token counts and alternative logprobs with IDs. |
| gem.safety | json+sse+array | [Safety][safety] · [Discovery][beta] | Preserve per-category thresholds, ratings, probabilities and blocked flags. Distinguish prompt blocks, missing candidates and per-candidate filtering. |
| gem.finish | json+sse+array | [Discovery][beta] | Preserve every documented finishReason, including malformed calls, missing signatures, tool limits, image outcomes and continuation. Keep extensions visible. |
| gem.usage | json+sse+array | [Generate][gen] | Preserve model version, response ID, model stage and retirement, prompt, cached, candidate, thought, tool-use and modality counters. Keep the final cumulative snapshot per hop. |
| gem.cache | json+sse+array | [Cache][cache] · [Discovery][beta] | Preserve named cached content, explicit cache control OFF and usage. Exercise incompatible cache modes. Never turn a cache resource into message text. |
| gem.think.budget | json+sse+array | [Thinking][think] | Exercise Gemini 2.5 dynamic, supported zero, positive and invalid budgets, includeThoughts, visible thought parts, no summary and separate usage. |
| gem.think.level | json+sse+array | [Thinking][think] · [Neon][neon] | Cover model-specific minimal, low, medium, high and xhigh. Distinguish supported levels from enum-only values. Reject incompatible level/budget combinations. |
| gem.signature | json+sse+array | [Signatures][sign] | Keep signatures in the original parts. Distinguish 2.5 first-part behavior from Gemini 3 and 4 final or first-call placement. Keep a signature on empty final text. |
| gem.signature.tools | json+sse+array | [Signatures][sign] | Cover sequential signed steps, signature on only the first parallel call, tool responses in order and missing first signature in a current step versus earlier turns. |
| gem.media | json+sse+array | [Media][media] · [Files][files] | Preserve inline data, URI, MIME, display name, audio and video offsets, fps, layers, static or agentic video processing and global or per-part resolution. |
| gem.document | json+sse+array | [Discovery][beta] · [Documents][doc] | Keep PDF page ranges and content layers, spreadsheet sheet index, cell selection and sheet content layers. Preserve non-text ordering. |
| gem.transcribe | json | [Transcription][asr] | Exercise smart and verbatim requests, language hints, adaptation, vocabulary, diarization, source text and word-level timing. Retain transcription parts and speaker labels. |
| gem.speech | json+sse+array | [Speech][tts] | Cover single and multiple speakers, style, prebuilt and custom voices, language and normalization. Preserve unary WAV versus streamed Linear PCM and explicit encoding, rate and delivery. |
| gem.music | json | [Music][music] | Keep interleaved audio and text. Lyria 4 buffers until generation completes even with the streaming method. It cannot provide a live-output control. |
| gem.count | json | [Count][tokens] | Send contents or a complete generateContentRequest, including system and tools. Preserve cached and modality token breakdowns. Reject simultaneous alternatives. |
| gem.batch | json | [Batch][gb] | Preserve inline or file-based batchGenerateContent, job identity, nested entries, per-item metadata, results and failures. |
| gem.tier | json+sse+array | [Tiers][tier] | Preserve requested tier and actual service separately. Keep the selected tier header and usage on priority fallback. |
| gem.errors | json+sse+array | [Errors][errors] · [Discovery][beta] | Preserve status, message, reason and typed RPC details, including quota, invalid argument and unavailable errors. Keep transport errors distinct from candidate blocks. |

## Functions, hosted tools and state

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| gem.function | json+sse+array | [Functions][fn] | Preserve declarations with parameters and response in schema or JSON Schema form, structured args, names, IDs, duplicates, outputs and errors. |
| gem.selection | json+sse+array | [Functions][fn] | Cover AUTO, ANY, NONE, VALIDATED and allowed function names. Keep invalid declaration or selection failures. |
| gem.tool.media | json+sse+array | [Functions][fn] | Preserve multipart function results with inline and referenced media, display names and literal `$ref` links. |
| gem.tools.mixed | json+sse+array | [Combination][combo] | Preserve includeServerSideToolInvocations and separate toolCall/toolResponse pairs for each hosted tool type. Keep IDs, signatures and client function calls in order. |
| gem.search | json+sse+array | [Search][search] · [Discovery][beta] | Preserve web and image search, date filter, dynamic retrieval, search entry point, queries, grounding chunks, byte offsets, rendered parts, confidence and citations. |
| gem.maps | json+sse+array | [Maps][maps] | Preserve latLng, language, widget enablement, widget context token, place IDs and review sources. |
| gem.url | json+sse+array | [URL context][url] | Preserve source URLs, success, error, paywall and unsafe retrieval status and grounding support. |
| gem.files | json+sse+array | [File search][fs] | Carry store names, metadata filter and topK. Preserve retrieved context, page, media ID, typed custom metadata, attribution sources and grounding indices. |
| gem.execute | json+sse+array | [Execution][code] | Keep executable Python, execution ID, output, success, failure or deadline exceeded and following text. Treat code as data. |
| gem.computer | json+sse+array | [Computer use][computer] · [Discovery][beta] | Keep supported environments, excluded predefined functions, detection setting, action calls and ordered screenshot feedback. |
| gem.mcp | json+sse+array | [Discovery][beta] | Preserve MCP server names, Streamable HTTP endpoint, scoped headers, duration strings, SSE read timeout and termination policy. |
| gem.long | json+sse+array | [Long decode][ld] | Continue from a candidate's opaque token. Repeat the original contents and total budget, adding only the request token. Preserve independent per-hop counters and final STOP or MAX_TOKENS. |
| gem.long.extend | json+sse+array | [Long decode][ld] | A MAX_TOKENS response can contain a continuation token. Retry with a larger budget. Keep a same-budget validation failure. |
| gem.search.chunks | sse+array | [Stream][str] | Keep newly sent grounding chunks and cumulative chunk indexes across frames. Preserve UTF-8 byte positions in mixed-script text. |
| gem.media.agentic | json+sse+array | [Video][video] | Preserve MEDIA_PROCESSING calls and results without an ID or client tool invocation. Keep signatures when thoughts are omitted. |
| gem.long.resume | sse+array | [Long decode][ld] | Receive a checkpoint token before stream loss. Resume from that checkpoint without appending uncommitted content. Exercise a failure before any checkpoint. |
| gem.stream | sse+array | [Stream][str] | Check valid SSE and incremental JSON array objects across fragmented UTF-8, nested strings and delimiters. Require meaningful output before the closing chunk. No OpenAI terminator. |

## Additional Gemini generation interfaces

Separate these from GenerateContent. Their streaming vocabularies, continuation handles and authentication differ.
The scope here is model inference, including media and tools. It excludes agent deployment, account settings and infrastructure APIs.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| gem.interaction.model | json+sse | [Interactions][ix] | Preserve `/interactions` string or structured input, generation_config, system instructions, step history, model output, signatures, ID, status and usage. |
| gem.interaction.tool | json+sse | [Interactions][ix] | Keep function declaration, tool selection, requires_action, matching function_result and stored previous_interaction_id. Preserve thought and hosted tool steps. |
| gem.interaction.stream | sse | [Streaming][ixs] | Preserve creation, status updates, indexed step start, text, arguments, thought, image and audio deltas, step stop, completion and error events. |
| gem.live.session | ws | [Live][live] | Negotiate setup before content, then send incremental turns or real-time media. Preserve serverContent, generationComplete, turnComplete, interruption and usage. |
| gem.live.functions | ws | [Live tools][livet] | Preserve call IDs, cancellation, toolResponse, blocking and non-blocking modes, continued results and silent, idle or interrupt scheduling. |
| gem.live.resume | ws | [Live][live] | Preserve session handles, resumption updates, GoAway, clean closure and context compression. Keep independent sessions isolated. |
| gem.live.update | ws | [Discovery][beta] | Apply contextUpdate in order. Preserve updated instructions, tools, activity, history and interim transcription fields. |
| gem.live.media | ws | [Live][live] | Keep realtime audio/video, activity boundaries, transcriptions, voice, translation and affect controls. Verify playable output arrives before turn completion. |

[tier]: https://aistudio.google.com/docs/priority-inference?generate-content=true
[gb]: https://aistudio.google.com/docs/batch-api
[gen]: https://aistudio.google.com/api-reference/generate-content
[str]: https://aistudio.google.com/api-reference/generate-content/stream-generate-content
[video]: https://aistudio.google.com/docs/video-understanding?generate-content=true
[v1]: https://generativelanguage.googleapis.com/$discovery/rest?version=v1
[beta]: https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
[proto]: https://protobuf.dev/programming-guides/json/
[format]: https://aistudio.google.com/docs/structured-output?generate-content=true
[safety]: https://aistudio.google.com/docs/safety-settings?generate-content=true
[cache]: https://aistudio.google.com/docs/caching?generate-content=true
[think]: https://aistudio.google.com/docs/thinking?generate-content=true
[neon]: https://aistudio.google.com/docs/whats-new-gemini-4-neon?generate-content=true
[sign]: https://aistudio.google.com/docs/thought-signatures?generate-content=true
[media]: https://aistudio.google.com/docs/media-resolution?generate-content=true
[files]: https://aistudio.google.com/docs/file-input-methods?generate-content=true
[doc]: https://aistudio.google.com/docs/document-processing?generate-content=true
[asr]: https://aistudio.google.com/docs/transcribe?generate-content=true
[tts]: https://aistudio.google.com/docs/speech-generation?generate-content=true
[music]: https://aistudio.google.com/docs/music-generation?generate-content=true
[tokens]: https://aistudio.google.com/api-reference/tokens/count-tokens
[errors]: https://aistudio.google.com/docs/api-errors?generate-content=true
[fn]: https://aistudio.google.com/docs/function-calling?generate-content=true
[combo]: https://aistudio.google.com/docs/tool-combination?generate-content=true
[search]: https://aistudio.google.com/docs/google-search?generate-content=true
[maps]: https://aistudio.google.com/docs/maps-grounding?generate-content=true
[url]: https://aistudio.google.com/docs/url-context?generate-content=true
[fs]: https://aistudio.google.com/docs/file-search?generate-content=true
[code]: https://aistudio.google.com/docs/code-execution?generate-content=true
[computer]: https://aistudio.google.com/docs/computer-use?generate-content=true
[ld]: https://aistudio.google.com/docs/long-decode?generate-content=true
[ix]: https://aistudio.google.com/api-reference/interactions-api/create-interaction
[ixs]: https://aistudio.google.com/docs/streaming
[live]: https://aistudio.google.com/api-reference/live
[livet]: https://aistudio.google.com/docs/live-api/tools
