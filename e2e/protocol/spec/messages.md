# Anthropic Messages

Sources checked on 2026-12-18. Use the [current reference][api], [beta reference][beta] and the [version migration guide][migration] together.
[The source inventory](surface.json) records the documented type variants, message-specific errors and versioned headers.
Claude Code's OAuth requests add a [separate set of requirements](clients.md).

## Version, content and controls

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| msg.version | json+sse | [Overview][overview] · [Migration][migration] | Preserve `anthropic-version`, workspace and user profile selection. Exercise Bearer and legacy API-key authentication. Keep beta names, version and query separate. |
| msg.sampling | json+sse | [Migration][migration] | Use a compatible older model and 2023-06-01 for temperature, top-p and top-k. Reject each field, including default values, on 2026-10-21. |
| msg.roles | json+sse | [Messages][api] | Exercise a string and multiple system blocks, string and array turns, a synthetic assistant history, adjacent roles and model-dependent prefill. |
| msg.midSystem | json+sse | [System messages][sys] | Keep mid-conversation system content in place. Exercise `clear_at` expiration on a tool-result-only user turn and reject incompatible cache or effort controls. |
| msg.midEffort | json+sse | [Effort changes][mid] | Keep per-turn system `output_config.effort` separate from the original top-level effort. Include an empty content list. |
| msg.media | json+sse | [Messages][api] | Preserve MIME and bytes for inline images, URLs and uploaded image IDs. Keep text, PDF, file, URL and content document sources, context and title. |
| msg.media.oversize | json+sse | [Vision][coords] | Distinguish downsize and error transformations. Check every named model in an explicit fallback list. |
| msg.media.errors | json+sse | [Migration][migration] · [Messages][api] | Exercise direct assistant documents, cited user text and nested documents under both versions. Preserve invalid dimensions, download and processing errors. |
| msg.citations | json+sse | [Citations][citations] | Keep character, page, content block, web result and search result locations, source metadata, excerpts and offsets. Preserve citation deltas and replay. |
| msg.controls | json+sse | [Messages][api] | Preserve max tokens, multiple stop sequences, service tier, speed, inference geography, metadata, usage geography and selected processing speed. |
| msg.structured | json+sse | [Output][format] · [Beta][beta] | Exercise JSON Schema under `output_config.format`, earlier beta `output_format` and strict tool input. Preserve structured content and interruptions. |
| msg.cache | json+sse | [Caching][cache] | Cover automatic and explicit cache controls on tools, system and message blocks. Retain mixed 1h then 5m TTLs, placement, read, write and expiry breakdown. |
| msg.cache.limits | json+sse | [Caching][cache] | Check matching and conflicting TTLs at the automatic boundary and overflow beyond four breakpoints. |
| msg.cache.zero | json+sse | [Messages][api] | Exercise `max_tokens:0` for cache warming. Expect empty JSON output and a max_tokens stop. Reject streaming, manual thinking, structured output or forced tools with zero. |
| msg.diagnostics | json+sse | [Diagnostics][diag] | Preserve a null or specified previous message ID. Distinguish absent comparison, null reason, model, tools, system or message differences, miss counts, missing ID and unavailable. |
| msg.billing | json+sse | [Beta][beta] | Preserve user-profile billing header and policy, self versus profile, and linked billing errors. Keep credentials separate from identifying metadata. |
| msg.usage | json+sse | [Messages][api] · [Beta][beta] | Preserve uncached input, separate cache counters, output, thinking, server requests, per-iteration usage, tier and geography. Do not sum cumulative message deltas. |
| msg.stops | json+sse | [Stops][stop] | Exercise end_turn, max_tokens, stop_sequence, tool_use, pause_turn, refusal, model_context_window_exceeded and beta compaction. Preserve null and matching stop sequences. |
| msg.errors | json+sse | [Errors][err] · [Beta][beta] | Keep status, request ID, retry headers, typed error envelope, error_code, unsupported fields and overloaded or rate-limited status. Include documented message-specific error codes. |
| msg.count | json | [Count][count] · [Beta count][bcount] | Preserve system, tools, images, files, cache, effort, thinking, output configuration, beta context controls and original count. Keep stream-only controls out of counting. |
| msg.batch | json | [Batches][batch] | Keep custom IDs and per-item parameters. Preserve job counts, cancellation, expiration and mixed unordered JSONL results. Reject unsupported stream, thread and async options. |

