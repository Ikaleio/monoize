# Claude Code and Antigravity OAuth protocol evidence

Sources checked on 2026-12-18. The [Codex inventory](codex.md) covers the other client.
All IDs, document text, tools, account fields and media in the examples are synthetic.
Use only local destinations. Do not replay credentials, device proofs, signed records or personal prompts.
A client capture establishes the request shape. A locally supplied reply only illustrates the parser contract.

## Claude Code

The [gateway guide][cc] defines public compatibility requirements. It separates required pass-through fields from optional client hints.
For identical protocols the suite also checks retention of non-secret hints. This stricter rule comes from the requested fidelity criterion.
The guide uses the June 2023 API version for Claude Code.
Separate [API cases](messages.md) use the October 2026 version.

The release references below identify bundled code by file offset, independent of symbol names chosen by the bundler.

* [Claude Code 2.1.316 for macOS arm64][cc316], executable SHA-256 `64c327e92b2c5e0f78c0a980c5a518121e1f0d140ca771ca5dd4488d1a2dcb3f`.
  Bun modules 149, 172, 205, 243 and 512 begin at byte offsets 253177254, 254130531, 255551086, 255784955 and 260605243 respectively.
  Their source names end in `fbth6v0w.js`, `a8r9352h.js`, `9k4ptx80.js`, `2gw942z0.js` and `qd604jgh.js`.
  Module 149 defines beta names. Module 172 defines prompt and agent headers. Module 205 builds system attribution.
  Module 243 constructs request headers and handles response routing. Module 512 constructs requests and consumes Messages events.
* Previously recorded local OAuth-shaped requests from [2.1.318][cc318] and [2.1.322][cc322] target `https://api.anthropic.com/v1/messages?beta=true`.
  The Opus 5.5 request uses adaptive omitted thinking and medium effort. The Sonnet 4.5 request uses enabled omitted thinking and budget 31999.
  Both send four system blocks, global and local 1h cache controls, `clear_thinking_20251015` with `keep:"all"` and `diagnostics.previous_message_id:null`.
  The observed tool-use hint is `[]`. These are client requests, not acceptance results from Anthropic.
* [2.1.337][cc337] exposes a separate safeguard evaluator in modules 461, 1021, 1412 and 1460.
  Its macOS arm64 executable SHA-256 is `75b51a9f6ec341865954479a8ea2096e4831222816712b51bb32ace1ee45657f`.
  The request path, POST call and subject builders start near file offsets 329446036, 339151378, 345778560 and 346502511.
  Its result is independent of the normal Message envelope.
* [2.1.352][cc352], macOS arm64 executable SHA-256 `366bea1a9845844a54b928f99fb746a1c1924c3eaceac684b9f601e7a65d5148`.
  The release includes the literals `tool-provenance-2026-10-26` (79914270), `message-threads-2026-12-01` (79919066) and `tool-call-token-2026-12-09` (79919123).
  [INFERENCE] Presence alone does not establish an enabled feature or the type of its value.
  Cases based only on these names exercise opaque extension retention. They do not claim the default header set of that release.
  The same build contains `/v1/messages/evaluate_safeguards` (79918674) and `/v1/messages/threads/{id}/messages` (82100277).
  A path string alone does not define a successful response.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| cc.oauth | sse | [Client][cc318] · [Guide][cc] | Preserve the beta query, version, complete comma-separated beta list including OAuth, CLI user agent, app, session, prompt, client request and SDK headers. Replace credentials. |
