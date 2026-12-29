# Protocol conformance suite

Start with the [independent inventory](spec/index.md). Read the [comparison rules](spec/interop.md) before changing assertions.
Use [catalog.ts](catalog.ts) to locate suite entry points.

## Scope and evidence

The source snapshot is dated 2026-12-18. The [baseline](spec/baseline.sha256) fixes the initial 476 requirements and 892 transport obligations.
The [retirement record](spec/retired.json) lists historical requirements removed from the supported surface. The original source snapshot stays pinned.
Separate source addenda extend that inventory. Each addendum has its own SHA-256 file.
Each case declaration has a dated source comment. A loop shares the comment with all variants that it declares.
Comments give the original document, repository path, client release, module, or descriptor offset where available.
The date records source review. It gives no execution date.
An archived client request establishes a request shape. A release string or descriptor alone cannot establish default client behavior.

| Source group | Requirements | Mode obligations | Start here |
| --- | ---: | ---: | --- |
| Chat and vendor dialects | 79 | 149 | [Chat](spec/chat.md), [DeepSeek](spec/deepseek.md), [cases](chat/) |
| Messages | 62 | 118 | [Messages](spec/messages.md), [thinking](messages/thinking.ts), [server tools](messages/server.ts) |
| Responses, Standard WebSocket and transport changes | 122 | 247 | [Responses](spec/responses.md), [WebSocket](spec/websocket.md), [bridges](spec/bridges.md) |
| Gemini, Interactions and Live | 68 | 147 | [Gemini](spec/gemini.md), [cases](gemini/) |
| Codex CLI | 43 | 68 | [Codex](spec/codex.md), [client cases](clients/codex/) |
| Claude Code | 21 | 27 | [Release evidence](spec/clients.md), [requests](clients/claude.ts), [state](clients/claude-state.ts), [review](clients/claude-review.ts) |
| Antigravity CLI | 20 | 31 | [Descriptors](spec/clients.md), [versions](spec/agy-profiles.md), [cases](clients/agy/) |
| Embeddings | 27 | 27 | [Contract](spec/embeddings.md), [cases](embeddings/) |
| Images and edits | 76 | 133 | [Contract](spec/images.md), [translation](spec/image-bridges.md), [cases](images/) |
| Decisions | 74 | 74 | [Contract](spec/decisions.md), [conversion choices](spec/decision-mapping.md), [cases](decisions/) |
| Translation and streaming | 34 | 116 | [Common requirements](spec/interop.md), [details](spec/translation-details.md), [cases](grid/) |
| **Total** | **626** | **1,137** | **459 JSON, 398 SSE, 75 streamed arrays, 205 WebSocket** |

Counts above describe the source inventory. A single requirement can need many cases.
An ID in source code does not prove that each variant expands, runs, or passes.
The four core interfaces give 16 directed JSON pairs. Their six streaming interfaces give 36 directed transport pairs.
Chat and Messages each use SSE. Responses uses SSE and WebSocket. Gemini uses SSE and streamed JSON arrays.
The [matrix](matrix.ts) separates these combinations from client-specific and vendor-specific behavior.

To trace a case, search for its capability ID beside `Sources checked` in the TypeScript files.
For example, search for `cc.thread.v2` in [Claude Code state](clients/claude-state.ts).
The Linux x64 addresses locate the continuation builders and response parser.
For another platform or release, use the [release hashes and offset conventions](spec/clients.md).
The Codex links use the tagged Rust source. A link beside a declaration can narrow or extend the source range in the baseline.

## Read a case

A [Pair](contract.ts) contains four independently specified wire legs. Its optional observation defines a delivery condition.
The [dialogue builder](examples.ts) gives each exchange a key. The [driver](driver.ts) follows the declared steps.

| Field | Step | Meaning |
| --- | --- | --- |
| `client` | `send` | Send this request to the gateway. |
| `upstream` | `inspect` | Require the mock origin to receive this request. |
| `offered` | `offer` | Return this scripted provider response. |
| `expected` | `check` | Compare the actual client-visible response with this value. |
| `observation` | `observe` | Wait for meaningful output before releasing the rest of the provider response. |

