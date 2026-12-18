# OpenAI Responses

Source snapshot 2026-12-18. [surface.json](surface.json) lists the source URLs, hashes, top-level keys, type literals and individual event fields.
[WebSocket controls](websocket.md) and the [Codex OAuth dialect](codex.md) have additional contracts.
Exercise the shared generation features over JSON, SSE and Standard WebSocket.
Use only the applicable transports when the reference restricts a feature.

## Input, state and output

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| resp.input | json+sse+ws | [Create][create] | Keep string input and ordered easy and typed items. Preserve developer, system, user and assistant roles, item IDs, status, mixed content and explicit nulls. |
| resp.phase | json+sse+ws | [Create][create] · [6.2][g62] | Keep commentary and final answer phases separate. Keep top-level instructions distinct from ordered developer input, including the 6.2+ end-of-input rule. |
| resp.references | json+sse+ws | [Create][create] | Keep stored item references, IDs, legacy versioned prompts and typed variables. [Prompt objects][legacy] are retired. Include the rejection path. |
| resp.media | json+sse+ws | [Create][create] | Exercise image URL, data URL and file ID with detail, plus named file data, file ID and file URL. Keep image compression control and resolved response. |
| resp.audio | json+sse+ws | [Audio][audio] | Exercise 6.3 Astra user and tool audio as uploaded IDs or inline data, including container and raw PCM formats. Reject competing sources and remote audio URLs. |
| resp.video.server | json+sse+ws | [Video][video] | Match server `video_read` to a file reference. Preserve metadata, read requests, time range, requested modalities, returned timestamps and partial modality results. |
| resp.video.client | json+sse+ws | [Video][video] | Match client execution to `video_id`. Keep metadata calls and outputs, frame and audio data and matching call IDs in ordered history. |
| resp.controls | json+sse+ws | [Create][create] | Preserve metadata, safety identifier, deprecated user, access selection, service tier, maximum tokens and calls, truncation, temperature, top-p, storage and logprobs. |
| resp.headers | json+sse | [API][headers] | Preserve client and server request IDs separately, processing time, version and rate-limit headers. Exercise a 512-byte ASCII client ID and rejected longer values. |
| resp.storage.routing | json+sse+ws | [Create][create] | Preserve a nullable routing key independent of the cache key. Exercise 1 and 128 characters and rejection beyond the limit. |
| resp.structure | json+sse+ws | [Structured outputs][format] | Exercise text, JSON object and named strict or non-strict JSON Schema formats with verbosity. Preserve refusals independently of structured output. |
| resp.annotations | json+sse+ws | [Create][create] | Preserve text logprobs, alternate tokens, bytes, URLs, file and container citations, file paths, Unicode offsets and annotations across multiple content parts. |
| resp.include | json+sse+ws | [Create][create] | Exercise each supported include selector. Preserve the matching data and distinguish absent, empty and null optional fields. |
| resp.moderation | json+sse+ws | [Create][create] | Keep input and output score or block policies, moderation results and errors, including partial output before refusal or filtering. |
| resp.usage | json+sse+ws | [Create][create] | Preserve fractional timestamps, cached input and cache writes by TTL, reasoning and total tokens, selected tier, image tool tokens and web request counts. |
| resp.state | json+sse+ws | [State][state] | Exercise stored ID continuation with replaced or omitted instructions, explicit null parent and conversation string or object. Reject conversation plus parent. |
| resp.incomplete | json+sse+ws | [Create][create] | Keep partial output, incomplete status and the exact reason for output limits, message limits, filtering or deadline expiry. |
| resp.errors | json+sse+ws | [Create][create] · [Events][events] | Keep a failed response distinct from an HTTP or WS request error. Preserve error code, parameter, message, status and retry data. |
| resp.count | json | [Count][count] | Count input with instructions, conversation or parent, media, tools, personality, reasoning, structured output and truncation. Preserve the typed token count. |
| resp.storage | json | [Get][get] · [Items][items] · [Delete][del] | Retrieve a stored response, paginate inputs with include, order, limit and cursor, and delete the response. Preserve not-found errors. |
| resp.background | json | [Background][bg] | Accept queued work. Keep a continuation ID distinct from history. Poll, complete, cancel and retrieve cancellation. Exercise soonest, 2h and 8h windows. |
| resp.background.resume | sse | [Background][bg] · [Get][get] | Preserve `response.queued` and sequence numbers. Exclude keepalive counters from the resume cursor. Reconnect using `starting_after` and stream only later events. Reject streaming with discounted completion windows. |