## Model and thinking matrix

The [model table][think] specifies both defaults and rejected combinations. Test omitted fields separately from explicit values.
The wire budget for extended thinking is `thinking.budget_tokens`. Adaptive thinking uses `thinking.type` and optionally `output_config.effort`.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| msg.think.legacy | json+sse | [Thinking][think] | Exercise 4.5 manual thinking with 1024 minimum, disabled mode and unsupported adaptive. Preserve signatures and the budget/max-token relationship. |
| msg.think.transition | json+sse | [Thinking][think] | Exercise Opus and Sonnet 4.6 adaptive and deprecated enabled budgets, including Sonnet interleaving above max_tokens and Opus rejection. Preserve the distinct Mythos Preview behavior. |
| msg.think.adaptive | json+sse | [Thinking][think] | Exercise Opus 4.7 and 4.8 default off, adaptive and disabled. Reject explicit manual budgets without converting them. |
| msg.think.always | json+sse | [Thinking][think] | Exercise Fable and Mythos 5, 5.1 and 5.2, and Opus 5.5. Cover default adaptive and rejected disabled or enabled configurations. |
| msg.think.effort | json+sse | [Effort][effort] · [Thinking][think] | Exercise all five efforts on supported models. Check disabled limits on Opus 5 and Haiku 5.5. Preserve the separate Sonnet 5 default. |
| msg.think.between | json+sse | [Thinking][think] | Exercise Sonnet 5.5 `between_tools` through high effort. Reject incompatible display, higher effort, disabled and use on other models. |
| msg.think.display | json+sse | [Thinking][think] · [Beta][beta] | Preserve summarized, omitted, updates and skipped thinking. Keep empty text with a signature, redacted blocks, estimated token counts and progress updates distinct. |
| msg.think.binding | json+sse | [Binding][binding] | Replay signed and redacted blocks with tool feedback. Exercise prefix rejection, drop_block, allowed mismatch and input transformation paths and reasons. |
| msg.think.invalid | json+sse | [Troubleshooting][trouble] | Cover modified signatures, incompatible forced tool choice and prefill, unknown effort and an incorrect `reasoning_budget` field. Preserve actionable 400 details. |
| msg.think.task | json+sse | [Budgets][task] | Keep total and remaining token budget independent of max_tokens, effort and legacy thinking tokens. Preserve a soft-budget overrun. |