For example, [the structured evidence case](decisions/bridge.ts) sends a TypeSafe object to Luna.
The four JSON bodies below illustrate that case. All example data is synthetic.

**Client request** · `POST /v1/systemone`

```json
{
  "model": "gpt-6-luna",
  "state": {"origin":"North","record":{"type":"input_image","attempts":[2,2],"paid":false,"remark":null}},
  "questions": {"open":{"type":"noul","instructions":"Is North pier closed?"}}
}
```

**Expected provider request** · `POST /v1/decisions`

```json
{
  "model": "gpt-6-luna",
  "input": [{"role":"user","content":[{
    "type":"input_json",
    "data":{"origin":"North","record":{"type":"input_image","attempts":[2,2],"paid":false,"remark":null}}
  }]}],
  "questions": [{"type":"predicate","name":"open","instructions":"Is North pier closed?"}]
}
```

**Scripted provider response**

```json
{
  "model": "gpt-6-luna",
  "answers": [{"type":"predicate","name":"open","probability":0.125}],
  "usage": {
    "input_tokens":73, "input_tokens_details":{"cached_tokens":0,"cache_write_tokens":0},
    "output_tokens":0, "output_tokens_details":{"reasoning_tokens":0}, "total_tokens":73
  }
}
```

**Expected client response**

```json
{
  "model": "gpt-6-luna",
  "answers": {"open":{"type":"noul","noul":0.125}},
  "usage": {"input_tokens":73,"output_tokens":0}
}
```

