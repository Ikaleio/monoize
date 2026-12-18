# Chat Completions

Sources checked on 2026-12-18. [surface.json](surface.json) lists the public schema.
Each additional dialect below uses its own provider's reference. A field name shared by two providers need not have the same domain or default.
The vendor list is explicit because there is no central registry for OpenAI-compatible extensions.

## OpenAI

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| chat.roles | json+sse | [Chat][oa] | Keep system, developer, user, assistant, named, tool and legacy function roles. Distinguish scalar and block content, null assistant content and omitted text. |
| chat.parts | json+sse | [Chat][oa] | Preserve text, image URL or data URL, image detail, input files by ID or data with filename, assistant refusal and audio reference IDs. |
| chat.audio | json+sse | [Audio][audio] · [Chat][oa] | Send WAV and MP3 input, text and audio modalities, a voice name or ID and output format. Preserve audio ID, expiration, payload, transcript and token details. |
| chat.sampling | json+sse | [Chat][oa] | Preserve sampling bounds, zeros, both penalties, token bias, seed, scalar and array stops, legacy and current token caps and system fingerprint. |
| chat.logprobs | json+sse | [Chat][oa] | Check output and refusal logprobs, UTF-8 bytes, null bytes and ranked alternatives, including explicit zero top logprobs. |
| chat.choices | json+sse | [Chat][oa] · [Chunks][chunks] | Keep multiple indexed choices and distinct finishes. Interleave independent text, refusal and tool streams. Do not merge identical output from different choices. |
| chat.controls | json+sse | [Chat][oa] | Preserve metadata, store, user, safety identifier, service tier, optional nulls, model snapshots, response metadata and actual processing tier. |
| chat.prediction | json+sse | [Prediction][pred] | Exercise supported GPT-4 models, scalar and text-part predictions, accepted and rejected counts. Reject incompatible tools, multiple choices and `max_completion_tokens`. |
| chat.format | json+sse | [Chat][oa] | Exercise text, JSON object and named JSON Schema, nullable types, description and strictness. Preserve structured refusal. |
| chat.reason | json+sse | [Reasoning][reason] · [6.3][astra] | Keep all supported effort levels on matching models and verbosity. Exercise unsupported efforts and model-specific tool restrictions. Preserve reasoning usage. |
| chat.cache | json+sse | [Chat][oa] | Keep cache key, legacy retention, implicit or explicit mode, 30m TTL and part breakpoints. Preserve cache reads and writes. |
| chat.moderation | json+sse | [Chat][oa] | Keep input/output policies, per-choice scores and errors. Preserve a blocked response and any finish marked `content_filter`. |
| chat.search | json+sse | [Search][web] | Send search context size and approximate location. Preserve URL citations with exact titles, Unicode offsets and source URLs. |
| chat.tools | json+sse | [Chat][oa] | Exercise functions, JSON Schema, strictness, descriptions, arbitrary argument whitespace and ordered text-part outputs on independent tool IDs. |
| chat.parallel | json+sse | [Chat][oa] · [Chunks][chunks] | Keep parallel calls of the same function distinct. Reassemble independently indexed argument fragments and preserve reverse-order tool results. |
| chat.custom | json+sse | [Chat][oa] | Exercise freeform tools with text, regex and Lark formats, call ID and raw input. Keep the tool result bound to the right ID. |
| chat.selection | json+sse | [Chat][oa] | Cover auto, none, required, allowed subset, named function and custom tool selection. Preserve explicit disabled parallelism. |
| chat.legacy | json+sse | [Chat][oa] | Preserve `functions`, `function_call` controls, old call history, function-role result and deprecated finish reason. |
| chat.usage | json+sse | [Chat][oa] | Preserve prompt, completion and total tokens, nested cache, text, audio, prediction and reasoning counts. Distinguish omitted, null and zero. |
| chat.stream | sse | [Chunks][chunks] | Preserve role-only, empty, content, finish and optional usage chunks, include_usage on and off, obfuscation, comments and exactly one final `[DONE]`. |
| chat.errors | json+sse | [Chat][oa] · [Errors][err] | Keep status, code, parameter, type and message on invalid requests and service failures. Do not fabricate a success after interrupted output. |
| chat.stored | json | [List][list] · [Update][update] · [Messages][msgs] | Retrieve, update metadata, list with cursor and filters, list ordered stored messages, delete and preserve lookup errors. |