| cc.attribution | sse | [System attribution][cc] · [Module 205][cc316] | Keep the billing attribution block first and separate. Preserve sequence, whitespace, cache markers and global scope. Never concatenate following instructions into the first block. |
| cc.metadata | sse | [Guide][cc] · [Client][cc322] | Keep `metadata.user_id` as the original encoded JSON string. Preserve device, account, session, entrypoint and optional fallback_check. Keep state distinct from diagnostic IDs. |
| cc.hints | sse | [Guide][cc] · [Module 172][cc316] | Cover main, subagent, workflow, compaction and auxiliary classes, agent and parent IDs, agent type, prompt scope, compaction triggers and percent-encoded previous tool durations. |
| cc.sandy | sse | [Module 243][cc316] | Distinguish missing, empty and populated `x-claude-code-sandy-plover`. Preserve the ASCII JSON array of name objects and escaped Unicode. |
| cc.extensions | sse | [Guide][cc] · [Release][cc352] | Preserve open-ended anthropic headers, beta names and inert extension fields. Exercise opaque upload and auxiliary hint names separately from observed releases. |
| cc.legacy | sse | [Client][cc322] | Keep manual thinking, omitted display, interleaving, binding, context management, diagnostic and cache controls together. |
| cc.adaptive | sse | [Client][cc318] | Keep the adaptive configuration free of budget fields. Keep per-turn output_config, mid-conversation system content, tool changes and provisional beta pairs. |
| cc.review | json+sse | [Module 512][cc316] · [Guide][cc] | Pair the review beta with `safeguards` and `classifier_context`. Keep unsupported or unavailable at check level. Preserve per-ID evaluated, skipped or unavailable statuses in JSON or `message_delta.delta.safeguard_results`. |
| cc.evaluate | json | [2.1.337][cc337] | POST `/v1/messages/evaluate_safeguards` without generation fields. Keep the tool_uses or agent_work subject and return safeguard_results without a message wrapper. |
| cc.tools | sse | [Module 512][cc316] · [Guide][cc] | Preserve deferred MCP schemas and references, strictness, inline additions, caller provenance, signature, redaction and eagerly streamed arguments. |
| cc.thread | sse | [Module 512][cc316] · [Threads][threads] | Carry create and continue, previous_message_id and incremental messages. Preserve the previous diagnostic comparison and independent request IDs. |
| cc.cache | json+sse | [Module 512][cc316] | Preserve gzip requests, eviction-on-completion, cache keepalive activation and a later `/v1/messages/cache_touch` carrying only request_id. |
| cc.limits | json+sse | [Modules 243 and 512][cc316] | Preserve dispatch, usage-limit, previous-tool and fallback request hints. Keep response routing, slow-budget windows, prefix mismatch and retry headers in their own direction. |
| cc.headers | json+sse | [Guide][cc] · [Module 243][cc316] | Return request ID, unified limit windows, overage, reset, retry and routing headers on successful or failed requests. |
| cc.rejection | json+sse | [Recovery][cc] | Preserve named beta errors, unsupported-field paths, binding errors and `auto_mode_gateway_check_retired`. Keep details for client-controlled recovery. |
| cc.count | json | [Guide][cc] | Preserve the count_tokens query, token-counting beta, system blocks, tool and context controls. Keep a real count distinct from an estimated value. |

## Antigravity CLI

[Google Antigravity CLI][agy] 1.5.32 for macOS arm64, build 1042562424.
Executable SHA-256 `1eb7aa7b5e2129b4a4996fef0f45466c6e371a3745833c6e1a222c8116b4c2c5`.
The following offsets point to serialized protobuf FileDescriptorProto records in the executable.

| Descriptor | Start byte | SHA-256 |
| --- | ---: | --- |
| `google/internal/cloud/code/v1internal/prediction_service.proto` | 84414634 | `50ce512c47dda2a8dfcda3cb52e712d2456d2647564bae98b29ae78b05530db4` |
| `google/cloud/aiplatform/master/prediction_service.proto` | 87729084 | `3e15a032172846378d1f79a05871f253b2f92ce3f17125d384e751191c60f8e3` |
| `google/cloud/aiplatform/master/content.proto` | 87223776 | `1da2c72775ba21ef765bcb96d09ba812ccd96bdc33aa425419fd699a19f68bb6` |