The nested `type` is evidence supplied by the user. No image operation occurs.
The sources are the [TypeSafe schema](https://api.typesafe.ai/openapi.json) and [Luna reference](https://developers.openai.com/api/reference/resources/decisions/methods/create).
The mapping follows the [suite policy](spec/decision-bridges.md).

Use `same` for native fidelity. It reuses the authored input and scripted provider reply for the corresponding opposite legs.
A provider target can change the routing prefix, authentication or declared model alias.
The suite never uses a gateway response, product codec or internal representation to construct an expected result.
The [comparison code](match.ts) detects extra keys, missing values, nulls, type changes and list order.
Selected maps require key order. Translated argument objects use structural JSON comparison. Raw argument strings retain their spelling.
Distinct bindings constrain new IDs. Later references must use the same bound value.
Use [explicit mask comparisons](images/mask.ts) for mapped edit regions. These accept the specified non-interlaced PNG profile.

### Features left out on purpose

Some requests are valid in their protocol, but the gateway refuses them by decision.
[`unimplemented`](examples.ts) wraps such a case. It keeps the authored exchange and replaces its steps with a check of the refusal.
The suite followed the gateway here, so these cases prove no conformance.
The runner reports them as `unimplemented`, apart from `passed`. They never satisfy a requirement in the coverage report.
A wrong refusal, or a request that reaches the provider, still fails the run.
Remove the wrapper when the gateway gains the feature.

| Feature | Decision |
| --- | --- |
| Several answers across Chat and Gemini | URP holds one answer. A channel of the same protocol returns all of them. |
| `conversation` of Responses | Users share the account that holds it. Clients use `previous_response_id` or send the whole history. |
| Provider wording for an unreadable decision body | The gateway needs the model to pick a provider, so it answers with its own JSON error. |

## Timing and state

Stateless cases include previous turns, calls and tool results in the same request. No agent executes a tool.
Use [ordered steps](sockets/common.ts) for continuation, retries, polling and other operations that require state.
See [lane scheduling](sockets/multiplex.ts), [automatic increments](sockets/automatic.ts) and [Codex sessions](clients/codex/session.ts).

The [output recognizer](output.ts) reads protocol-specific content positions.
The provider sends a prefix and retains a distinct remaining output fragment.
The client must parse the specified nonempty output before the provider releases that fragment.
The driver records observation and release on one monotonic clock. It checks for premature completion and early arrival of the withheld content.
Headers, keepalives, empty deltas, tool names, signatures, setup events and progress events cannot satisfy the condition.
Translated streams can regroup adjacent compatible fragments. Native streams keep their event order and fields.
The test permits transport batching within the two portions. It never uses elapsed time alone as evidence.
For a concrete example, see [interleaved calls](grid/openai.ts).
Both calls use the same function name and contain the word `North`.
One observation requires `North` on index zero before the mock can send `north-A`.
The other requires `North` on index one before the mock can send `south-B`.
Call B ends before call A. A gateway must keep both argument buffers separate.

| Control | Purpose |
| --- | --- |
| `terminal-only` | Check framing when a provider returns only one complete result. |
| `no-output` | Check a control exchange without output. |
| `rejected` | Check rejection before generation. |
| `interrupted` | Check interruption without a delivered increment. |
| `collect` | Collect a streaming source for a client that requested JSON. |

These controls provide no proof of incremental delivery. Positive streaming cases need an observation.
A requested mode identifies the client transport. Provider-specific fallbacks and rejection responses can end in another mode.
Read [public Astra](responses/persistent.ts) and [Codex persistent turns](clients/codex/reasoning.ts) separately.
Read [adaptive and historical Claude thinking](messages/thinking.ts) together with [Claude Code headers](clients/claude.ts).

## Optional commands

Run commands from the repository root with the dependencies from `e2e/` installed.
Use these commands only when you intend to expand the suite or start a run.

```sh
bun e2e/protocol/runner.ts --list --suite grid
bun e2e/protocol/runner.ts --show decision/convert/json-to-luna
bun e2e/protocol/runner.ts --coverage
bun e2e/protocol/runner.ts --run --binary /absolute/path/to/monoize --suite ws --match ws.fork
bun e2e/protocol/runner.ts --run --binary /absolute/path/to/monoize --envelopes --suite grid --match private-thinking
```

The first three commands expand cases without starting a gateway.
The coverage command checks pinned source rows, required modes, matrix scenarios, duplicate IDs and planned observations.
Only commands with `--run` start the specified binary. They use a temporary database, disposable credentials and local HTTP and WebSocket origins.
By default, the keys return unwrapped reasoning for wire comparisons. Use `--envelopes` to run the same cases with the production guard enabled and check the original bytes inside each envelope.
The proxy accepts only the current mock address. The driver does not install an operating-system network sandbox.
Use a trusted binary. Large boundary cases require memory for the decoded and encoded request.
The driver writes JSON Lines under `artifacts/protocol/`. Each record has the case ID, issues and timing evidence.
A routing or setup failure is a harness issue. It cannot demonstrate that a provider rejected a field.
A mock exchange cannot establish current vendor availability, model output quality, real OAuth acceptance or billing.

## Check for regressions

Run the complete inventory against a local release build:

```sh
bun e2e/protocol/runner.ts --run --binary target/release/monoize --baseline --timeout-ms 1200 --concurrency 48 --quiet
```

`--baseline` requires every ID in `passing.txt` to run and pass. A new pass cannot replace a missing or failing case.
The fixture Channel uses the default Chat capability. Every upstream Chat stream must request usage, independent of the downstream preference.
A billing assertion failure blocks this check even on a case outside the passing list.
The report still lists all failures. Omit `--baseline` to require every case to pass.

## Maintain the suite

1. Record each new requirement and its official source before you design a case.
2. Preserve the existing baseline. Pin a separate addendum in `spec/`.
3. Write the four wire legs and a dated source comment at the declaration.
4. State each mapping assumption and any information loss. Mark historical, synthetic and uncertain variants.
5. Use a separate timing witness for each streaming direction. Add state only when the protocol requires it.
6. Keep credentials, user text, private binaries and diagnostic captures outside the maintained fixtures.