## Client and server tools

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| msg.tool.declaration | json+sse | [Tools][tools] | Keep custom schema, description, examples, strict, deferred loading, allowed callers and eager input streaming. Exercise auto, any, named, none and parallel controls. |
| msg.tool.call | json+sse | [Messages][api] | Preserve parallel calls, IDs, names, input objects, results before following text, errors, string, text, image, search, document and reference results. |
| msg.tool.changes | json+sse | [Changes][sys] | Add, remove and redefine tools inside system messages. Preserve named references, inline definitions, MCP tool and toolset references, beta pairs and position. |
| msg.tool.catalog | json+sse | [Tools][tools] · [Beta][beta] | Exercise dated bash, text editor, memory and computer declarations. Retain display geometry, editor controls, cache controls and result blocks. |
| msg.tool.computer | json+sse | [Computer][computer] | Exercise the computer toolset, enabled members and typed inputs for key, pointer, scrolling, screenshot, wait and zoom. Retain the toolset name. |
| msg.tool.browser | json+sse | [Browser][browser] | Preserve browser toolset members, tab IDs, targets, page state, upload and download notifications, console and network requests and browser-state results. |
| msg.tool.async | json+sse | [Async][async] | Keep running, late, completed and failed tool results in order. Match wait tool IDs, time limits and subsequent results. Preserve invalid transition errors. |
| msg.server.loop | json+sse | [Server tools][server] | Keep server tool use distinct from client calls. Preserve mixed results and a paused turn. Include the entire assistant pause history on resumption. |
| msg.server.pending | json+sse | [Server tools][server] | Preserve an unpaired server or MCP call next to a client call. Supply only the client result in the next history. |
| msg.server.programmatic | json+sse | [Programmatic][program] | Keep caller.tool_id and the waiting container. Match the returned caller version even when it differs from the declared tool version. |
| msg.server.search | json+sse | [Search][search] | Exercise all documented tool versions. Preserve domain filters, location, caller, usage limit, inclusion, encrypted search results, citations, empty results and errors. |
| msg.server.fetch | json+sse | [Fetch][fetch] | Exercise all dated variants, limits, URL sources, caching, inclusion and citations. Preserve retrieved text or PDF documents and result errors. |
| msg.server.code | json+sse | [Execution][exec] | Exercise versioned code execution, bash and text editor subcalls, output, error, exit status, generated files, result encryption, uploads and container expiry. |
| msg.server.container | json+sse | [Beta][beta] | Keep container ID or object, built-in and custom skills, skill version, programmatic caller and tool IDs. |
| msg.server.lookup | json+sse | [Tools][tools] | Exercise dated and undated regex and BM25 search, deferred schemas, returned tool references and search errors. |
| msg.server.mcp | json+sse | [MCP][mcp] · [Beta][beta] | Preserve URL server, token, tunnel, toolset default and named configuration, listing, tool use and matching result including errors. |
| msg.server.advisor | json+sse | [Advisor][advisor] | Preserve advisor configuration, call, visible or redacted result, error condition and advisor iteration usage. |

## Stateful and streaming behaviors

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| msg.context | json+sse | [Editing][edit] | Keep tool-use and thinking edit ordering, triggers, exclusions, clear-at-least, input clearing, keep count or all, and actual applied edits. |
| msg.compact.threshold | json+sse | [Threshold][threshold] | Exercise threshold triggers, instructions, pause and continuation, null or encrypted summaries, iteration usage and `compaction_delta`. |
| msg.compact.signed | json+sse | [On demand][ondemand] | Accept a summarize request. Preserve the complete signed block and tool changes, replay and tamper errors. A streamed signed block can arrive whole without deltas. |
| msg.fallback | json+sse | [Fallback][fallback] | Preserve default and explicit fallback models and overrides, refusal category and explanation, boundary block, partial text, actual model and usage for each iteration. |
| msg.fallback.boundary | json+sse | [Fallback][fallback] | Hide the initial partial answer in JSON. Retain it before the atomic fallback boundary in SSE. Do not switch while a tool block is open. |
| msg.credit | json+sse | [Credit][credit] | Preserve refusal credit, recommended model, prefill claim, strict and best-effort tokens, redeemed or rejected status and reason. |
| msg.thread | json+sse | [Threads][thread] | Create a message thread and continue from the latest ID with new messages only. Omit system and tools. Repeat fixed fields and allow changes to free fields. |
| msg.thread.pause | json+sse | [Threads][thread] | Continue pause_turn with an empty messages array. Preserve server fallback and the supported pause-after-compaction branch. |
| msg.thread.recover | json+sse | [Threads][thread] | Exercise expiry, duplicate continuation, concurrent continuation, changed fingerprint and unsupported features. Start a new thread with the full ordered history after loss. |
| msg.thread.tools | json+sse | [Threads][thread] | Refresh remote server authorization. Keep tool results, container, diagnostics, fixed beta set, cache limits and compatible threshold compaction. |
| msg.stream.events | sse | [Streaming][sse] | Preserve ordered message and content boundaries, all documented deltas, indexes, ping, extension events, cumulative usage, message_delta and message_stop. |
| msg.stream.input | sse | [Tool streaming][fine] | Stream partial JSON across escapes and Unicode, with an empty initial object. Reconstruct input exactly once and report a truncated block. |
| msg.stream.server | sse | [Server tools][server] | Stream server call input before its complete result block. Keep complete atomic results and genuine subsequent text deltas. |
| msg.stream.errors | sse | [Streaming][sse] | Distinguish a request error, an in-band error after output and early EOF before message_stop. Never count a ping, empty thinking delta or signature as output. |