## Provider-specific Chat wire formats

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| chat.vercel.reason | json+sse | [Vercel][vr] | Preserve enabled, effort, max_tokens and exclude. Distinguish on/off, budget and effort. Keep reasoning text, signature, summary and encrypted detail arrays. |
| chat.vercel.routing | json+sse | [Vercel options][vo] | Preserve models, providerOptions, order, only, sort, auto or explicit caching, fallback selection, provider metadata and usage. |
| chat.vercel.tools | json+sse | [Vercel tools][vt] | Keep Chat declarations and tool calls for a non-OpenAI model. Preserve reply arguments, names, tool IDs and file parts. |
| chat.deepseek.reason | json+sse | [DeepSeek][ds] | Keep enabled or disabled thinking, effort, leading `reasoning_content`, tool replay and hit/miss counters. Preserve insufficient resources and aborted finishes. |
| chat.deepseek.prefix | json+sse | [DeepSeek][ds] | Keep the beta prefix flag, assistant prefill and reasoning. Exercise structured JSON and strict tool declarations. |
| chat.deepseek.web | json+sse | [Web tools][dsweb] | Keep search and read actions, signed server steps, citations, title, nested usage and prior server tool calls in history. |
| chat.deepseek.events | sse | [Web tools][dsweb] | Keep server_tool_event next to delta. Retain signed terminal results and usage on the finish chunk. Distinguish server events from client tool calls. |
| chat.qwen.reason | json+sse | [Qwen][qwen] | Preserve enable_thinking, budget, effort, summary display and prior reasoning. Keep separately emitted encrypted content and per-turn boundaries. |
| chat.qwen.tools | json+sse | [Qwen][qwen] | Exercise search options, tool usage, code interpreter, parallelism and tool streaming. Preserve extension usage and cached read/write tiers. |
| chat.qwen.stream | sse | [Omni][omni] | Exercise stream-only audio models and audio transcript or payload before terminal usage. |
| chat.qwen.media | json+sse | [Qwen][qwen] | Preserve supported image, video and audio input, including multichannel and modality token details. |
| chat.kimi | json+sse | [Kimi][kimi] | Preserve K2.6 thinking toggle, keep-all behavior, K2.7 Code restrictions and K3.1 effort, tool history, partial mode and 5m or 1h implicit caching. |
| chat.glm | json+sse | [GLM][glm] | Preserve enabled mode and clear_thinking, 5.2 versus 5.4 effort, tool_stream, web search, retrieval, request ID, user ID and vendor finishes. |
| chat.minimax | json+sse | [MiniMax][mm] | Preserve supported adaptive, enabled and disabled forms, M4 effort controls, visual input, tool history, reasoning content and stream usage. |
| chat.mistral | json+sse | [Mistral][mis] · [Reasoning][misr] | Preserve random seed, safe prompt, assistant prefix, documents and typed thinking chunks, open or closed state and transitions to text. |
| chat.mistral.tools | json+sse | [Mistral][mis] | Keep tool configuration, document libraries, connectors, guardrails, content references, identifiers, arguments and tool message names. |
| chat.groq | json+sse | [Groq][groq] | Distinguish raw, parsed and hidden output, `include_reasoning` on GPT-OSS and mutually exclusive format controls. |
| chat.ollama | json+sse | [Ollama][ollama] | Preserve assistant reasoning and controls, including precedence of the reasoning object over effort and streamed reasoning fields. |
| chat.router.reason | json+sse | [Router][or] | Keep budget, effort, enabled, exclude, context and mode independently. Preserve indexed reasoning summary, text, signature and encrypted detail blocks in history and deltas. |
| chat.router.routing | json+sse | [Router API][ors] | Preserve routing, fallbacks, plugins, trace, cache, session, logprobs, advanced sampling, metadata and accounting. Keep provider-specific error fields. |
| chat.router.events | sse | [Router stream][orsse] | Preserve native finish reason, repeated finish on the final usage chunk, provider processing comments and mid-stream errors. |
| chat.router.tools | json+sse | [Router API][ors] | Exercise deferred tools, server stops, mixed media, plugin annotations, safeguard results and provider metadata. |
| chat.xai | json+sse | [xAI][xai] | Keep reasoning effort, guidelines, search parameters and citations, processing tier and usage breakdown. |
| chat.xai.deferred | json | [xAI][xai] | Keep the returned request ID and poll the deferred completion without duplicating a create. |
| chat.azure | json+sse | [Azure][az] | Keep API version and prompt and completion filter results. Preserve delayed annotations and offsets independently of text deltas. |
| chat.google | json+sse | [Google][google] | Exercise model-specific effort levels, Google thinking config, cached content, usage and multimodal input under the OpenAI-compatible endpoint. |
| chat.claude | json+sse | [Claude compatibility][claude] | Keep Claude-specific legacy thinking control and strict JSON Schema. Distinguish compatibility-layer restrictions from native adaptive thinking. |
| chat.google.signature | json+sse | [Signatures][sig] | Preserve `tool_calls[].extra_content.google.thought_signature` across sequential and parallel histories. |
| chat.vllm | json+sse | [vLLM][vllm] | Preserve template overrides, structured choice, stop token IDs, prompt logprobs, first-chunk prompt IDs and per-delta token IDs. |
| chat.cerebras | json+sse | [Cerebras][cerebras] | Keep clear_thinking, reasoning formats, separate reasoning logprobs and time_info. Exercise JSON and compressed requests. |
| chat.perplexity | json+sse | [Perplexity][pplx] | Preserve legacy Sonar query filters, search sources and inline citations. Exercise the documented gateway Chat request shape separately. |