## Reasoning, caching and compaction

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| resp.effort | json+sse+ws | [Reasoning][reason] · [6.3][g63] | Use supported models for none, minimal, low, medium, high, xhigh and max. Distinguish omitted effort, null and legacy summary settings. |
| resp.effort.models | json+sse+ws | [Reasoning][reason] · [6.3][g63] | Cover standard and pro, context auto/current/all turns and fast tiers. Reject pro or ultrafast on 6.3 Astra and unsupported effort on earlier models. |
| resp.reasoning | json+sse+ws | [Reasoning][reason] | Keep raw reasoning text, multiple summaries, empty summaries, status and ciphertext distinct. Replay encrypted items in order with `store:false`. Use final ciphertext, even when the added event carried a partial version. |
| resp.reasoning.removal | json+sse+ws | [Reasoning][reason] | Preserve removal IDs and reasons for changed prefix, end user, model, organization or turn boundary. Retain any unaffected output. |
| resp.update | json+sse+ws | [Reasoning][reason] · [Compaction][comp] | Keep mid-context effort and text-format updates ordered. Reject JSON object format updates and auto truncation conflicts. Preserve the original top-level settings when replaying the history. |
| resp.update.tools | json+sse+ws | [Create][create] | Exercise replacement, empty replacement, wrapped definitions and references, mixed add/remove and naked removal references. Preserve request-level tools independently. |
| resp.persistent.start | json+sse+ws | [Persistent][persist] | Use `gpt-6.3-astra`, `reasoning.experimental.persistent.deadline="24h"` and the hosted clock with omitted or null effort. Preserve UTC deadline, time reminder and clock call pair. |
| resp.persistent.replay | json+sse+ws | [Persistent][persist] | Repeat the tools and settings on continuation. Preserve every timing, encrypted reasoning, phase, call and result item in stateless history. |
| resp.persistent.renew | json+sse+ws | [Persistent][persist] | Keep the cutoff across a tool result. Renew with an explicit configuration update after the result. Preserve `updated` and new-turn `turn_start`. |
| resp.persistent.compact | json+sse+ws | [Persistent][persist] | Preserve a repeated `activated` deadline with the same cutoff after compaction. Keep a deadline-expired incomplete response distinct from a late-result HTTP 400. |
| resp.persistent.invalid | json+sse+ws | [Persistent][persist] | Reject competing effort, unsupported duration, missing clock, conversation, truncation and multi-agent combinations. Never silently downgrade to a fixed effort. |
| resp.persistent.steer | ws | [Persistent][persist] | Keep the deadline for a mid-turn change. A new turn after a final answer can renew it. |
| resp.cache | json+sse+ws | [Cache][cache] | Exercise cache key, legacy retention, implicit and explicit request mode, text and image breakpoints, 30m or 12h TTL and per-breakpoint overrides. |
| resp.cache.diagnostics | json+sse+ws | [Diagnostics][diag] | Use `comparison_response_id` without adding context. Preserve hit, miss with all nine reasons and counts, comparison not found and unavailable. |
| resp.cache.prewarm | json | [Cache][cache] | Warm a prefix without generating an answer. Check the subsequent normal request for the identical prefix and a separate usage record. |
| resp.compact.auto | json+sse+ws | [Compaction][comp] | Apply threshold compaction. Preserve the encrypted item followed by the merged configuration update. Keep developer-added tools available. |
| resp.compact.trigger | json+sse+ws | [Compaction][comp] | Keep the trigger last with earlier updates intact. Return the compacted item without an automatic configuration update. Redeclare additional tools when needed. |
| resp.compact.standalone | json | [Compact][compact] · [Compaction][comp] | Preserve complete input and the entire returned window. Carry image, cache, tier, safety, tools and reasoning controls. Reject direct or inherited configuration updates. |