[coords]: https://platform.claude.com/docs/en/build-with-claude/vision-coordinates
[program]: https://platform.claude.com/docs/en/agents-and-tools/tool-use/programmatic-tool-calling
[api]: https://platform.claude.com/docs/en/api/messages/create
[beta]: https://platform.claude.com/docs/en/api/beta/messages/create
[overview]: https://platform.claude.com/docs/en/api/overview
[migration]: https://platform.claude.com/docs/en/api/migration-2026-10-21
[err]: https://platform.claude.com/docs/en/api/errors
[sys]: https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
[mid]: https://platform.claude.com/docs/en/build-with-claude/effort-per-message
[citations]: https://platform.claude.com/docs/en/build-with-claude/citations
[format]: https://platform.claude.com/docs/en/build-with-claude/structured-outputs
[cache]: https://platform.claude.com/docs/en/build-with-claude/prompt-caching
[diag]: https://platform.claude.com/docs/en/build-with-claude/cache-diagnostics
[stop]: https://platform.claude.com/docs/en/build-with-claude/handling-stop-reasons
[count]: https://platform.claude.com/docs/en/api/messages/count_tokens
[bcount]: https://platform.claude.com/docs/en/api/beta/messages/count_tokens
[batch]: https://platform.claude.com/docs/en/build-with-claude/batch-processing
[think]: https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
[effort]: https://platform.claude.com/docs/en/build-with-claude/effort
[binding]: https://platform.claude.com/docs/en/build-with-claude/preserved-thinking
[trouble]: https://platform.claude.com/docs/en/build-with-claude/thinking-troubleshooting
[task]: https://platform.claude.com/docs/en/build-with-claude/task-budgets
[tools]: https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-reference
[computer]: https://platform.claude.com/docs/en/agents-and-tools/tool-use/computer-use-tool
[browser]: https://platform.claude.com/docs/en/agents-and-tools/tool-use/browser-use-tool
[async]: https://platform.claude.com/docs/en/agents-and-tools/tool-use/async-tools
[server]: https://platform.claude.com/docs/en/agents-and-tools/tool-use/server-tools
[search]: https://platform.claude.com/docs/en/agents-and-tools/tool-use/web-search-tool
[fetch]: https://platform.claude.com/docs/en/agents-and-tools/tool-use/web-fetch-tool
[exec]: https://platform.claude.com/docs/en/agents-and-tools/tool-use/code-execution-tool
[mcp]: https://platform.claude.com/docs/en/agents-and-tools/mcp-connector
[advisor]: https://platform.claude.com/docs/en/agents-and-tools/tool-use/advisor-tool
[edit]: https://platform.claude.com/docs/en/build-with-claude/context-editing
[threshold]: https://platform.claude.com/docs/en/build-with-claude/compaction-threshold
[ondemand]: https://platform.claude.com/docs/en/build-with-claude/compaction-on-demand
[fallback]: https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback
[credit]: https://platform.claude.com/docs/en/build-with-claude/fallback-credit
[thread]: https://platform.claude.com/docs/en/build-with-claude/message-threads
[sse]: https://platform.claude.com/docs/en/build-with-claude/streaming
[fine]: https://platform.claude.com/docs/en/agents-and-tools/tool-use/fine-grained-tool-streaming