Additional descriptors include `credits.proto` (81955674), `remote_context.proto` (82104855) and `master/tool.proto` (86485351).
The outer service declares the POST paths at 84421149, 84421384 and 84421609.
Its `request` and `response` fields reference `google.cloud.aiplatform.master`.
The executable also contains `google.gca.aicode.v1main`. These message types are different.
A descriptor defines supported shapes. It does not prove a release sends all optional fields.

The 72 previously captured [1.5.20 CLI][agylog] requests in the local protocol archive use `/v1internal:streamGenerateContent?alt=sse`.
The recorded categories are `agent` (6), `custom_agent` (35), `checkpoint` (11) and `agent_monitoring` (20).
All use `userAgent:"antigravity"`. Their outer request fields are `project`, `requestId`, `request`, `model`, `userAgent` and `requestType`.
The API host string `cloudcode-pa.googleapis.com` also appears in 1.5.32. No authentication or quota endpoint is needed.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| agy.wire | sse | [CLI][agylog] | Keep the consumer CLI user agent, JSON envelope, project, request ID, model SKU, request type, nested request and `alt=sse`. Return individual wrapped frames. |
| agy.agent | sse | [CLI][agylog] | Keep systemInstruction role user, session ID as a signed decimal string, model and trajectory labels, declarations, output cap and requested thinking level. |
| agy.custom | sse | [CLI][agylog] | Preserve custom agent requests with and without a system instruction. Keep subagent, parent and root labels, custom request ID and MCP declaration schema. |
| agy.monitor | sse | [CLI][agylog] | Preserve the compact monitoring shape and checkpoint shape. Do not add tools, labels, session IDs or limits when absent. |
| agy.history | sse | [CLI][agylog] | Keep signature-only parts and signed function calls, ID and name, output or error response objects and exact ordering in replay history. |
| agy.service | json+sse | [1.5.32 descriptor][agy] | Exercise `generateContent` and streaming RPCs with userPromptId, enabledCreditTypes, metadata, traceId and consumed or remaining credits. Keep string-encoded 64-bit counters. |
| agy.media | json+sse | [1.5.32 content][agy] | Preserve inline and file parts, function result parts, media processing controls, signed thoughts and tool calls within the nested request. |
| agy.response | json+sse | [1.5.32 prediction][agy] | Match model version, response ID, finish reason, nested candidates, prompt feedback and cumulative usage. Separate pings and trace metadata from real deltas. |
| agy.arguments | sse | [1.5.32 tool schema][agy] | Preserve partialArgs with JSON paths and scalar value kinds, willContinue, tool-turn limit, parallel configuration and server invocation flags. |
| agy.dynamic | json+sse | [1.5.32 content][agy] | Exercise dynamic function declarations and removals, scoped cache control, typed retrieval results, custom metadata and prefix mismatch handling. |
| agy.continue | json+sse | [1.5.32 prediction][agy] | Keep the token on the candidate and resume via `request.continuationToken`. Preserve string credits, per-connection pings and nested billing details. |
| agy.count | json | [1.5.32 service][agy] | Send the wrapped `/v1internal:countTokens` request. Preserve the unwrapped totalTokens result. |
| agy.errors | json+sse | [Service][agy] · [Google errors][errors] | Preserve RPC error codes and structured details. Do not unwrap successful events into an unscoped public Gemini response. |
| agy.bridge | json+sse | [Service][agy] · [GenerateContent][google] | Translate public Gemini and Cloud Code in both directions with synthetic provider session data. Keep content, tool binding, signatures and usage independent of the envelope. |

[cc]: https://code.claude.com/docs/en/llm-gateway-protocol
[cc316]: https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
[cc318]: https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.318
[cc322]: https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.322
[cc337]: https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.337
[cc352]: https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.352
[threads]: https://platform.claude.com/docs/en/build-with-claude/message-threads
[agy]: https://antigravity.google/docs/getting-started/
[agylog]: https://antigravity.google/docs/changelog/
[google]: https://aistudio.google.com/api-reference/generate-content
[errors]: https://aistudio.google.com/docs/api-errors?generate-content=true