[vr]: https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/reasoning
[vo]: https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/advanced
[vt]: https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/tool-calling
[omni]: https://www.alibabacloud.com/help/en/model-studio/qwen-omni
[orsse]: https://openrouter.ai/docs/api/reference/streaming
[sig]: https://docs.cloud.google.com/gemini/platform/models/capabilities/thinking/thought-signatures
[vllm]: https://docs.vllm.ai/en/latest/serving/online_serving/openai_compatible_server/
[cerebras]: https://inference-docs.cerebras.ai/api-reference/chat-completions
[oa]: https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
[chunks]: https://developers.openai.com/api/reference/resources/chat/subresources/completions/streaming-events
[list]: https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/list
[update]: https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/update
[msgs]: https://developers.openai.com/api/reference/resources/chat/subresources/completions/subresources/messages/methods/list
[pred]: https://developers.openai.com/api/docs/guides/predicted-outputs
[audio]: https://developers.openai.com/api/docs/guides/audio-chat-completions
[reason]: https://developers.openai.com/api/docs/guides/reasoning
[astra]: https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
[web]: https://developers.openai.com/api/docs/guides/tools-web-search
[err]: https://developers.openai.com/api/docs/guides/error-codes
[ds]: https://api-docs.deepseek.com/api/create-chat-completion/
[dsweb]: https://api-docs.deepseek.com/guides/web_tools/
[qwen]: https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
[kimi]: https://platform.kimi.ai/docs/api/chat
[glm]: https://docs.z.ai/api-reference/llm/chat-completion
[mm]: https://platform.minimax.io/docs/api-reference/text-chat-openai
[mis]: https://docs.mistral.ai/api/endpoint/chat
[misr]: https://docs.mistral.ai/inference/conversations/reasoning
[groq]: https://console.groq.com/docs/reasoning
[ollama]: https://docs.ollama.com/api/openai-chat-completions
[or]: https://openrouter.ai/docs/guides/best-practices/reasoning-tokens
[ors]: https://openrouter.ai/openapi.json
[xai]: https://docs.grok.com/developers/rest-api-reference/inference/chat-completions
[az]: https://learn.microsoft.com/en-us/azure/foundry/openai/concepts/content-streaming
[google]: https://aistudio.google.com/docs/openai
[claude]: https://platform.claude.com/docs/en/cli-sdks-libraries/libraries/openai-sdk
[pplx]: https://docs.perplexity.ai/docs/agent-api/migrate-from-sonar/how-to