## Tools and emitted items

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| resp.tool.function | json+sse+ws | [Functions][fn] | Preserve JSON Schema, strictness, description and argument strings. Keep item IDs distinct from call IDs, parallel calls, ordered string and multipart outputs. |
| resp.tool.custom | json+sse+ws | [Functions][fn] | Keep freeform and grammar-constrained Lark or regex tools, raw input, namespace, call IDs and matching custom tool outputs. |
| resp.tool.selection | json+sse+ws | [Create][create] | Cover auto, none, required, allowed subset and forced tool objects. Preserve parallel control and namespace qualification. |
| resp.tool.async | json+sse+ws | [Async][async] | Exercise direct async function and custom calls that also return an answer. Preserve delayed outputs on their original call IDs and reject unsupported callers. |
| resp.tool.program | json+sse+ws | [Programmatic][program] | Preserve allowed callers, output schema and a program's code, fingerprint, caller links, tool results and completed or incomplete program output with a string result. |
| resp.tool.search | json+sse+ws | [Tool search][search] | Exercise client and server execution, deferred tools, namespaces, typed arguments and returned tool lists. Preserve developer `additional_tools` items in place. |
| resp.tool.web | json+sse+ws | [Web search][web] | Exercise current, dated and preview tools. Preserve allowed domains, live or cached access, location, context size, result budget, image settings, search, open and find actions. |
| resp.tool.webResults | json+sse+ws | [Web search][web] | Preserve action sources, text and image results and ordered URL annotations. |
| resp.tool.files | json+sse+ws | [File search][files] | Preserve vector stores, nested comparison and compound filters, ranking, hybrid weights, queries, returned scores, attributes, content and file citations. |
| resp.tool.code | json+sse+ws | [Interpreter][code] | Keep referenced and auto containers, memory tier, files, code, logs, images, status and container file citations. |
| resp.tool.computer | json+sse+ws | [Computer][computer] | Exercise current multi-action and legacy preview calls. Preserve actions, coordinates, keys, scrolling, timing, safety checks, acknowledgments and screenshot input. |
| resp.tool.patch | json+sse+ws | [Patch][patch] | Preserve create, delete and update operations, exact diff text, status, matching output, failure and tool selection. |
| resp.tool.shell | json+sse+ws | [Shell][shell] | Exercise local and hosted shell calls, command arrays, limits, stdout, stderr, exit and timeout outcomes. |
| resp.tool.container | json+sse+ws | [Shell][shell] | Preserve container references, auto container memory, files, inline or referenced skills and disabled or allowlisted networking. |
| resp.tool.mcp | json+sse+ws | [MCP][mcp] | Preserve label, remote URL, tunnel or connector, headers, fresh authorization, allowed tools, approval controls, deferred loading and listed tools. |
| resp.tool.approval | json+sse+ws | [MCP][mcp] | Keep requests, approval or denial, reasons, call arguments and results. Preserve protocol, execution and HTTP errors separately. |
| resp.multi | json+sse+ws | [Multi-agent][multi] | Preserve the beta header, enabled flag, concurrency, agent identities, six hosted actions, results and encrypted inter-agent messages. Keep calls attributed to the right agent. |
| resp.multi.limits | json+sse+ws | [Multi-agent][multi] | Reject conflicting summary, tool call limits and async plus parallel execution. Preserve server compaction behavior and client function outputs. |

## Streaming vocabulary

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| resp.stream.lifecycle | sse+ws | [Events][events] | Preserve sequence numbers, indexes, IDs, obfuscation, created, progress, item and part boundaries, text and refusal deltas, done events, annotation additions and terminal snapshots. |
| resp.stream.calls | sse+ws | [Events][events] | Keep function arguments, custom tool input, reasoning summary parts, summary text, raw reasoning, audio and transcript delta/done pairs. |
| resp.stream.hosted | sse+ws | [Events][events] | Keep search, code, image, MCP discovery and invocation progress including failure, code and argument fragments. Preserve shell command and output fragments. |
| resp.stream.terminal | sse+ws | [Events][events] | Preserve errors, failed and incomplete events and partial content. Compaction progress is optional and carries no summary. Premature EOF cannot imply completion. |

[headers]: https://developers.openai.com/api/reference/overview
[legacy]: https://developers.openai.com/api/docs/guides/prompting/migrate-from-prompt-object
[create]: https://developers.openai.com/api/reference/resources/responses/methods/create
[get]: https://developers.openai.com/api/reference/resources/responses/methods/retrieve
[del]: https://developers.openai.com/api/reference/resources/responses/methods/delete
[items]: https://developers.openai.com/api/reference/resources/responses/subresources/input_items/methods/list
[count]: https://developers.openai.com/api/reference/resources/responses/subresources/input_tokens/methods/count
[compact]: https://developers.openai.com/api/reference/resources/responses/methods/compact
[events]: https://developers.openai.com/api/reference/resources/responses/streaming-events
[g62]: https://developers.openai.com/api/docs/guides/latest-model/gpt-6.2-astra
[g63]: https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
[audio]: https://developers.openai.com/api/docs/guides/audio-understanding
[video]: https://developers.openai.com/api/docs/guides/tools-video-understanding
[state]: https://developers.openai.com/api/docs/guides/conversation-state
[reason]: https://developers.openai.com/api/docs/guides/reasoning
[persist]: https://developers.openai.com/api/docs/guides/persistent-reasoning
[cache]: https://developers.openai.com/api/docs/guides/prompt-caching
[diag]: https://developers.openai.com/api/docs/guides/prompt-caching/diagnostics
[comp]: https://developers.openai.com/api/docs/guides/compaction
[bg]: https://developers.openai.com/api/docs/guides/background
[fn]: https://developers.openai.com/api/docs/guides/function-calling
[async]: https://developers.openai.com/api/docs/guides/async-tool-calling
[program]: https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
[search]: https://developers.openai.com/api/docs/guides/tools-tool-search
[web]: https://developers.openai.com/api/docs/guides/tools-web-search
[files]: https://developers.openai.com/api/docs/guides/tools-file-search
[code]: https://developers.openai.com/api/docs/guides/tools-code-interpreter
[computer]: https://developers.openai.com/api/docs/guides/tools-computer-use
[patch]: https://developers.openai.com/api/docs/guides/tools-apply-patch
[shell]: https://developers.openai.com/api/docs/guides/tools-shell
[mcp]: https://developers.openai.com/api/docs/guides/tools-connectors-mcp
[format]: https://developers.openai.com/api/docs/guides/structured-outputs
[multi]: https://developers.openai.com/api/docs/guides/responses-multi-agent
